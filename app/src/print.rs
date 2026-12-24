//! Printing: a window that is there at once, with the settings of the printer and a true picture of every sheet.

use crate::app::{App, Shared};
use crate::dialogs::{Dialog, Pages, Say, Which, buttons, problem};
use crate::files::{plain_error, stem};
use crate::kit;
use crate::platform::{self, Ask};
use egui::{Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use papermoth_core::images::Pixels;
use papermoth_core::impose::{self, Extras, Fit, Options, Paper, Plan, Sheet, Side};
use papermoth_core::render::{Paint, Painter, Tile};
use papermoth_core::{Doc, Id, SaveOptions};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

/// A setting of a printer with everything that can be chosen.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub key: String,
    pub title: String,
    pub values: Vec<Value>,
    pub usual: usize,
}
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Value {
    pub id: String,
    pub title: String,
    /// For paper: its size in points, upright.
    pub size: Option<(f64, f64)>,
    pub edge: Option<[f64; 4]>,
}

pub const PAPER: &str = "PageSize";
pub const SIDES: &str = "Duplex";
pub const COLOR: &str = "ColorModel";
pub const TRAY: &str = "InputSlot";
pub const KIND: &str = "MediaType";
pub const QUALITY: &str = "cupsPrintQuality";

/// What goes to a printer besides the pages.
pub struct Order {
    pub printer: String,
    pub title: String,
    pub copies: u32,
    pub collate: bool,
    /// Only what differs from the usual settings of the printer.
    pub set: Vec<(String, String)>,
    /// All settings of the printer as its own window left them (Windows).
    pub raw: Vec<u8>,
}

const EDGE: f64 = 14.2;

/// Paper sizes by the names that printers use.
pub fn paper_size(n: &str) -> Option<(f64, f64)> {
    // `A4.Borderless` is A4, but the point in `na_letter_8.5x11in` belongs to a number.
    let base = match n.split_once('.') {
        Some((b, rest)) if !rest.starts_with(|c: char| c.is_ascii_digit()) => b,
        _ => n,
    };
    let base = base.trim_end_matches("Small").trim_end_matches("Transverse");
    let mm = |w: f64, h: f64| Some((w * 72. / 25.4, h * 72. / 25.4));
    let inch = |w: f64, h: f64| Some((w * 72., h * 72.));
    match base {
        "A3" => return mm(297., 420.),
        "A4" => return mm(210., 297.),
        "A5" => return mm(148., 210.),
        "A6" => return mm(105., 148.),
        "A2" => return mm(420., 594.),
        "B4" => return mm(257., 364.),
        "B5" => return mm(182., 257.),
        "ISOB5" | "EnvISOB5" => return mm(176., 250.),
        "Letter" => return inch(8.5, 11.),
        "Legal" => return inch(8.5, 14.),
        "Tabloid" | "Ledger" => return inch(11., 17.),
        "Executive" => return inch(7.25, 10.5),
        "Statement" => return inch(5.5, 8.5),
        "Oficio" => return inch(8.5, 13.4),
        "FanFoldGermanLegal" | "Folio" => return inch(8.5, 13.),
        "Env10" => return inch(4.125, 9.5),
        "EnvMonarch" => return inch(3.875, 7.5),
        "EnvDL" => return mm(110., 220.),
        "EnvC5" => return mm(162., 229.),
        "EnvC6" => return mm(114., 162.),
        "Postcard" => return mm(100., 148.),
        _ => {}
    }
    // Names such as `4x6`, `55x91mm` or `iso_a4_210x297mm`.
    let last = base.rsplit('_').next()?;
    let (last, metric) = match last.strip_suffix("mm") {
        Some(l) => (l, true),
        None => (last.strip_suffix("in").unwrap_or(last), false),
    };
    let (a, b) = last.split_once('x')?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    if metric { mm(a, b) } else { inch(a, b) }
}

/// A name for people from a name for programs.
fn plain(key: &str, id: &str) -> String {
    let known = [
        ("RGB", "Color"), ("CMYK", "Color"), ("Gray", "Shades of gray"), ("Black", "Black"), ("DeviceGray", "Shades of gray"), ("Main", "Main tray"),
        ("Auto", "Automatic"), ("Stationery", "Plain paper"), ("Photographic", "Photo paper"), ("Env10", "Envelope No. 10"), ("EnvDL", "Envelope DL"),
        ("EnvC5", "Envelope C5"), ("EnvC6", "Envelope C6"), ("EnvMonarch", "Envelope Monarch"), ("ByPassTray", "Bypass tray"), ("Manual", "Manual feed"),
        ("None", "One side"), ("DuplexNoTumble", "Both sides, turned on the long edge"), ("DuplexTumble", "Both sides, turned on the short edge"),
        ("FanFoldGermanLegal", "Folio"),
    ];
    if key != SIDES && id == "None" {
        return "None".into();
    }
    if let Some(k) = known.iter().find(|k| k.0 == id) {
        return k.1.into();
    }
    if let Some(b) = id.strip_suffix(".Borderless") {
        return format!("{}, without a border", plain(key, b));
    }
    if key == PAPER
        && let Some((w, h)) = paper_size(id)
        && id.contains('_')
    {
        return crate::bars::paper_name(w, h).map_or_else(|| format!("{:.0} × {:.0} mm", w * 25.4 / 72., h * 25.4 / 72.), String::from);
    }
    if key == PAPER && id.contains('x') && id.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        let t = id.replace('x', " × ");
        return if t.ends_with("mm") { t.replace("mm", " mm") } else { format!("{t} in") };
    }
    // `TrayTwo` becomes `Tray Two`.
    let mut out = String::new();
    let mut last = ' ';
    for c in id.chars() {
        if c.is_uppercase() && last.is_lowercase() || c.is_ascii_digit() && last.is_lowercase() {
            out.push(' ');
        }
        out.push(if c == '_' || c == '-' { ' ' } else { c });
        last = c;
    }
    out
}

/// Read `Key/Title: one *two three`, as the printing system of Macs and Linux tells the settings of a printer.
pub fn read_choices(t: &str) -> Vec<Choice> {
    let mut out: Vec<Choice> = vec![];
    for l in t.lines() {
        let Some((head, rest)) = l.split_once(':') else { continue };
        let (key, title) = head.split_once('/').unwrap_or((head, head));
        // Settings of ours, or of no use.
        if ["PageRegion", "Copies", "Collate", "number-up"].contains(&key) || key.starts_with("com.apple") {
            continue;
        }
        let mut c = Choice { key: key.into(), title: title.trim().into(), ..Default::default() };
        for w in rest.split_whitespace() {
            let (id, usual) = w.strip_prefix('*').map_or((w, false), |w| (w, true));
            // Names that only the printer's maker understands.
            if id.starts_with("Custom.") || id.contains(".") && !id.ends_with(".Borderless") && key != PAPER {
                continue;
            }
            let size = if key == PAPER { paper_size(id) } else { None };
            if key == PAPER && size.is_none() {
                continue;
            }
            if usual {
                c.usual = c.values.len();
            }
            c.values.push(Value { id: id.into(), title: plain(key, id), size, edge: id.ends_with(".Borderless").then_some([0.; 4]) });
        }
        if c.values.len() > 1 || key == PAPER && !c.values.is_empty() {
            c.title = match key {
                PAPER => "Paper".into(),
                SIDES => "Sides".into(),
                COLOR | "ColorMode" => "Color".into(),
                TRAY => "Tray".into(),
                KIND => "Kind of paper".into(),
                QUALITY | "OutputMode" => "Quality".into(),
                _ => c.title,
            };
            if key == COLOR {
                // Several kinds of color look the same to people.
                let mut seen = vec![];
                let usual = c.values[c.usual].clone();
                c.values.retain(|v| {
                    let new = !seen.contains(&v.title) || *v == usual;
                    seen.push(v.title.clone());
                    new
                });
                c.usual = c.values.iter().position(|v| *v == usual).unwrap_or(0);
            }
            if key == PAPER {
                let usual = c.values[c.usual].clone();
                let rank = |v: &Value| (!["A4", "Letter", "A3", "A5", "Legal"].contains(&v.id.as_str()), v.id.starts_with("Env"));
                c.values.sort_by_key(rank);
                c.usual = c.values.iter().position(|v| *v == usual).unwrap_or(0);
            }
            out.push(c);
        }
    }
    out
}

/// Edges on which a printer cannot print, from its description file.
pub fn read_edges(ppd: &str) -> BTreeMap<String, [f64; 4]> {
    let mut size: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for l in ppd.lines() {
        let part = |k: &str| -> Option<(String, Vec<f64>)> {
            let (name, v) = l.strip_prefix(k)?.split_once(':')?;
            let v = v.trim().trim_matches('"').split_whitespace().filter_map(|x| x.parse().ok()).collect();
            Some((name.split('/').next()?.trim().to_string(), v))
        };
        if let Some((n, v)) = part("*PaperDimension")
            && let [w, h] = v[..]
        {
            size.insert(n, (w, h));
        } else if let Some((n, v)) = part("*ImageableArea")
            && let [l, b, r, t] = v[..]
        {
            out.insert(n, [l, t, r, b]);
        }
    }
    for (n, e) in &mut out {
        if let Some((w, h)) = size.get(n) {
            *e = [e[0], h - e[1], w - e[2], e[3]].map(|x| x.clamp(0., 120.));
        }
    }
    out
}

// ---- Macs and Linux: the printing system CUPS --------------------------------------------

#[cfg(all(unix, not(target_arch = "wasm32")))]
mod system {
    use super::*;
    use std::process::Command;

    fn run(program: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
        if platform::pretend::on() {
            return Ok(pretend(program, args));
        }
        let full = format!("/usr/bin/{program}");
        let p = if std::path::Path::new(&full).exists() { full } else { program.to_string() };
        Command::new(p).args(args).env("LC_ALL", "C").output()
    }
    /// A printer for tests, which must neither use real ones nor depend on them.
    fn pretend(program: &str, args: &[&str]) -> std::process::Output {
        let t = match (program, args) {
            ("lpstat", ["-e"]) => "Office\n",
            ("lpstat", _) => "system default destination: Office\n",
            ("lpoptions", [.., "-l"]) => {
                "PageSize/Media Size: *A4 A3 Letter\nInputSlot/Media Source: *Auto Main\nColorModel/Output Mode: *RGB Gray\n\
                 Duplex/2-Sided Printing: *None DuplexNoTumble DuplexTumble\ncupsPrintQuality/Quality: Draft *Normal High\n"
            }
            ("lpoptions", _) => "printer-info='Office Printer' printer-state=3\n",
            _ => {
                let file = args.last().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
                let a = args.iter().map(|a| a.to_string()).collect();
                platform::pretend::PRINTED.lock().unwrap_or_else(|e| e.into_inner()).push((a, file));
                ""
            }
        };
        std::process::Output { status: Default::default(), stdout: t.into(), stderr: vec![] }
    }
    fn text(program: &str, args: &[&str]) -> String {
        run(program, args).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    }
    /// One value of `a=1 b='two words'`.
    pub fn value(t: &str, key: &str) -> Option<String> {
        let at = t.find(&format!("{key}="))? + key.len() + 1;
        let rest = &t[at..];
        Some(match rest.strip_prefix('\'') {
            Some(r) => r.split('\'').next()?.to_string(),
            None => rest.split_whitespace().next()?.to_string(),
        })
    }

    /// All printers with their names, and the usual one.
    pub fn list() -> Result<(Vec<(String, String)>, Option<String>), String> {
        let o = run("lpstat", &["-e"]).map_err(|_| "The printing system CUPS is not installed on this computer.".to_string())?;
        let v = String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|n| {
                let n = n.trim().to_string();
                let t = value(&text("lpoptions", &["-p", &n]), "printer-info").filter(|t| !t.is_empty()).unwrap_or_else(|| n.replace('_', " "));
                (n, t)
            })
            .collect();
        let d = text("lpstat", &["-d"]).rsplit_once(": ").map(|d| d.1.trim().to_string());
        Ok((v, d))
    }
    pub fn choices(printer: &str) -> Vec<Choice> {
        let mut v = read_choices(&text("lpoptions", &["-p", printer, "-l"]));
        if let Ok(ppd) = std::fs::read(format!("/etc/cups/ppd/{printer}.ppd")) {
            let e = read_edges(&String::from_utf8_lossy(&ppd));
            for p in v.iter_mut().filter(|c| c.key == PAPER).flat_map(|c| &mut c.values) {
                p.edge = e.get(&p.id).copied().or(p.edge);
            }
        }
        v
    }
    pub fn settings(_: &Shared, _: &str, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub const HAS_OWN_WINDOW: bool = false;

    pub fn arguments(o: &Order, file: &str) -> Vec<String> {
        let mut a: Vec<String> = ["-d", &o.printer, "-n", &o.copies.to_string(), "-t", &o.title].map(String::from).to_vec();
        for (k, v) in &o.set {
            a.extend(["-o".into(), format!("{k}={v}")]);
        }
        if o.copies > 1 {
            a.extend(["-o".into(), format!("Collate={}", if o.collate { "True" } else { "False" })]);
        }
        // The sheets are laid out already.
        a.extend(["-o".into(), "print-scaling=none".into(), "--".into(), file.into()]);
        a
    }

    pub fn send(sheets: &Doc, o: &Order, _: &mut Painter, _: &mut dyn FnMut() -> bool) -> Result<(), String> {
        let name = format!("papermoth-print-{}-{:08x}.pdf", std::process::id(), u32::from_le_bytes(papermoth_core::crypt::random::<4>()));
        let p = std::env::temp_dir().join(name);
        let mut f = std::fs::OpenOptions::new();
        f.write(true).create_new(true);
        std::os::unix::fs::OpenOptionsExt::mode(&mut f, 0o600);
        f.open(&p).and_then(|mut f| std::io::Write::write_all(&mut f, &sheets.to_bytes(&SaveOptions::default()))).map_err(|e| plain_error(&e, "The file for the printer"))?;
        let a = arguments(o, &p.to_string_lossy());
        let r = run("lp", &a.iter().map(String::as_str).collect::<Vec<_>>());
        // The printing system has its own copy by now.
        let _ = std::fs::remove_file(&p);
        match r {
            Ok(r) if r.status.success() => Ok(()),
            Ok(r) => Err(String::from_utf8_lossy(&r.stderr).trim().trim_start_matches("lp: ").to_string()),
            Err(_) => Err("The printing system CUPS is not installed on this computer.".into()),
        }
    }
}

/// The order in which sheets go to a printer that makes only one copy of what it gets: `None` is an
/// empty side, so that with both sides printed no copy begins on the back of another.
#[cfg(any(windows, test))]
fn in_turn(sheets: usize, copies: usize, collate: bool, both: bool) -> Vec<Option<usize>> {
    let mut out = vec![];
    if collate {
        for _ in 0..copies {
            out.extend((0..sheets).map(Some));
            if both && sheets % 2 == 1 {
                out.push(None);
            }
        }
    } else {
        let each = if both { 2 } else { 1 };
        for from in (0..sheets).step_by(each) {
            for _ in 0..copies {
                out.extend((from..from + each).map(|i| (i < sheets).then_some(i)));
            }
        }
    }
    // Nothing follows the last one.
    while out.last() == Some(&None) {
        out.pop();
    }
    out
}

// ---- Windows -----------------------------------------------------------------------------

#[cfg(windows)]
mod system {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Graphics::Printing::*;
    use windows_sys::Win32::Storage::Xps::*;

    fn wide(t: &str) -> Vec<u16> {
        t.encode_utf16().chain([0]).collect()
    }
    unsafe fn read(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut n = 0;
        unsafe {
            while *p.add(n) != 0 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        }
    }
    fn cut(v: &[u16]) -> String {
        String::from_utf16_lossy(v.split(|c| *c == 0).next().unwrap_or(&[]))
    }

    pub const HAS_OWN_WINDOW: bool = true;

    pub fn list() -> Result<(Vec<(String, String)>, Option<String>), String> {
        unsafe {
            let (mut need, mut n) = (0, 0);
            let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
            EnumPrintersW(flags, null(), 4, null_mut(), 0, &mut need, &mut n);
            // Kept as large numbers so that the addresses in it lie right.
            let mut b = vec![0u64; (need as usize).div_ceil(8).max(1)];
            if need > 0 && EnumPrintersW(flags, null(), 4, b.as_mut_ptr().cast(), need, &mut need, &mut n) == 0 {
                return Err("Windows does not tell which printers there are.".into());
            }
            let v = std::slice::from_raw_parts(b.as_ptr().cast::<PRINTER_INFO_4W>(), if need > 0 { n as usize } else { 0 });
            let v = v.iter().map(|p| read(p.pPrinterName)).map(|n| (n.clone(), n)).collect();
            let mut d = [0u16; 512];
            let mut l = d.len() as u32;
            let usual = (GetDefaultPrinterW(d.as_mut_ptr(), &mut l) != 0).then(|| cut(&d));
            Ok((v, usual))
        }
    }

    fn numbers(name: &[u16], what: u16, each: usize) -> Vec<u16> {
        unsafe {
            let n = DeviceCapabilitiesW(name.as_ptr(), null(), what, null_mut(), null());
            if n <= 0 {
                return vec![];
            }
            let mut v = vec![0u16; n as usize * each];
            DeviceCapabilitiesW(name.as_ptr(), null(), what, v.as_mut_ptr(), null());
            v
        }
    }

    pub fn choices(printer: &str) -> Vec<Choice> {
        let name = wide(printer);
        let usual = mode(printer, &[]);
        let now = usual.as_ref().map(|m| unsafe { *m.as_ptr().cast::<DEVMODEW>() });
        let mut out = vec![];
        let ids = numbers(&name, DC_PAPERS as u16, 1);
        let names = numbers(&name, DC_PAPERNAMES as u16, 64);
        let sizes = numbers(&name, DC_PAPERSIZE as u16, 4);
        let mut c = Choice { key: PAPER.into(), title: "Paper".into(), ..Default::default() };
        for (i, id) in ids.iter().enumerate() {
            let (Some(n), Some(s)) = (names.get(i * 64..i * 64 + 64), sizes.get(i * 4..i * 4 + 4)) else { break };
            let mm = |k: usize| (s[k] as u32 | (s[k + 1] as u32) << 16) as f64 / 10. * 72. / 25.4;
            if now.is_some_and(|m| unsafe { m.Anonymous1.Anonymous1.dmPaperSize } as u16 == *id) {
                c.usual = c.values.len();
            }
            c.values.push(Value { id: id.to_string(), title: cut(n), size: Some((mm(0), mm(2))), edge: None });
        }
        out.push(c);
        let ids = numbers(&name, DC_BINS as u16, 1);
        let names = numbers(&name, DC_BINNAMES as u16, 24);
        if ids.len() > 1 {
            let mut c = Choice { key: TRAY.into(), title: "Tray".into(), ..Default::default() };
            for (i, id) in ids.iter().enumerate() {
                let Some(n) = names.get(i * 24..i * 24 + 24) else { break };
                if now.is_some_and(|m| unsafe { m.Anonymous1.Anonymous1.dmDefaultSource } as u16 == *id) {
                    c.usual = c.values.len();
                }
                c.values.push(Value { id: id.to_string(), title: cut(n), ..Default::default() });
            }
            out.push(c);
        }
        let v = |id: &str, title: &str| Value { id: id.into(), title: title.into(), ..Default::default() };
        unsafe {
            if DeviceCapabilitiesW(name.as_ptr(), null(), DC_DUPLEX as u16, null_mut(), null()) == 1 {
                out.push(Choice {
                    key: SIDES.into(),
                    title: "Sides".into(),
                    values: ["None", "DuplexNoTumble", "DuplexTumble"].map(|k| v(k, &plain(SIDES, k))).to_vec(),
                    usual: now.map_or(0, |m| (m.dmDuplex as usize).clamp(1, 3) - 1),
                });
            }
            if DeviceCapabilitiesW(name.as_ptr(), null(), DC_COLORDEVICE as u16, null_mut(), null()) == 1 {
                out.push(Choice { key: COLOR.into(), title: "Color".into(), values: vec![v("RGB", "Color"), v("Gray", "Shades of gray")], usual: now.is_some_and(|m| m.dmColor == 1) as usize });
            }
        }
        out
    }

    /// The settings of a printer as Windows keeps them; `from` are settings chosen before.
    fn mode(printer: &str, from: &[u8]) -> Option<Vec<u64>> {
        unsafe {
            let name = wide(printer);
            let mut h: PRINTER_HANDLE = std::mem::zeroed();
            if OpenPrinterW(name.as_ptr(), &mut h, null()) == 0 {
                return None;
            }
            let n = DocumentPropertiesW(null_mut(), h, name.as_ptr(), null_mut(), null(), 0);
            let mut b = vec![0u64; (n.max(0) as usize).div_ceil(8) + 8];
            let mut ok = n > 0 && DocumentPropertiesW(null_mut(), h, name.as_ptr(), b.as_mut_ptr().cast(), null(), DM_OUT_BUFFER as u32) >= 0;
            if ok && from.len() == b.len() * 8 {
                std::ptr::copy_nonoverlapping(from.as_ptr(), b.as_mut_ptr().cast(), from.len());
            }
            ok &= !b.is_empty();
            ClosePrinter(h);
            ok.then_some(b)
        }
    }
    fn bytes(b: &[u64]) -> Vec<u8> {
        b.iter().flat_map(|x| x.to_ne_bytes()).collect()
    }

    /// The printer's own window with all its settings.
    pub fn settings(_: &Shared, printer: &str, from: &[u8]) -> Option<Vec<u8>> {
        unsafe {
            let old = mode(printer, from)?;
            let mut new = old.clone();
            let name = wide(printer);
            let mut h: PRINTER_HANDLE = std::mem::zeroed();
            if OpenPrinterW(name.as_ptr(), &mut h, null()) == 0 {
                return None;
            }
            let wnd = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
            let r = DocumentPropertiesW(wnd, h, name.as_ptr(), new.as_mut_ptr().cast(), old.as_ptr().cast(), (DM_IN_BUFFER | DM_IN_PROMPT | DM_OUT_BUFFER) as u32);
            ClosePrinter(h);
            (r == 1).then(|| bytes(&new))
        }
    }

    /// Let the printer's own part of the settings follow what was changed in the common part.
    unsafe fn settle(printer: &[u16], b: &mut Vec<u64>) {
        unsafe {
            let mut h: PRINTER_HANDLE = std::mem::zeroed();
            if OpenPrinterW(printer.as_ptr(), &mut h, null()) == 0 {
                return;
            }
            let mut new = b.clone();
            if DocumentPropertiesW(null_mut(), h, printer.as_ptr(), new.as_mut_ptr().cast(), b.as_ptr().cast(), (DM_IN_BUFFER | DM_OUT_BUFFER) as u32) == 1 {
                *b = new;
            }
            ClosePrinter(h);
        }
    }

    pub fn send(sheets: &Doc, o: &Order, painter: &mut Painter, step: &mut dyn FnMut() -> bool) -> Result<(), String> {
        let odd = || match std::io::Error::last_os_error().raw_os_error() {
            // The window that asks where to write the file was closed again.
            Some(63 | 1223) => String::new(),
            _ => format!("The printer {} does not answer.", o.printer),
        };
        let mut b = mode(&o.printer, &o.raw).ok_or_else(odd)?;
        let name = wide(&o.printer);
        unsafe {
            let can = |what: u16| DeviceCapabilitiesW(name.as_ptr(), null(), what, null_mut(), null());
            // A printer that cannot make copies gets the sheets several times.
            let itself = o.copies as i64 <= can(DC_COPIES).max(1) as i64 && (o.copies == 1 || !o.collate || sheets.page_count() == 1 || can(DC_COLLATE) == 1);
            let m = &mut *b.as_mut_ptr().cast::<DEVMODEW>();
            for (k, v) in &o.set {
                match k.as_str() {
                    PAPER => {
                        m.Anonymous1.Anonymous1.dmPaperSize = v.parse::<u16>().unwrap_or(9) as i16;
                        m.dmFields |= DM_PAPERSIZE;
                    }
                    TRAY => {
                        m.Anonymous1.Anonymous1.dmDefaultSource = v.parse::<u16>().unwrap_or(0) as i16;
                        m.dmFields |= DM_DEFAULTSOURCE;
                    }
                    SIDES => {
                        m.dmDuplex = match v.as_str() {
                            "DuplexNoTumble" => 2,
                            "DuplexTumble" => 3,
                            _ => 1,
                        };
                        m.dmFields |= DM_DUPLEX;
                    }
                    COLOR => {
                        m.dmColor = if v == "Gray" { 1 } else { 2 };
                        m.dmFields |= DM_COLOR;
                    }
                    _ => {}
                }
            }
            m.Anonymous1.Anonymous1.dmOrientation = 1;
            m.Anonymous1.Anonymous1.dmCopies = if itself { o.copies as i16 } else { 1 };
            m.dmCollate = (itself && o.collate) as i16;
            m.dmFields |= DM_ORIENTATION | DM_COPIES | DM_COLLATE;
            let gray = m.dmColor == 1 && m.dmFields & DM_COLOR != 0;
            let both = m.dmDuplex > 1 && m.dmFields & DM_DUPLEX != 0;
            settle(&name, &mut b);
            let dc = CreateDCW(wide("WINSPOOL").as_ptr(), name.as_ptr(), null(), b.as_ptr().cast());
            if dc.is_null() {
                return Err(odd());
            }
            let title = wide(&o.title);
            let info = DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: title.as_ptr(), lpszOutput: null(), lpszDatatype: null(), fwType: 0 };
            let r = (|| {
                if StartDocW(dc, &info) <= 0 {
                    return Err(odd());
                }
                let cap = |i: u32| GetDeviceCaps(dc, i as i32);
                let (dx, dy) = (cap(LOGPIXELSX) as f64, cap(LOGPIXELSY) as f64);
                // Finer than this nobody sees, and it only takes longer.
                let k = (600. / dx.max(dy)).min(1.);
                let (ox, oy) = (cap(PHYSICALOFFSETX) as f64, cap(PHYSICALOFFSETY) as f64);
                let (w, h) = (cap(HORZRES), cap(VERTRES));
                let pages = sheets.page_ids();
                let own = if itself { 1 } else { o.copies as usize };
                for (nr, page) in in_turn(pages.len(), own, o.collate, both).into_iter().enumerate() {
                    if StartPage(dc) <= 0 {
                        return Err(odd());
                    }
                    let Some(page) = page.map(|i| &pages[i]) else {
                        EndPage(dc);
                        continue;
                    };
                    let pw = (w as f64 * k) as usize;
                    let full = (h as f64 * k) as usize;
                    let rows = 480usize;
                    let to = kurbo::Affine::new([dx / 72. * k, 0., 0., dy / 72. * k, -ox * k, -oy * k]);
                    let mut y = 0;
                    while y < full {
                        let n = rows.min(full - y);
                        let m = kurbo::Affine::translate((0., -(y as f64))) * to * sheets.page_matrix(*page);
                        let t = painter.draw(sheets, *page, m, pw as u16, n as u16, &Paint::default());
                        let line = (pw * 3).div_ceil(4) * 4;
                        let mut px = vec![255u8; line * n];
                        for (i, row) in t.rgba.chunks_exact(t.w * 4).enumerate() {
                            // Such pictures start with the lowest row.
                            let out = &mut px[(n - 1 - i) * line..];
                            for (q, c) in out.chunks_exact_mut(3).zip(row.chunks_exact(4)) {
                                let c = if gray { [(c[0] as u32 * 30 / 100 + c[1] as u32 * 59 / 100 + c[2] as u32 * 11 / 100) as u8; 3] } else { [c[0], c[1], c[2]] };
                                q.copy_from_slice(&[c[2], c[1], c[0]]);
                            }
                        }
                        let mut i: BITMAPINFO = std::mem::zeroed();
                        i.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                        i.bmiHeader.biWidth = pw as i32;
                        i.bmiHeader.biHeight = n as i32;
                        i.bmiHeader.biPlanes = 1;
                        i.bmiHeader.biBitCount = 24;
                        i.bmiHeader.biCompression = BI_RGB;
                        let (y0, y1) = ((y as f64 / k).round() as i32, ((y + n) as f64 / k).round() as i32);
                        StretchDIBits(dc, 0, y0, w, y1 - y0, 0, 0, pw as i32, n as i32, px.as_ptr().cast(), &i, DIB_RGB_COLORS, SRCCOPY);
                        y += n;
                    }
                    if EndPage(dc) <= 0 {
                        return Err(odd());
                    }
                    if nr % own == 0 && !step() {
                        AbortDoc(dc);
                        return Err(String::new());
                    }
                }
                EndDoc(dc);
                Ok(())
            })();
            DeleteDC(dc);
            r
        }
    }
}

// ---- In the browser ----------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
mod system {
    use super::*;
    use wasm_bindgen::JsCast;

    pub const HAS_OWN_WINDOW: bool = false;
    pub fn list() -> Result<(Vec<(String, String)>, Option<String>), String> {
        Ok((vec![("browser".into(), "The browser’s own print window".into())], None))
    }
    pub fn choices(_: &str) -> Vec<Choice> {
        let v = |id: &str| Value { id: id.into(), title: plain(PAPER, id), size: paper_size(id), edge: None };
        vec![Choice { key: PAPER.into(), title: "Paper".into(), values: ["A4", "Letter", "A3", "A5", "Legal"].map(v).to_vec(), usual: platform::uses_inches() as usize }]
    }
    pub fn settings(_: &Shared, _: &str, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    /// Show the sheets in a hidden frame and let the browser print that.
    pub fn send(sheets: &Doc, _: &Order, _: &mut Painter, _: &mut dyn FnMut() -> bool) -> Result<(), String> {
        let go = || -> Option<()> {
            let a = js_sys::Array::new();
            a.push(&js_sys::Uint8Array::from(&sheets.to_bytes(&SaveOptions::default())[..]));
            let kind = web_sys::BlobPropertyBag::new();
            kind.set_type("application/pdf");
            let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&a, &kind).ok()?;
            let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
            let doc = web_sys::window()?.document()?;
            if let Some(old) = doc.get_element_by_id("papermoth-print") {
                old.remove();
            }
            let f: web_sys::HtmlIFrameElement = doc.create_element("iframe").ok()?.dyn_into().ok()?;
            f.set_id("papermoth-print");
            f.set_attribute("style", "position:fixed;width:1px;height:1px;right:0;bottom:0;border:0;opacity:0").ok()?;
            f.set_src(&url);
            let g = f.clone();
            let ready = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
                if let Some(w) = g.content_window() {
                    let _ = w.focus();
                    let _ = w.print();
                }
            });
            f.set_onload(Some(ready.as_ref().unchecked_ref()));
            ready.forget();
            doc.body()?.append_child(&f).ok()?;
            Some(())
        };
        go().ok_or_else(|| "The browser does not allow printing from here. Save the document and print that.".into())
    }
}

// ---- What is remembered ------------------------------------------------------------------

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Last {
    printer: String,
    /// Printers and their settings as they were found the last time, so that nobody has to wait for them.
    printers: Vec<(String, String)>,
    choices: BTreeMap<String, Vec<Choice>>,
    set: BTreeMap<String, BTreeMap<String, String>>,
    fit: u8,
    by: f64,
    turn: bool,
    center: bool,
    extras: u8,
    collate: bool,
    lines: bool,
}
impl Default for Last {
    fn default() -> Self {
        Self {
            printer: String::new(),
            printers: vec![],
            choices: BTreeMap::new(),
            set: BTreeMap::new(),
            fit: 0,
            by: 100.,
            turn: true,
            center: true,
            extras: 0,
            collate: true,
            lines: false,
        }
    }
}

/// What the threads bring in while the window is open.
#[derive(Default)]
struct Found {
    printers: Option<Result<(Vec<(String, String)>, Option<String>), String>>,
    choices: Vec<(String, Vec<Choice>)>,
    asked: Vec<String>,
    shot: Option<(u64, Tile)>,
}

const FILE: &str = "\u{1}file";

struct PrintBox {
    doc: Doc,
    name: String,
    off: Arc<FxHashSet<Id>>,
    last: Last,
    pages: Pages,
    reverse: bool,
    copies: u32,
    plan: usize,
    many: usize,
    down: bool,
    booklet_side: usize,
    right: bool,
    poster: f64,
    overlap: f64,
    marks: bool,
    image: bool,
    more: bool,
    raw: Vec<u8>,
    at: usize,
    found: Arc<Mutex<Found>>,
    /// The sheets for the settings with this number.
    sheets: (u64, Arc<Vec<Sheet>>),
    asked: u64,
    tex: Option<(u64, egui::TextureHandle)>,
    why: String,
}

const MANY: [(usize, usize, &str); 6] = [(2, 1, "2"), (2, 2, "4"), (3, 2, "6"), (3, 3, "9"), (4, 4, "16"), (1, 2, "2, one above the other")];

pub fn ask(app: &mut App) {
    app.finish_work();
    let page = Pages::new(app.tabs.get(app.now), Which::All);
    let Some(t) = app.tab() else { return };
    if !crate::state::allowed(t).print {
        return app.show_dialog(Say::new("Print", "The author of this file does not allow printing it."));
    }
    let last: Last = platform::read_setting("print.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let found = Arc::new(Mutex::new(Found::default()));
    let (f, ctx) = (found.clone(), app.s.ctx.clone());
    platform::spawn(move || {
        let r = system::list();
        f.lock().unwrap_or_else(|e| e.into_inner()).printers = Some(r);
        ctx.request_repaint();
    });
    let Some(t) = app.tab() else { return };
    let d = PrintBox {
        doc: t.doc.clone(),
        name: t.name.clone(),
        off: t.off.clone(),
        last,
        pages: page,
        reverse: false,
        copies: 1,
        plan: 0,
        many: 0,
        down: false,
        booklet_side: 0,
        right: false,
        poster: 200.,
        overlap: 5.,
        marks: true,
        image: false,
        more: false,
        raw: vec![],
        at: 0,
        found,
        sheets: (0, Default::default()),
        asked: 0,
        tex: None,
        why: String::new(),
    };
    app.show_dialog(d);
}

impl PrintBox {
    /// Take in what the threads found, and ask for more.
    fn look(&mut self, app: &App) {
        let mut f = self.found.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = f.printers.take() {
            match r {
                Ok((v, usual)) => {
                    if !v.iter().any(|p| p.0 == self.last.printer) && self.last.printer != FILE {
                        self.last.printer = usual.or_else(|| v.first().map(|p| p.0.clone())).unwrap_or_else(|| FILE.into());
                    }
                    self.last.printers = v;
                }
                Err(e) => self.why = e,
            }
        }
        for (p, c) in f.choices.drain(..) {
            // A printer that is switched off says nothing; keep what it said before.
            if !c.is_empty() {
                self.last.choices.insert(p, c);
            }
        }
        let p = self.last.printer.clone();
        if p != FILE && !p.is_empty() && !f.asked.contains(&p) {
            f.asked.push(p.clone());
            let (f, ctx) = (self.found.clone(), app.s.ctx.clone());
            platform::spawn(move || {
                let c = system::choices(&p);
                f.lock().unwrap_or_else(|e| e.into_inner()).choices.push((p, c));
                ctx.request_repaint();
            });
        }
    }
    fn choices(&self) -> Vec<Choice> {
        match self.last.choices.get(&self.last.printer) {
            Some(c) if self.last.printer != FILE => c.clone(),
            _ => {
                let v = |id: &str| Value { id: id.into(), title: plain(PAPER, id), size: paper_size(id), edge: (self.last.printer == FILE).then_some([18.; 4]) };
                vec![Choice { key: PAPER.into(), title: "Paper".into(), values: ["A4", "Letter", "A3", "A5", "Legal", "A2"].map(v).to_vec(), usual: platform::uses_inches() as usize }]
            }
        }
    }
    fn chosen(&self, c: &Choice) -> usize {
        self.last.set.get(&self.last.printer).and_then(|s| s.get(&c.key)).and_then(|v| c.values.iter().position(|x| x.id == *v)).unwrap_or(c.usual)
    }
    fn paper(&self, all: &[Choice]) -> Paper {
        let v = all.iter().find(|c| c.key == PAPER).and_then(|c| c.values.get(self.chosen(c)));
        let (w, h) = v.and_then(|v| v.size).unwrap_or((595.28, 841.89));
        Paper { w, h, edge: v.and_then(|v| v.edge).unwrap_or([EDGE; 4]) }
    }
    fn options(&self, all: &[Choice]) -> Options {
        Options {
            paper: self.paper(all),
            fit: match self.last.fit {
                0 => Fit::Shrink,
                1 => Fit::Fit,
                2 => Fit::Actual,
                _ => Fit::By(self.last.by / 100.),
            },
            turn: self.last.turn,
            center: self.last.center,
            plan: match self.plan {
                1 => {
                    let (cols, rows, _) = MANY[self.many.min(MANY.len() - 1)];
                    Plan::Many { cols, rows, down: self.down, rtl: self.right, lines: self.last.lines }
                }
                2 => Plan::Booklet { right: self.right, side: [Side::Both, Side::Front, Side::Back][self.booklet_side.min(2)] },
                3 => Plan::Poster { scale: self.poster / 100., overlap: self.overlap * 72. / 25.4, marks: self.marks },
                _ => Plan::One,
            },
            extras: [Extras::All, Extras::Stamps, Extras::Fields, Extras::FieldsOnly][self.last.extras.min(3) as usize],
        }
    }
    fn pick(&mut self, key: &str, value: &str) {
        self.last.set.entry(self.last.printer.clone()).or_default().insert(key.into(), value.into());
    }
    fn combo(&mut self, ui: &mut Ui, c: &Choice, w: f32) {
        let now = self.chosen(c);
        let title = c.values.get(now).map_or("", |v| v.title.as_str());
        kit::combo(("printer", &c.key)).width(w).selected_text(title).truncate().show_ui(ui, |ui| {
            for (i, v) in c.values.iter().enumerate() {
                if ui.selectable_label(i == now, &v.title).clicked() {
                    self.pick(&c.key, &v.id);
                }
            }
        }).response.accessible_name(c.title.as_str());
    }
    fn is_gray(&self, all: &[Choice]) -> bool {
        all.iter().find(|c| c.key == COLOR || c.key == "ColorMode").and_then(|c| c.values.get(self.chosen(c))).is_some_and(|v| v.id.contains("Gray") || v.id.contains("Black") || v.id.contains("Mono"))
    }

    /// The sheets as they are now, and a picture of the one in front.
    fn picture(&mut self, app: &mut App, all: &[Choice]) -> Options {
        let o = self.options(all);
        let pages = app.tabs.get(app.now).map(|t| self.pages.get(t));
        let mut h = rustc_hash::FxHasher::default();
        format!("{o:?}").hash(&mut h);
        self.reverse.hash(&mut h);
        match &pages {
            Some(Ok(v)) => v.hash(&mut h),
            _ => 0.hash(&mut h),
        }
        let key = h.finish();
        if self.sheets.0 != key {
            let v = match pages {
                Some(Ok(mut v)) => {
                    if self.reverse {
                        v.reverse();
                    }
                    let ids = self.doc.page_ids();
                    v.retain(|i| *i < ids.len());
                    let v = impose::plan(&v, &|i| self.doc.page_size(ids[i]), &o);
                    self.why.clear();
                    v
                }
                Some(Err(e)) => {
                    self.why = e;
                    vec![]
                }
                None => vec![],
            };
            self.sheets = (key, Arc::new(v));
        }
        let n = self.sheets.1.len();
        self.at = self.at.min(n.saturating_sub(1));
        let gray = self.is_gray(all);
        (key, self.at, gray).hash(&mut h);
        let key = h.finish();
        if self.asked != key && n > 0 {
            self.asked = key;
            let (doc, s, o, off) = (self.doc.clone(), self.sheets.1[self.at].clone(), o.clone(), self.off.clone());
            let (f, ctx) = (self.found.clone(), app.s.ctx.clone());
            let ppp = ctx.pixels_per_point() as f64;
            platform::spawn(move || {
                let Some(d) = impose::make(&doc, &[s], &o, &off, true, &mut || true) else { return };
                let id = d.page_ids()[0];
                let (w, h) = d.page_size(id);
                let k = (VIEW.x as f64 / w).min(VIEW.y as f64 / h) * ppp;
                let mut t = Painter::new().whole(&d, id, k, &Paint::default());
                if gray {
                    for c in t.rgba.chunks_exact_mut(4) {
                        let g = (c[0] as u32 * 30 + c[1] as u32 * 59 + c[2] as u32 * 11) / 100;
                        c[..3].fill(g as u8);
                    }
                }
                f.lock().unwrap_or_else(|e| e.into_inner()).shot = Some((key, t));
                ctx.request_repaint();
            });
        }
        let shot = self.found.lock().unwrap_or_else(|e| e.into_inner()).shot.take();
        if let Some((k, t)) = shot
            && k == self.asked
        {
            self.tex = Some((k, app.s.ctx.load_texture("sheet", crate::service::image(t, false), egui::TextureOptions::LINEAR)));
        }
        o
    }

    fn preview(&mut self, ui: &mut Ui, app: &App, o: &Options) {
        let (area, _) = ui.allocate_exact_size(VIEW + vec2(20., 20.), Sense::hover());
        let look = &app.s.look;
        ui.painter().rect(area, 0., look.desk, Stroke::new(1., look.edge), StrokeKind::Inside);
        let v = self.sheets.1.clone();
        if let Some(s) = v.get(self.at) {
            let (w, h) = if s.turned { (o.paper.h, o.paper.w) } else { (o.paper.w, o.paper.h) };
            let k = (VIEW.x as f64 / w).min(VIEW.y as f64 / h);
            let r = Rect::from_center_size(area.center(), vec2((w * k) as f32, (h * k) as f32));
            ui.painter().rect_filled(r.translate(vec2(2., 3.)), 0., Color32::from_black_alpha(60));
            ui.painter().rect_filled(r, 0., Color32::WHITE);
            if let Some((_, t)) = &self.tex {
                ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
            }
        }
        ui.horizontal(|ui| {
            let n = v.len();
            if kit::icon_button(ui, &app.s, "prev", vec2(24., 22.), false, self.at > 0).on_hover_text("Previous side").clicked() {
                self.at -= 1;
            }
            let t = if n == 0 { "Nothing to print".to_string() } else { format!("Side {} of {n}", self.at + 1) };
            let (r, _) = ui.allocate_exact_size(vec2(110., 22.), Sense::hover());
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, t, kit::font(12.5), look.text);
            if kit::icon_button(ui, &app.s, "next", vec2(24., 22.), false, self.at + 1 < n).on_hover_text("Next side").clicked() {
                self.at += 1;
            }
            if let Some(p) = v.get(self.at).and_then(|s| s.spots.first()) {
                let c = p.m.as_coeffs();
                ui.weak(format!("Size {:.0}%", (c[0] * c[3] - c[1] * c[2]).abs().sqrt() * 100.));
            }
        });
        let wheel = ui.input(|i| i.smooth_scroll_delta().y);
        if ui.rect_contains_pointer(area) && wheel.abs() > 6. {
            self.at = if wheel < 0. { (self.at + 1).min(v.len().saturating_sub(1)) } else { self.at.saturating_sub(1) };
        }
    }

    fn keep(&self) {
        platform::write_setting("print.json", &serde_json::to_vec(&self.last).unwrap_or_default());
    }

    fn go(&mut self, app: &mut App, all: &[Choice], o: Options) -> bool {
        self.keep();
        let mut set = vec![];
        for c in all {
            let i = self.chosen(c);
            // The paper is always named, since everything depends on it.
            if (i != c.usual || c.key == PAPER)
                && let Some(v) = c.values.get(i)
            {
                set.push((c.key.clone(), v.id.clone()));
            }
        }
        if self.plan == 2
            && self.booklet_side == 0
            && let Some(c) = all.iter().find(|c| c.key == SIDES)
        {
            // A booklet is folded along the short edge.
            set.retain(|s| s.0 != c.key);
            set.push((SIDES.into(), "DuplexTumble".into()));
        }
        let title = self.last.printers.iter().find(|p| p.0 == self.last.printer).map_or(String::new(), |p| p.1.clone());
        let order = Order { printer: self.last.printer.clone(), title: self.name.clone(), copies: self.copies, collate: self.last.collate, set, raw: self.raw.clone() };
        let job = Job { doc: self.doc.clone(), off: self.off.clone(), sheets: self.sheets.1.clone(), o, image: self.image, gray: self.is_gray(all) };
        if self.last.printer == FILE {
            let ask = Ask::new("Save the Sheets", &[platform::PDF]).named(&(stem(&self.name) + " sheets.pdf")).within(&app.s.prefs.last_folder.clone());
            let sure = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let yes = sure.clone();
            platform::ask_save(app, ask, move |app, p| {
                yes.store(true, std::sync::atomic::Ordering::Relaxed);
                let n = job.sheets.len();
                app.s.service.task("Laying out the sheets", n, move |painter, pr| {
                    let r = job.make(painter, true, &mut || {
                        pr.step();
                        !pr.stopped()
                    });
                    let Some(d) = r else { return crate::service::nothing() };
                    let r = crate::files::write_doc(&d, &p, &SaveOptions::default()).map_err(|e| plain_error(&e, &platform::file_name(&p)));
                    let p = p.clone();
                    Some(Box::new(move |app: &mut App| match r {
                        Ok(_) => app.open_path(&p),
                        Err(e) => app.say(&e, true),
                    }))
                });
            });
            return sure.load(std::sync::atomic::Ordering::Relaxed);
        }
        let n = self.sheets.1.len();
        app.s.service.task(&format!("Printing {}", self.name), n * 2, move |painter, pr| {
            let mut step = || {
                pr.step();
                !pr.stopped()
            };
            let Some(d) = job.make(painter, false, &mut step) else { return crate::service::nothing() };
            if pr.stopped() {
                return crate::service::nothing();
            }
            let r = system::send(&d, &order, painter, &mut step);
            let title = title.clone();
            Some(Box::new(move |app: &mut App| match r {
                Ok(()) if title.is_empty() || cfg!(target_arch = "wasm32") => {}
                Ok(()) => app.say(&format!("Sent to {title}."), false),
                // Stopped by hand.
                Err(e) if e.is_empty() => {}
                Err(e) => app.show_dialog(Say::new("Not Printed", &format!("{e}\n\nIs the printer on and connected?"))),
            }))
        });
        true
    }
}

const VIEW: egui::Vec2 = vec2(250., 330.);

struct Job {
    doc: Doc,
    off: Arc<FxHashSet<Id>>,
    sheets: Arc<Vec<Sheet>>,
    o: Options,
    image: bool,
    gray: bool,
}
impl Job {
    fn make(&self, painter: &mut Painter, upright: bool, step: &mut dyn FnMut() -> bool) -> Option<Doc> {
        let mut n = 0;
        let count = self.sheets.len();
        // Two rounds are counted inside: the pages, then the sheets.
        let d = impose::make(&self.doc, &self.sheets, &self.o, &self.off, upright, &mut || {
            n += 1;
            n <= count || step()
        })?;
        if !self.image {
            return Some(d);
        }
        let mut out = Doc::blank();
        for (i, id) in d.page_ids().iter().enumerate() {
            let (w, h) = d.page_size(*id);
            let t = painter.whole(&d, *id, 300. / 72., &Paint::default());
            let data: Vec<u8> = if self.gray {
                t.rgba.chunks_exact(4).map(|c| ((c[0] as u32 * 30 + c[1] as u32 * 59 + c[2] as u32 * 11) / 100) as u8).collect()
            } else {
                t.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect()
            };
            let p = out.insert_blank(i, w, h);
            let pic = out.add_pixels(&Pixels { w: t.w as u32, h: t.h as u32, n: if self.gray { 1 } else { 3 }, data });
            out.stamp_page(p, pic, kurbo::Affine::new([w, 0., 0., h, 0., 0.]), false, None);
            if !step() {
                return None;
            }
        }
        Some(out)
    }
}

impl Dialog for PrintBox {
    fn title(&self) -> String {
        "Print".into()
    }
    fn width(&self) -> f32 {
        760.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        self.look(app);
        let all = self.choices();
        let o = self.picture(app, &all);
        const W: f32 = 62.;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(442.);
                // ---- The printer
                let title = |id: &str| match self.last.printers.iter().find(|p| p.0 == id) {
                    _ if id == FILE => "Save the sheets as a PDF".to_string(),
                    Some(p) => p.1.clone(),
                    None => "Looking for printers…".into(),
                };
                let now = title(&self.last.printer);
                let mut next = None;
                let mut names: Vec<String> = self.last.printers.iter().map(|p| p.1.clone()).collect();
                names.push(title(FILE));
                let at = if self.last.printer == FILE { Some(names.len() - 1) } else { self.last.printers.iter().position(|p| p.0 == self.last.printer) };
                let own = system::HAS_OWN_WINDOW && self.last.printer != FILE;
                kit::row(ui, W, "Printer", |ui| {
                    let w = ui.available_width() - if own { 92. } else { 8. };
                    if let Some(i) = kit::choose(ui, &app.s, "Printer", w, &now, &names, at) {
                        next = Some(self.last.printers.get(i).map_or(FILE.to_string(), |p| p.0.clone()));
                    }
                    if own && ui.button("Settings…").clicked() {
                        if let Some(r) = system::settings(&app.s, &self.last.printer, &self.raw) {
                            self.raw = r;
                        }
                    }
                });
                if let Some(n) = next {
                    self.last.printer = n;
                    self.raw.clear();
                    self.why.clear();
                }
                let get = |k: &str| all.iter().find(|c| c.key == k);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    if self.last.printer != FILE && !cfg!(target_arch = "wasm32") {
                        kit::row(ui, W, "Copies", |ui| ui.add(egui::DragValue::new(&mut self.copies).range(1..=999).speed(0.1)));
                        ui.add_enabled(self.copies > 1, egui::Checkbox::new(&mut self.last.collate, "Collate")).on_hover_text("Page after page for each copy, instead of all copies of page 1 first");
                    }
                    if let Some(c) = get(COLOR).or(get("ColorMode")) {
                        self.combo(ui, c, 120.);
                    }
                });
                ui.horizontal(|ui| {
                    if let Some(c) = get(PAPER) {
                        kit::row(ui, W, "Paper", |ui| self.combo(ui, c, 150.));
                    }
                    if let Some(c) = get(TRAY) {
                        ui.add_space(4.);
                        ui.label("Tray");
                        self.combo(ui, c, 110.);
                    }
                });
                if let Some(c) = get(SIDES) {
                    kit::row(ui, W, "Sides", |ui| {
                        if self.plan == 2 && self.booklet_side == 0 {
                            ui.weak("Both sides, as a booklet needs");
                        } else {
                            self.combo(ui, c, 250.);
                        }
                    });
                }
                let rest: Vec<&Choice> = all.iter().filter(|c| ![PAPER, TRAY, SIDES, COLOR, "ColorMode"].contains(&c.key.as_str())).collect();
                if !rest.is_empty() {
                    ui.checkbox(&mut self.more, "More settings of this printer");
                    if self.more {
                        egui::ScrollArea::vertical().max_height(92.).auto_shrink([false, true]).show(ui, |ui| {
                            for c in rest {
                                kit::row(ui, 130., &c.title, |ui| self.combo(ui, c, 200.));
                            }
                        });
                    }
                }
                // ---- Which pages
                self.pages.show(ui, &app.s, app.tabs.get(app.now), true);
                ui.checkbox(&mut self.reverse, "Last page first");
                // ---- How they lie on the paper
                kit::heading(ui, &app.s, "On the paper");
                ui.horizontal(|ui| {
                    for (i, n) in ["One page", "Several pages", "Booklet", "Poster"].iter().enumerate() {
                        ui.radio_value(&mut self.plan, i, *n);
                    }
                });
                match self.plan {
                    0 => {
                        ui.horizontal(|ui| {
                            let n = ["Make large pages smaller", "Fit to the paper", "Actual size", "Own size"];
                            kit::combo("fit").width(180.).selected_text(n[self.last.fit.min(3) as usize]).show_ui(ui, |ui| {
                                for (i, n) in n.iter().enumerate() {
                                    ui.selectable_value(&mut self.last.fit, i as u8, *n);
                                }
                            }).response.accessible_name("Size");
                            if self.last.fit > 2 {
                                ui.add(egui::DragValue::new(&mut self.last.by).range(1. ..=1000.).suffix("%"));
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.last.turn, "Turn pages to match the paper");
                            ui.checkbox(&mut self.last.center, "In the middle");
                        });
                    }
                    1 => {
                        ui.horizontal(|ui| {
                            kit::combo("many").width(150.).selected_text(MANY[self.many].2).show_ui(ui, |ui| {
                                for (i, m) in MANY.iter().enumerate() {
                                    ui.selectable_value(&mut self.many, i, m.2);
                                }
                            }).response.accessible_name("Pages on a sheet");
                            ui.label("to a side");
                            ui.checkbox(&mut self.last.lines, "Lines around them");
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.down, "Down first");
                            ui.checkbox(&mut self.right, "From the right");
                            ui.checkbox(&mut self.last.turn, "Turn the paper if better");
                        });
                    }
                    2 => {
                        ui.horizontal(|ui| {
                            for (i, n) in ["Both sides", "Front sides only", "Back sides only"].iter().enumerate() {
                                ui.radio_value(&mut self.booklet_side, i, *n);
                            }
                        });
                        ui.checkbox(&mut self.right, "Bound on the right, as for Arabic");
                    }
                    _ => {
                        ui.horizontal(|ui| {
                            ui.label("Size");
                            ui.add(egui::DragValue::new(&mut self.poster).range(20. ..=2000.).suffix(" %"));
                            ui.label("Overlap");
                            ui.add(egui::DragValue::new(&mut self.overlap).range(0. ..=60.).suffix(" mm").speed(0.2));
                            ui.checkbox(&mut self.marks, "Marks for cutting");
                        });
                        ui.checkbox(&mut self.last.turn, "Turn the paper if that saves sheets");
                    }
                }
                ui.add_space(2.);
                kit::row(ui, W, "Print", |ui| {
                    let n = ["Pages with comments", "Pages with stamps, no comments", "Pages without any markings", "Only what is filled into the form"];
                    kit::combo("extras").width(220.).selected_text(n[self.last.extras.min(3) as usize]).show_ui(ui, |ui| {
                        for (i, n) in n.iter().enumerate() {
                            ui.selectable_value(&mut self.last.extras, i as u8, *n);
                        }
                    });
                    ui.checkbox(&mut self.image, "As pictures").on_hover_text("For printers that get letters wrong: every sheet is sent as one large picture");
                });
            });
            ui.add_space(8.);
            ui.vertical(|ui| self.preview(ui, app, &o));
        });
        problem(ui, &self.why);
        let file = self.last.printer == FILE;
        let ready = !self.sheets.1.is_empty() && !self.last.printer.is_empty();
        match buttons(ui, &[if file { "Save…" } else { "Print" }, "Cancel"], ready) {
            Some(0) => self.go(app, &all, o),
            Some(_) => {
                self.keep();
                true
            }
            None => false,
        }
    }
}

/// For the list of commands: printing needs a document.

#[cfg(test)]
mod tests {
    use super::*;

    const CANON: &str = "PageSize/Media Size: 215x345mm 4x6 4x6.Borderless *A4 A4.Borderless A5 Env10 Letter Custom.\nInputSlot/Media Source: Auto *Main\nMediaType/Media Type: Com.canon.mtluster Envelope *Stationery Photographic\nColorModel/Output Mode: *RGB Gray\ncupsPrintQuality/cupsPrintQuality: Draft *Normal High\nDuplex/2-Sided Printing: *None DuplexNoTumble DuplexTumble\n";

    #[test]
    fn copies_by_hand() {
        let show = |s, c, collate, both| in_turn(s, c, collate, both).iter().map(|i| i.map_or("-".into(), |i| (i + 1).to_string())).collect::<Vec<String>>().join(" ");
        assert_eq!(show(3, 1, true, true), "1 2 3");
        assert_eq!(show(3, 2, true, false), "1 2 3 1 2 3");
        assert_eq!(show(3, 2, true, true), "1 2 3 - 1 2 3");
        assert_eq!(show(4, 2, true, true), "1 2 3 4 1 2 3 4");
        assert_eq!(show(3, 2, false, false), "1 1 2 2 3 3");
        assert_eq!(show(3, 2, false, true), "1 2 1 2 3 - 3");
    }
    #[test]
    fn settings_of_a_printer() {
        let v = read_choices(CANON);
        let get = |k: &str| v.iter().find(|c| c.key == k).unwrap();
        let p = get(PAPER);
        assert_eq!(p.values[p.usual].id, "A4");
        assert!(p.values.iter().all(|v| v.size.is_some()) && !p.values.iter().any(|v| v.id.starts_with("Custom")));
        assert_eq!(p.values.iter().find(|v| v.id == "A4.Borderless").unwrap().edge, Some([0.; 4]));
        assert_eq!(p.values.iter().find(|v| v.id == "4x6").unwrap().title, "4 × 6 in");
        assert_eq!(get(KIND).values.iter().map(|v| v.title.as_str()).collect::<Vec<_>>(), ["Envelope", "Plain paper", "Photo paper"]);
        assert_eq!(get(COLOR).values[1].title, "Shades of gray");
        assert_eq!(get(SIDES).values.len(), 3);
        assert_eq!(paper_size("iso_a4_210x297mm").map(|p| p.0.round()), Some(595.));
        assert_eq!(paper_size("na_letter_8.5x11in"), Some((612., 792.)));
        assert_eq!(paper_size("Unknown"), None);
    }

    #[test]
    fn edges_from_a_description() {
        let e = read_edges("*PaperDimension A4/A4: \"595 842\"\n*ImageableArea A4/A4: \"10 14 585 830\"\n");
        assert_eq!(e["A4"], [10., 12., 10., 14.]);
    }

    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn what_the_system_is_told() {
        let o = Order { printer: "Office".into(), title: "A \"plan\"; x".into(), copies: 2, collate: true, set: vec![("PageSize".into(), "A4".into())], raw: vec![] };
        let a = system::arguments(&o, "/tmp/x.pdf");
        assert_eq!(a, ["-d", "Office", "-n", "2", "-t", "A \"plan\"; x", "-o", "PageSize=A4", "-o", "Collate=True", "-o", "print-scaling=none", "--", "/tmp/x.pdf"]);
        assert_eq!(system::value("copies=1 printer-info='Canon G3010 series' printer-state=3", "printer-info").as_deref(), Some("Canon G3010 series"));
        assert_eq!(system::value("a=b printer-state=3", "printer-state").as_deref(), Some("3"));
    }
}
