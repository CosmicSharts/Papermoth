//! Scanners on a cable, through the Mac's own scanner support (Image Capture).
//!
//! The Mac tells its news on the main thread, so the main thread has to run its event loop, as every
//! program with a window does. Everything here is asked on the main thread too; the caller waits on
//! its own thread.

use super::{Want, best_dpi, scanner};
use crate::picture::Picture;
use crate::scan::{Abilities, Colour, Event, Feeder, Limits, Page, Paper, Settings, Source, Stage, State};
use crate::{Cancel, Found, Scanner, Trouble};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, NSObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSArray, NSError, NSNumber, NSRect, NSSize, NSString, NSURL};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

// Values from the headers of Image Capture.
const SCANNERS: usize = 0x2;
const ON_A_CABLE: usize = 0x100;
const ON_THE_NETWORK: usize = 0x400;
const GLASS: usize = 0;
const FEEDER: usize = 3;
const INCHES: usize = 0;
const GREY: usize = 1;
const RGB: usize = 2;
const TO_FILES: usize = 0;

#[repr(C)]
struct Queue {
    _opaque: [u8; 0],
}
unsafe extern "C" {
    static _dispatch_main_q: Queue;
    fn dispatch_async_f(queue: *const Queue, context: *mut c_void, work: extern "C" fn(*mut c_void));
    fn pthread_main_np() -> i32;
}

/// An object that is only touched on the main thread but handed about between threads.
#[derive(Clone)]
struct Thing(Retained<AnyObject>);
// SAFETY: see above. Counting references may be done anywhere.
unsafe impl Send for Thing {}
unsafe impl Sync for Thing {}
impl Thing {
    fn it(&self) -> &AnyObject {
        &self.0
    }
}

/// Run this on the main thread and wait for what it gives, but not for ever.
fn on_main<T: Send + 'static>(patience: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    // SAFETY: a plain question.
    if unsafe { pthread_main_np() } != 0 {
        return Some(autoreleasepool(|_| f()));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let work: Box<dyn FnOnce() + Send> = Box::new(move || {
        let _ = tx.send(autoreleasepool(|_| f()));
    });
    extern "C" fn go(x: *mut c_void) {
        // SAFETY: the box made below; the queue calls this once.
        let work = unsafe { Box::from_raw(x.cast::<Box<dyn FnOnce() + Send>>()) };
        // A panic must not travel through the system's code.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    }
    // SAFETY: the main queue lives as long as the program; `go` takes the box back.
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, Box::into_raw(Box::new(work)).cast(), go) };
    rx.recv_timeout(patience).ok()
}
fn ask<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Trouble> {
    on_main(Duration::from_secs(20), f).ok_or_else(|| Trouble::Cable("the program does not answer".into()))
}

/// What the Mac has told us.
enum News {
    Opened(Option<Trouble>),
    Closed,
    Ready,
    Chosen(Option<Trouble>),
    File(PathBuf),
    Over(Option<Trouble>),
    Upset(Trouble),
    Unplugged,
}

struct Device {
    key: String,
    name: String,
    thing: Thing,
}
#[derive(Default)]
struct Desk {
    devices: Vec<Device>,
    /// Goes up whenever a scanner comes or goes.
    changes: u64,
    /// The Mac has looked at everything that is plugged in.
    looked: bool,
    news: VecDeque<News>,
}
static DESK: Mutex<Desk> = Mutex::new(Desk { devices: vec![], changes: 0, looked: false, news: VecDeque::new() });
static BELL: Condvar = Condvar::new();
/// Only one thing at a time may be done with a scanner.
static TURN: Mutex<()> = Mutex::new(());

fn desk<T>(f: impl FnOnce(&mut Desk) -> T) -> T {
    let mut d = DESK.lock().unwrap_or_else(|e| e.into_inner());
    let r = f(&mut d);
    drop(d);
    BELL.notify_all();
    r
}
fn tell(n: News) {
    desk(|d| d.news.push_back(n));
}

fn words(x: Option<Retained<NSString>>) -> String {
    x.map(|s| s.to_string()).unwrap_or_default()
}

/// The numbers are those of `ImageCaptureConstants.h`.
fn trouble(e: Option<&NSError>) -> Option<Trouble> {
    let e = e?;
    let said = e.localizedDescription().to_string();
    Some(match e.code() {
        0 => return None,
        -9924 => Trouble::Cancelled,
        -9925 | -9926 | -9914 | -21347 => Trouble::Busy,
        -9901 | -9915 | -9916 | -9917 | -21344 | -21345 | -21350 => Trouble::OutOfReach,
        -9900 | -9923 | -9956 | -21349 | -21348 => Trouble::Dropped,
        -9953 => Trouble::Password,
        -21343 => Trouble::NotAllowed,
        code => super::by_words(&said).unwrap_or_else(|| Trouble::Cable(if said.is_empty() { format!("number {code}") } else { said })),
    })
}

define_class!(
    // SAFETY: NSObject asks nothing of the classes made from it, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "PlatenScannerListener"]
    struct Listener;

    // The methods and their types are those of ICDeviceBrowserDelegate, ICDeviceDelegate and
    // ICScannerDeviceDelegate.
    impl Listener {
        #[unsafe(method(deviceBrowser:didAddDevice:moreComing:))]
        fn added(&self, _browser: &AnyObject, device: &AnyObject, _more: bool) {
            // SAFETY: plain properties of ICDevice; `delegate` is not retained, and the listener never goes.
            unsafe {
                let kind: usize = msg_send![device, type];
                if kind & SCANNERS == 0 {
                    return;
                }
                let _: () = msg_send![device, setDelegate: self];
                let name = words(msg_send![device, name]);
                let mut key = words(msg_send![device, persistentIDString]);
                if key.is_empty() {
                    key = words(msg_send![device, UUIDString]);
                }
                if key.is_empty() {
                    key = name.clone();
                }
                let thing = Thing(msg_send![device, self]);
                desk(|d| {
                    d.devices.retain(|o| o.key != key);
                    d.devices.push(Device { key, name, thing });
                    d.changes += 1;
                });
            }
        }
        #[unsafe(method(deviceBrowser:didRemoveDevice:moreGoing:))]
        fn removed(&self, _browser: &AnyObject, device: &AnyObject, _more: bool) {
            gone(device);
        }
        #[unsafe(method(deviceBrowserDidEnumerateLocalDevices:))]
        fn looked(&self, _browser: &AnyObject) {
            desk(|d| d.looked = true);
        }
        #[unsafe(method(didRemoveDevice:))]
        fn removed_too(&self, device: &AnyObject) {
            gone(device);
        }
        #[unsafe(method(device:didOpenSessionWithError:))]
        fn opened(&self, _device: &AnyObject, e: Option<&NSError>) {
            tell(News::Opened(trouble(e)));
        }
        #[unsafe(method(device:didCloseSessionWithError:))]
        fn closed(&self, _device: &AnyObject, _e: Option<&NSError>) {
            tell(News::Closed);
        }
        #[unsafe(method(deviceDidBecomeReady:))]
        fn ready(&self, _device: &AnyObject) {
            tell(News::Ready);
        }
        #[unsafe(method(device:didEncounterError:))]
        fn upset(&self, _device: &AnyObject, e: Option<&NSError>) {
            if let Some(t) = trouble(e) {
                tell(News::Upset(t));
            }
        }
        #[unsafe(method(scannerDevice:didSelectFunctionalUnit:error:))]
        fn chosen(&self, _device: &AnyObject, _unit: Option<&AnyObject>, e: Option<&NSError>) {
            tell(News::Chosen(trouble(e)));
        }
        #[unsafe(method(scannerDevice:didScanToURL:))]
        fn file(&self, _device: &AnyObject, url: Option<&NSURL>) {
            if let Some(p) = url.and_then(|u| u.path()) {
                tell(News::File(p.to_string().into()));
            }
        }
        #[unsafe(method(scannerDevice:didCompleteScanWithError:))]
        fn over(&self, _device: &AnyObject, e: Option<&NSError>) {
            tell(News::Over(trouble(e)));
        }
    }
);

fn gone(device: &AnyObject) {
    desk(|d| {
        d.devices.retain(|o| !std::ptr::eq(o.thing.it(), device));
        d.changes += 1;
        d.news.push_back(News::Unplugged);
    });
}

/// Start watching for scanners, once for the whole program.
fn watch() -> bool {
    static BROWSER: OnceLock<Option<(Thing, Thing)>> = OnceLock::new();
    let start = || {
        // Loaded only now, so that the program starts without waiting for it.
        // SAFETY: a framework of the system, loaded for good.
        let lib = unsafe { libc::dlopen(c"/System/Library/Frameworks/ImageCaptureCore.framework/ImageCaptureCore".as_ptr(), libc::RTLD_LAZY) };
        if lib.is_null() {
            return None;
        }
        let class = AnyClass::get(c"ICDeviceBrowser")?;
        let places = if std::env::var_os("PLATEN_CABLE_ALL").is_some() { ON_A_CABLE | ON_THE_NETWORK } else { ON_A_CABLE };
        // SAFETY: plain calls of ICDeviceBrowser. It does not retain its listener, so that one is kept.
        unsafe {
            let ears: Retained<Listener> = msg_send![Listener::alloc(), init];
            let browser: Retained<AnyObject> = msg_send![class, new];
            let ears: Retained<AnyObject> = ears.into();
            let _: () = msg_send![&*browser, setDelegate: &*ears];
            let _: () = msg_send![&*browser, setBrowsedDeviceTypeMask: SCANNERS | places];
            let _: () = msg_send![&*browser, start];
            Some((Thing(browser), Thing(ears)))
        }
    };
    on_main(Duration::from_secs(3), move || BROWSER.get_or_init(start).is_some()).unwrap_or(false)
}

/// Wait until this gives something. `None` when the time is up.
fn wait<T>(until: Instant, cancel: &Cancel, mut f: impl FnMut(&mut Desk) -> Option<T>) -> Result<Option<T>, Trouble> {
    let mut d = DESK.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(t) = f(&mut d) {
            return Ok(Some(t));
        }
        cancel.check()?;
        if Instant::now() >= until {
            return Ok(None);
        }
        d = BELL.wait_timeout(d, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
    }
}

pub(super) fn look(stop: &Cancel, on: &mut dyn FnMut(Found)) {
    if !watch() {
        return;
    }
    let end = Instant::now() + Duration::from_secs(3);
    let mut told: Vec<Scanner> = vec![];
    let (mut seen, mut looked) = (None, false);
    while !stop.is_cancelled() {
        let next = wait(if looked { Instant::now() + Duration::from_secs(3600) } else { end }, stop, |d| {
            (seen != Some(d.changes) || (d.looked && !looked)).then(|| {
                let now: Vec<Scanner> = d.devices.iter().map(|x| scanner(&x.key, &x.name, &x.key)).collect();
                (d.changes, d.looked, now)
            })
        });
        match next {
            Err(_) => return,
            Ok(None) => {}
            Ok(Some((changes, done, now))) => {
                for o in told.iter().filter(|o| !now.iter().any(|n| n.id == o.id)) {
                    on(Found::Gone(o.id.clone()));
                }
                for n in now.iter().filter(|n| !told.contains(n)) {
                    on(Found::Here((*n).clone()));
                }
                told = now;
                seen = Some(changes);
                if !done {
                    continue;
                }
            }
        }
        if !looked {
            looked = true;
            on(Found::Looked);
        }
    }
}

/// Is it still plugged in?
pub(super) fn here(key: &str) -> bool {
    watch() && desk(|d| d.devices.iter().any(|x| x.key == key))
}

/// A scanner that has been opened for us. Closed again when dropped.
struct Session {
    device: Thing,
    _turn: std::sync::MutexGuard<'static, ()>,
}
impl Drop for Session {
    fn drop(&mut self) {
        let d = self.device.clone();
        desk(|d| d.news.clear());
        // SAFETY: a plain request.
        let _ = on_main(Duration::from_secs(5), move || unsafe {
            let _: () = msg_send![d.it(), requestCloseSession];
        });
        // The next one can only open it when it is closed.
        let _ = wait(Instant::now() + Duration::from_secs(5), &Cancel::new(), |d| d.news.iter().any(|n| matches!(n, News::Closed | News::Unplugged)).then_some(()));
    }
}

/// The next piece of news that this finds interesting. Bad news comes back as trouble.
fn hear<T>(seconds: u64, cancel: &Cancel, mut f: impl FnMut(News) -> Option<Result<T, Trouble>>) -> Result<T, Trouble> {
    let r = wait(Instant::now() + Duration::from_secs(seconds), cancel, |d| {
        while let Some(n) = d.news.pop_front() {
            match n {
                News::Unplugged => return Some(Err(Trouble::OutOfReach)),
                News::Upset(t) => return Some(Err(t)),
                n => {
                    if let Some(r) = f(n) {
                        return Some(r);
                    }
                }
            }
        }
        None
    })?;
    r.unwrap_or(Err(Trouble::Asleep))
}

fn open(key: &str, cancel: &Cancel) -> Result<Session, Trouble> {
    let turn = loop {
        match TURN.try_lock() {
            Ok(t) => break t,
            Err(std::sync::TryLockError::Poisoned(t)) => break t.into_inner(),
            Err(_) => {
                cancel.check()?;
                std::thread::sleep(Duration::from_millis(30));
            }
        }
    };
    if !watch() {
        return Err(Trouble::Cable("the program does not answer".into()));
    }
    let find = |d: &mut Desk| d.devices.iter().find(|x| x.key == key).map(|x| x.thing.clone());
    let device = wait(Instant::now() + Duration::from_secs(4), cancel, find)?.ok_or(Trouble::OutOfReach)?;
    desk(|d| d.news.clear());
    let d = device.clone();
    // SAFETY: a plain request; the answer comes to the listener.
    ask(move || unsafe {
        let _: () = msg_send![d.it(), requestOpenSession];
    })?;
    let s = Session { device, _turn: turn };
    hear(60, cancel, |n| match n {
        News::Opened(None) => Some(Ok(())),
        News::Opened(Some(t)) => Some(Err(t)),
        _ => None,
    })?;
    // It then chooses its glass or its feeder by itself. Some never say that they are ready.
    let _ = wait(Instant::now() + Duration::from_secs(8), cancel, |d| d.news.iter().any(|n| matches!(n, News::Chosen(_))).then_some(()))?;
    desk(|d| d.news.retain(|n| !matches!(n, News::Chosen(_) | News::Ready)));
    Ok(s)
}

/// The numbers in an NSIndexSet.
fn numbers(set: Option<Retained<AnyObject>>) -> Vec<u32> {
    let Some(set) = set else { return vec![] };
    let mut v = vec![];
    // SAFETY: NSIndexSet; NSNotFound is the largest signed number.
    unsafe {
        let mut n: usize = msg_send![&*set, firstIndex];
        while n < isize::MAX as usize && v.len() < 5000 {
            v.push(n as u32);
            n = msg_send![&*set, indexGreaterThanIndex: n];
        }
    }
    v
}

/// What the unit that is chosen now can do.
struct Unit {
    kind: usize,
    limits: Limits,
    both: bool,
    loaded: bool,
}

/// Glass or feeder, now chosen in this scanner.
fn unit(d: &AnyObject) -> Option<Retained<AnyObject>> {
    // SAFETY: a plain property.
    unsafe { msg_send![d, selectedFunctionalUnit] }
}

fn measure(u: &AnyObject) -> Unit {
    // SAFETY: plain properties of ICScannerFunctionalUnit and, for the feeder, of its own class.
    unsafe {
        let kind: usize = msg_send![u, type];
        let _: () = msg_send![u, setMeasurementUnit: INCHES];
        let mut size: NSSize = msg_send![u, physicalSize];
        let mut both = false;
        let mut loaded = false;
        if kind == FEEDER {
            both = msg_send![u, supportsDuplexScanning];
            loaded = msg_send![u, documentLoaded];
            if size.width < 1. || size.height < 1. {
                size = msg_send![u, documentSize];
            }
        }
        let mut dpi = numbers(msg_send![u, supportedResolutions]);
        let liked = numbers(msg_send![u, preferredResolutions]);
        // Some list every number there is.
        if dpi.len() > 40 && !liked.is_empty() {
            dpi = liked;
        }
        let limits = Limits { width_mm: size.width as f32 * 25.4, height_mm: size.height as f32 * 25.4, colours: vec![Colour::Colour, Colour::Grey], dpi };
        Unit { kind, limits, both, loaded }
    }
}

/// The units it has, in its own order.
fn kinds(d: &AnyObject) -> Vec<usize> {
    // SAFETY: an array of NSNumber.
    let list: Option<Retained<NSArray<NSNumber>>> = unsafe { msg_send![d, availableFunctionalUnitTypes] };
    list.map(|l| l.iter().map(|n| n.as_usize()).collect()).unwrap_or_default()
}

/// Choose glass or feeder and tell what it can do.
fn choose(s: &Session, kind: usize, cancel: &Cancel) -> Result<Unit, Trouble> {
    let d = s.device.clone();
    let now = ask(move || {
        let u = unit(d.it())?;
        let m = measure(&u);
        (m.kind == kind).then_some(m)
    })?;
    if let Some(m) = now {
        return Ok(m);
    }
    desk(|d| d.news.clear());
    let d = s.device.clone();
    // SAFETY: a plain request.
    ask(move || unsafe {
        let _: () = msg_send![d.it(), requestSelectFunctionalUnit: kind];
    })?;
    hear(30, cancel, |n| match n {
        News::Chosen(None) => Some(Ok(())),
        News::Chosen(Some(t)) => Some(Err(t)),
        _ => None,
    })?;
    let d = s.device.clone();
    ask(move || unit(d.it()).map(|u| measure(&u)))?.filter(|m| m.kind == kind).ok_or_else(|| Trouble::NotOffered(if kind == FEEDER { "it has no feeder" } else { "it has no glass" }.into()))
}

fn all(s: &Session, cancel: &Cancel) -> Result<Vec<Unit>, Trouble> {
    let d = s.device.clone();
    let mut v = vec![];
    let mut list = ask(move || kinds(d.it()))?;
    list.retain(|k| *k == GLASS || *k == FEEDER);
    // The feeder last: that is where pages are waiting, if there are any.
    list.sort();
    for k in list {
        v.push(choose(s, k, cancel)?);
    }
    if v.is_empty() { Err(Trouble::Cable("it has neither glass nor feeder".into())) } else { Ok(v) }
}

pub(super) fn abilities(scanner: &Scanner, key: &str, cancel: &Cancel) -> Result<(Abilities, State), Trouble> {
    let s = open(key, cancel)?;
    let mut a = Abilities { name: scanner.name.clone(), ..Default::default() };
    let mut state = State { ready: true, ..Default::default() };
    for u in all(&s, cancel)? {
        if u.kind == GLASS {
            a.glass = Some(u.limits);
        } else {
            a.both_sides = u.both.then(|| u.limits.clone());
            a.feeder = Some(u.limits);
            state.feeder = if u.loaded { Feeder::Loaded } else { Feeder::Empty };
        }
    }
    Ok((a, state))
}

/// Set the unit up on the main thread. Gives the sharpness it settled for.
fn set_up(d: &AnyObject, settings: &Settings, both: bool, folder: &str) -> Option<u32> {
    let u = unit(d)?;
    let m = measure(&u);
    let dpi = best_dpi(&m.limits.dpi, settings.dpi);
    // SAFETY: plain properties; the numbers are those of the headers.
    unsafe {
        let depths = numbers(msg_send![&*u, supportedBitDepths]);
        let _: () = msg_send![&*u, setPixelDataType: if settings.colour == Colour::Grey { GREY } else { RGB }];
        if depths.is_empty() || depths.contains(&8) {
            let _: () = msg_send![&*u, setBitDepth: 8usize];
        }
        let _: () = msg_send![&*u, setMeasurementUnit: INCHES];
        let _: () = msg_send![&*u, setResolution: dpi as usize];
        let want = Want::of(settings.paper);
        if m.kind == FEEDER {
            // The feeder knows sheets, not measures.
            let mut best: Option<(usize, f32)> = None;
            for t in numbers(msg_send![&*u, supportedDocumentTypes]) {
                let _: () = msg_send![&*u, setDocumentType: t as usize];
                let s: NSSize = msg_send![&*u, documentSize];
                let score = want.score(s.width as f32 * 25.4, s.height as f32 * 25.4);
                if best.is_none_or(|b| score < b.1) {
                    best = Some((t as usize, score));
                }
            }
            if let Some((t, _)) = best {
                let _: () = msg_send![&*u, setDocumentType: t];
            }
            if m.both {
                let _: () = msg_send![&*u, setDuplexScanningEnabled: both];
            }
        } else {
            let (mut w, mut h) = (m.limits.width_mm / 25.4, m.limits.height_mm / 25.4);
            if let Paper::Size(a, b) = settings.paper {
                (w, h) = (w.min(a / 25.4), h.min(b / 25.4));
            }
            let area = NSRect::new(objc2_foundation::NSPoint::new(0., 0.), NSSize::new(w as f64, h as f64));
            let _: () = msg_send![&*u, setScanArea: area];
        }
        let _: () = msg_send![d, setTransferMode: TO_FILES];
        let folder = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(folder), true);
        let _: () = msg_send![d, setDownloadsDirectory: &*folder];
        let _: () = msg_send![d, setDocumentName: &*NSString::from_str("page")];
        let _: () = msg_send![d, setDocumentUTI: &*NSString::from_str("public.jpeg")];
        let got: usize = msg_send![&*u, resolution];
        Some(got as u32)
    }
}

pub(super) fn scan(_scanner: &Scanner, key: &str, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    on(Event::Stage(Stage::Connecting));
    let s = open(key, cancel)?;
    let units = all(&s, cancel)?;
    let glass = units.iter().any(|u| u.kind == GLASS);
    let feeder = units.iter().find(|u| u.kind == FEEDER);
    let kind = match settings.source {
        Source::Glass if glass => GLASS,
        Source::Feeder if feeder.is_some() => FEEDER,
        Source::Glass => return Err(Trouble::NotOffered("it has no glass".into())),
        Source::Feeder => return Err(Trouble::NotOffered("it has no feeder".into())),
        Source::Auto if feeder.is_some_and(|f| f.loaded) || !glass => FEEDER,
        Source::Auto => GLASS,
    };
    if kind == FEEDER && settings.source == Source::Feeder && glass && feeder.is_some_and(|f| !f.loaded) {
        return Err(Trouble::FeederEmpty);
    }
    let both = settings.both_sides && kind == FEEDER && feeder.is_some_and(|f| f.both);
    match from(&s, kind, both, settings, cancel, on) {
        // Many drivers say that there is paper in the feeder because they cannot tell.
        Err(Trouble::FeederEmpty) if settings.source == Source::Auto && glass => from(&s, GLASS, false, settings, cancel, on),
        r => r,
    }
}

/// Scan from the glass or from the feeder.
fn from(s: &Session, kind: usize, both: bool, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    choose(s, kind, cancel)?;
    let folder = super::folder()?;
    let (d, place) = (s.device.clone(), folder.0.to_string_lossy().into_owned());
    let (colour, set) = (settings.colour, settings.clone());
    let dpi = ask(move || set_up(d.it(), &set, both, &place))?.ok_or_else(|| Trouble::Cable("it is not ready".into()))?;
    desk(|d| d.news.clear());
    on(Event::Stage(Stage::Scanning(1)));
    let d = s.device.clone();
    // SAFETY: a plain request.
    ask(move || unsafe {
        let _: () = msg_send![d.it(), requestScan];
    })?;

    enum Step {
        File(PathBuf),
        Over,
    }
    let mut pages = 0;
    let source = if kind == FEEDER { Source::Feeder } else { Source::Glass };
    let end = loop {
        // A page at the highest sharpness may take minutes.
        let step = hear(600, cancel, |n| match n {
            News::File(p) => Some(Ok(Step::File(p))),
            News::Over(None) => Some(Ok(Step::Over)),
            News::Over(Some(t)) => Some(Err(t)),
            _ => None,
        });
        match step {
            Ok(Step::File(p)) => {
                let bytes = std::fs::read(&p).map_err(|e| Trouble::Cable(e.to_string()))?;
                let _ = std::fs::remove_file(&p);
                let mut picture = Picture::open(&bytes)?;
                picture.dpi = dpi as f32;
                if colour == Colour::Grey {
                    picture = picture.grey();
                }
                pages += 1;
                on(Event::Page(Page { number: pages, source, back: both && pages % 2 == 0, whole: true, picture, jpeg: Some(bytes) }));
                if kind == FEEDER {
                    on(Event::Stage(Stage::Scanning(pages + 1)));
                }
            }
            Ok(Step::Over) => break Ok(()),
            Err(t) => break Err(t),
        }
    };
    if let Err(t) = end {
        let d = s.device.clone();
        // SAFETY: a plain request.
        let _ = ask(move || unsafe {
            let _: () = msg_send![d.it(), cancelScan];
        });
        let _ = wait(Instant::now() + Duration::from_secs(10), &Cancel::new(), |d| d.news.iter().any(|n| matches!(n, News::Over(_) | News::Unplugged)).then_some(()));
        // The feeder ran empty after the last page: that is how it should be.
        if t == Trouble::FeederEmpty && pages > 0 {
            return Ok(pages);
        }
        return Err(t);
    }
    if pages == 0 { Err(if kind == FEEDER { Trouble::FeederEmpty } else { Trouble::Cable("it sent no page".into()) }) } else { Ok(pages) }
}
