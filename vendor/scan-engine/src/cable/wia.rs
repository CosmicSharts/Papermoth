//! Scanners with a Windows driver, through Windows Image Acquisition (WIA 2). Mostly on a cable;
//! scanners on the network that were added in the Windows settings show up here too.

use super::{best_dpi, by_words, dib, scanner};
use crate::scan::{Abilities, Colour, Event, Feeder, Limits, Page, Paper, Settings, Source, Stage, State};
use crate::{Cancel, Found, Scanner, Trouble};
use std::mem::ManuallyDrop;
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;
use windows::Win32::Devices::ImageAcquisition::*;
use windows::Win32::Foundation::{E_ACCESSDENIED, S_FALSE};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, PROPSPEC, PROPSPEC_0, PROPVARIANT};
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IStream, STREAM_SEEK_SET};
use windows::Win32::System::Variant::{VT_CLSID, VT_I4, VT_VECTOR};
use windows::core::{BSTR, Error, GUID, Interface, implement};

// Values from the headers of WIA.
const ONE_FILE_PER_PAGE: i32 = 2;
const COLOUR: i32 = 3;
const GREY: i32 = 2;
/// How a property tells what may be set: a range, or a list.
const RANGE: u32 = 0x10;
const LIST: u32 = 0x20;

struct Com(bool);
impl Com {
    fn new() -> Com {
        // SAFETY: undone when dropped, if it did anything.
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: the other half of `new`.
            unsafe { CoUninitialize() }
        }
    }
}

fn trouble(e: Error) -> Trouble {
    match e.code() {
        WIA_ERROR_PAPER_JAM | WIA_ERROR_PAPER_PROBLEM => Trouble::PaperJam,
        WIA_ERROR_PAPER_EMPTY => Trouble::FeederEmpty,
        WIA_ERROR_COVER_OPEN => Trouble::LidOpen,
        WIA_ERROR_MULTI_FEED => Trouble::TwoSheets,
        WIA_ERROR_BUSY | WIA_ERROR_DEVICE_LOCKED => Trouble::Busy,
        WIA_ERROR_WARMING_UP => Trouble::Asleep,
        WIA_ERROR_OFFLINE | WIA_ERROR_ITEM_DELETED | WIA_S_NO_DEVICE_AVAILABLE => Trouble::OutOfReach,
        WIA_ERROR_DEVICE_COMMUNICATION => Trouble::Dropped,
        WIA_ERROR_USER_INTERVENTION | WIA_ERROR_LAMP_OFF => Trouble::OutOfOrder,
        S_FALSE => Trouble::Cancelled,
        E_ACCESSDENIED => Trouble::NotAllowed,
        c => {
            let said = e.message();
            by_words(&said).unwrap_or_else(|| Trouble::Cable(if said.is_empty() { format!("number {:08X}", c.0) } else { said }))
        }
    }
}

/// Run this on a thread of its own: drivers can take their time, and stopping must not wait for them.
fn apart<T: Send + 'static>(cancel: &Cancel, f: impl FnOnce() -> Result<T, Trouble> + Send + 'static) -> Result<T, Trouble> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _com = Com::new();
        let _ = tx.send(f());
    });
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(r) => return r,
            Err(RecvTimeoutError::Disconnected) => return Err(Trouble::Cable("the driver broke down".into())),
            Err(_) => cancel.check()?,
        }
    }
}

fn spec(id: u32) -> PROPSPEC {
    // 1: by number.
    PROPSPEC { ulKind: windows::Win32::System::Com::StructuredStorage::PROPSPEC_KIND(1), Anonymous: PROPSPEC_0 { propid: id } }
}
fn get(s: &IWiaPropertyStorage, id: u32) -> Option<PROPVARIANT> {
    let mut v = [PROPVARIANT::default()];
    // SAFETY: one name and room for one value.
    unsafe { s.ReadMultiple(1, &spec(id), v.as_mut_ptr()) }.ok()?;
    v.into_iter().next()
}
fn long(s: &IWiaPropertyStorage, id: u32) -> Option<i32> {
    i32::try_from(&get(s, id)?).ok()
}
fn text(s: &IWiaPropertyStorage, id: u32) -> String {
    get(s, id).and_then(|v| BSTR::try_from(&v).ok()).map(|b| b.to_string()).unwrap_or_default()
}
fn set(s: &IWiaPropertyStorage, id: u32, v: i32) -> Result<(), Error> {
    let v = PROPVARIANT::from(v);
    // SAFETY: one name and one value. 2 is where the numbers of a program's own properties start.
    unsafe { s.WriteMultiple(1, &spec(id), &v, 2) }
}
fn set_guid(s: &IWiaPropertyStorage, id: u32, mut g: GUID) -> Result<(), Error> {
    // It only points at the value, so it must not clear it away.
    let mut v = ManuallyDrop::new(PROPVARIANT::default());
    // SAFETY: the kind matches the pointer, which lives longer than the call.
    unsafe {
        let inside = &mut *v.Anonymous.Anonymous;
        inside.vt = VT_CLSID;
        inside.Anonymous.puuid = &mut g;
        s.WriteMultiple(1, &spec(id), &*v, 2)
    }
}
/// What may be set: the numbers in a list, or the lowest and highest of a range.
enum May {
    These(Vec<i32>),
    Between(i32, i32),
}
fn may(s: &IWiaPropertyStorage, id: u32) -> Option<May> {
    let mut flags = 0;
    let mut v = PROPVARIANT::default();
    // SAFETY: one name, one set of flags, one value; the list belongs to the value.
    unsafe {
        s.GetPropertyAttributes(1, &spec(id), &mut flags, &mut v).ok()?;
        let inside = &*v.Anonymous.Anonymous;
        if inside.vt != windows::Win32::System::Variant::VARENUM(VT_VECTOR.0 | VT_I4.0) {
            return None;
        }
        let l = inside.Anonymous.cal;
        if l.pElems.is_null() {
            return None;
        }
        let l = std::slice::from_raw_parts(l.pElems, l.cElems as usize);
        if flags & RANGE != 0 && l.len() >= 3 {
            Some(May::Between(l[0], l[2]))
        } else if flags & LIST != 0 && l.len() > 2 {
            // The number of values and the usual one stand in front.
            Some(May::These(l[2..].to_vec()))
        } else {
            None
        }
    }
}

fn manager() -> Result<IWiaDevMgr2, Trouble> {
    // SAFETY: a plain call.
    unsafe { CoCreateInstance(&WiaDevMgr2, None, CLSCTX_LOCAL_SERVER) }.map_err(trouble)
}

/// Key and name of every scanner Windows knows.
fn list() -> Result<Vec<(String, String)>, Trouble> {
    let mut v = vec![];
    // SAFETY: plain calls with room for one answer each.
    unsafe {
        let all = manager()?.EnumDeviceInfo(WIA_DEVINFO_ENUM_LOCAL as i32).map_err(trouble)?;
        loop {
            let (mut s, mut n) = (None, 0);
            if all.Next(1, &mut s, &mut n).is_err() || n == 0 {
                return Ok(v);
            }
            let Some(s) = s else { return Ok(v) };
            // The upper half says what it is: 1 is a scanner, 2 a camera, 3 a webcam.
            if long(&s, WIA_DIP_DEV_TYPE).unwrap_or(0) >> 16 != 1 {
                continue;
            }
            let key = text(&s, WIA_DIP_DEV_ID);
            if !key.is_empty() {
                v.push((key, text(&s, WIA_DIP_DEV_NAME)));
            }
        }
    }
}

pub(super) fn look(stop: &Cancel, on: &mut dyn FnMut(Found)) {
    let _com = Com::new();
    let mut told: Vec<Scanner> = vec![];
    let mut looked = false;
    while !stop.is_cancelled() {
        if let Ok(l) = list() {
            let now: Vec<Scanner> = l.iter().map(|(key, name)| scanner(key, name, key)).collect();
            for o in told.iter().filter(|o| !now.iter().any(|n| n.id == o.id)) {
                on(Found::Gone(o.id.clone()));
            }
            for n in now.iter().filter(|n| !told.contains(n)) {
                on(Found::Here((*n).clone()));
            }
            told = now;
        }
        if !looked {
            looked = true;
            on(Found::Looked);
        }
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(100));
            if stop.is_cancelled() {
                return;
            }
        }
    }
}

/// Does Windows still have it?
pub(super) fn here(key: &str) -> bool {
    let key = key.to_string();
    apart(&Cancel::new(), move || Ok(list()?.iter().any(|l| l.0 == key))).unwrap_or(false)
}

/// The scanner itself, and its glass and its feeder.
struct Device {
    root: IWiaPropertyStorage,
    glass: Option<IWiaItem2>,
    feeder: Option<IWiaItem2>,
}
fn open(key: &str) -> Result<Device, Trouble> {
    // SAFETY: plain calls.
    unsafe {
        let root = manager()?.CreateDevice(0, &BSTR::from(key)).map_err(trouble)?;
        let mut d = Device { root: root.cast().map_err(trouble)?, glass: None, feeder: None };
        let all = root.EnumChildItems(None).map_err(trouble)?;
        loop {
            let (mut i, mut n) = (None, 0);
            if all.Next(1, &mut i, &mut n).is_err() || n == 0 {
                break;
            }
            let Some(i) = i else { break };
            match i.GetItemCategory() {
                Ok(WIA_CATEGORY_FEEDER) => d.feeder = Some(i),
                Ok(WIA_CATEGORY_FLATBED) => d.glass = Some(i),
                _ => {}
            }
        }
        if d.glass.is_none() && d.feeder.is_none() {
            return Err(Trouble::Cable("its driver has neither glass nor feeder".into()));
        }
        Ok(d)
    }
}
impl Device {
    fn both(&self) -> bool {
        self.feeder.is_some() && long(&self.root, WIA_DPS_DOCUMENT_HANDLING_CAPABILITIES).unwrap_or(0) as u32 & DUP != 0
    }
    fn paper(&self) -> Feeder {
        match long(&self.root, WIA_DPS_DOCUMENT_HANDLING_STATUS) {
            _ if self.feeder.is_none() => Feeder::Unknown,
            None => Feeder::Unknown,
            Some(s) if s as u32 & FEED_READY != 0 => Feeder::Loaded,
            Some(_) => Feeder::Empty,
        }
    }
    fn limits(&self, item: &IWiaItem2, feeder: bool) -> Result<Limits, Trouble> {
        let s: IWiaPropertyStorage = item.cast().map_err(trouble)?;
        // In thousandths of an inch.
        let (rw, rh) = if feeder { (WIA_DPS_HORIZONTAL_SHEET_FEED_SIZE, WIA_DPS_VERTICAL_SHEET_FEED_SIZE) } else { (WIA_DPS_HORIZONTAL_BED_SIZE, WIA_DPS_VERTICAL_BED_SIZE) };
        let size = |id, root| long(&s, id).filter(|v| *v > 500).or(long(&self.root, root)).unwrap_or(0) as f32 * 0.0254;
        let dpi = match may(&s, WIA_IPS_XRES) {
            Some(May::These(l)) => l.into_iter().filter(|d| *d > 0).map(|d| d as u32).collect(),
            Some(May::Between(a, b)) => [75, 100, 150, 200, 300, 400, 600, 1200].into_iter().filter(|d| (a..=b).contains(d)).map(|d| d as u32).collect(),
            None => vec![100, 200, 300, 600],
        };
        let mut colours = vec![Colour::Colour, Colour::Grey];
        if let Some(May::These(l)) = may(&s, WIA_IPA_DATATYPE) {
            colours.retain(|c| l.contains(&if *c == Colour::Colour { COLOUR } else { GREY }));
        }
        if colours.is_empty() {
            colours.push(Colour::Colour);
        }
        Ok(Limits { width_mm: size(WIA_IPS_MAX_HORIZONTAL_SIZE, rw), height_mm: size(WIA_IPS_MAX_VERTICAL_SIZE, rh), colours, dpi })
    }
}

pub(super) fn abilities(s: &Scanner, key: &str, cancel: &Cancel) -> Result<(Abilities, State), Trouble> {
    let (key, name) = (key.to_string(), s.name.clone());
    apart(cancel, move || {
        let d = open(&key)?;
        let mut a = Abilities { name, ..Default::default() };
        if let Some(i) = &d.glass {
            a.glass = Some(d.limits(i, false)?);
        }
        if let Some(i) = &d.feeder {
            let l = d.limits(i, true)?;
            a.both_sides = d.both().then(|| l.clone());
            a.feeder = Some(l);
        }
        Ok((a, State { ready: true, feeder: d.paper(), trouble: None }))
    })
}

enum News {
    /// The place it settled for: glass or feeder, both sides, sharpness.
    Begun(Source, bool, u32),
    Page(Vec<u8>),
    Over(Result<(), Trouble>),
}

/// Takes the pages from the driver.
#[implement(IWiaTransferCallback)]
struct Taker {
    tx: Sender<News>,
    now: Mutex<Option<IStream>>,
    cancel: Cancel,
    transfer: IWiaTransfer,
}
impl IWiaTransferCallback_Impl for Taker_Impl {
    fn TransferCallback(&self, _flags: i32, what: *const WiaTransferParams) -> windows::core::Result<()> {
        if self.cancel.is_cancelled() {
            // SAFETY: a plain request.
            let _ = unsafe { self.transfer.Cancel() };
            return Err(Error::from_hresult(S_FALSE));
        }
        // SAFETY: the driver's own note, or nothing.
        let Some(what) = (unsafe { what.as_ref() }) else { return Ok(()) };
        if what.lMessage as u32 == WIA_TRANSFER_MSG_END_OF_STREAM
            && let Some(s) = self.now.lock().ok().and_then(|mut n| n.take())
        {
            let _ = self.tx.send(News::Page(all_of(&s)));
        }
        Ok(())
    }
    fn GetNextStream(&self, _flags: i32, _name: &BSTR, _full: &BSTR) -> windows::core::Result<IStream> {
        if self.cancel.is_cancelled() {
            return Err(Error::from_hresult(S_FALSE));
        }
        // SAFETY: a new stream in memory that cleans up after itself.
        let s = unsafe { CreateStreamOnHGlobal(Default::default(), true) }?;
        if let Ok(mut n) = self.now.lock() {
            *n = Some(s.clone());
        }
        Ok(s)
    }
}
fn all_of(s: &IStream) -> Vec<u8> {
    let mut v = vec![];
    let mut part = vec![0u8; 1 << 20];
    // SAFETY: never asks for more than there is room for.
    unsafe {
        let _ = s.Seek(0, STREAM_SEEK_SET, None);
        loop {
            let mut n = 0;
            if s.Read(part.as_mut_ptr().cast(), part.len() as u32, Some(&mut n)).is_err() || n == 0 {
                return v;
            }
            v.extend_from_slice(&part[..n as usize]);
        }
    }
}

fn work(key: &str, settings: &Settings, cancel: &Cancel, tx: &Sender<News>) -> Result<(), Trouble> {
    let d = open(key)?;
    let paper = d.paper();
    let feeder = match settings.source {
        Source::Glass if d.glass.is_some() => false,
        Source::Feeder if d.feeder.is_some() => true,
        Source::Glass => return Err(Trouble::NotOffered("it has no glass".into())),
        Source::Feeder => return Err(Trouble::NotOffered("it has no feeder".into())),
        Source::Auto => d.glass.is_none() || paper == Feeder::Loaded,
    };
    if feeder && paper == Feeder::Empty {
        return Err(Trouble::FeederEmpty);
    }
    let item = if feeder { &d.feeder } else { &d.glass };
    let item = item.as_ref().ok_or(Trouble::OutOfReach)?;
    let l = d.limits(item, feeder)?;
    let dpi = best_dpi(&l.dpi, settings.dpi);
    let both = settings.both_sides && feeder && d.both();
    let s: IWiaPropertyStorage = item.cast().map_err(trouble)?;

    set_guid(&s, WIA_IPA_FORMAT, WiaImgFmt_BMP).map_err(trouble)?;
    let _ = set(&s, WIA_IPA_TYMED, ONE_FILE_PER_PAGE);
    let colour = l.colours.contains(&settings.colour).then_some(settings.colour).unwrap_or(l.colours[0]);
    let (kind, depth) = if colour == Colour::Colour { (COLOUR, 24) } else { (GREY, 8) };
    set(&s, WIA_IPA_DATATYPE, kind).map_err(trouble)?;
    let _ = set(&s, WIA_IPA_DEPTH, depth);
    if feeder {
        let _ = set(&s, WIA_IPS_DOCUMENT_HANDLING_SELECT, if both { DUPLEX } else { FRONT_ONLY } as i32);
        // 0: as many as there are.
        let _ = set(&s, WIA_IPS_PAGES, 0);
    }
    set(&s, WIA_IPS_XRES, dpi as i32).map_err(trouble)?;
    let _ = set(&s, WIA_IPS_YRES, dpi as i32);
    let _ = set(&s, WIA_IPS_XPOS, 0);
    let _ = set(&s, WIA_IPS_YPOS, 0);
    let (mut w, mut h) = (l.width_mm, l.height_mm);
    if let Paper::Size(a, b) = settings.paper {
        (w, h) = (w.min(a), h.min(b));
    }
    // Feeders for long strips offer metres. A sheet is not longer than this.
    h = h.min(440.);
    for (id, mm) in [(WIA_IPS_XEXTENT, w), (WIA_IPS_YEXTENT, h)] {
        let mut n = (mm / 25.4 * dpi as f32) as i32;
        if let Some(May::Between(_, most)) = may(&s, id) {
            n = n.min(most);
        }
        if n > 8 {
            let _ = set(&s, id, n);
        }
    }
    let _ = tx.send(News::Begun(if feeder { Source::Feeder } else { Source::Glass }, both, dpi));
    let transfer: IWiaTransfer = item.cast().map_err(trouble)?;
    let taker: IWiaTransferCallback = Taker { tx: tx.clone(), now: Mutex::new(None), cancel: cancel.clone(), transfer: transfer.clone() }.into();
    // SAFETY: the taker counts its own users.
    let r = unsafe { transfer.Download(0, &taker) }.map_err(trouble);
    cancel.check()?;
    r
}

pub(super) fn scan(_s: &Scanner, key: &str, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    on(Event::Stage(Stage::Connecting));
    let (tx, rx) = channel();
    let (k, how, stop) = (key.to_string(), settings.clone(), cancel.clone());
    std::thread::spawn(move || {
        let _com = Com::new();
        let r = work(&k, &how, &stop, &tx);
        let _ = tx.send(News::Over(r));
    });
    let (mut source, mut both, mut dpi) = (Source::Glass, false, settings.dpi);
    let mut pages = 0;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(News::Begun(s, b, d)) => {
                (source, both, dpi) = (s, b, d);
                on(Event::Stage(Stage::Scanning(1)));
            }
            Ok(News::Page(file)) => {
                let mut picture = dib::open(&file, dpi as f32)?;
                if settings.colour == Colour::Grey && picture.colour {
                    picture = picture.grey();
                }
                pages += 1;
                on(Event::Page(Page { number: pages, source, back: both && pages % 2 == 0, whole: true, picture, jpeg: None }));
                if source == Source::Feeder {
                    on(Event::Stage(Stage::Scanning(pages + 1)));
                }
            }
            // The feeder ran empty after the last page: that is how it should be.
            Ok(News::Over(Err(Trouble::FeederEmpty))) if pages > 0 => return Ok(pages),
            Ok(News::Over(Err(t))) => return Err(t),
            Ok(News::Over(Ok(()))) if pages == 0 => return Err(if source == Source::Feeder { Trouble::FeederEmpty } else { Trouble::Cable("it sent no page".into()) }),
            Ok(News::Over(Ok(()))) => return Ok(pages),
            Err(RecvTimeoutError::Disconnected) => return Err(Trouble::Cable("the driver broke down".into())),
            // The driver is told to stop at its next word. The person does not have to wait for that.
            Err(_) => cancel.check()?,
        }
    }
}
