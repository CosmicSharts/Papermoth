//! Scanners on a cable on Linux, through `scanimage`, the program that comes with SANE. It is on most
//! Linux computers already; without it, only scanners on the network are found.

use super::{by_words, folder, scanner};
use crate::picture::Picture;
use crate::scan::{Abilities, Colour, Event, Limits, Page, Paper, Settings, Source, Stage, State};
use crate::{Cancel, Found, Scanner, Trouble};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

fn program() -> OsString {
    std::env::var_os("PLATEN_SCANIMAGE").unwrap_or_else(|| "scanimage".into())
}

/// The program at work. It is stopped in the friendly way, so that the scanner's lamp goes home.
struct Run {
    child: Child,
    said: Receiver<String>,
    words: Vec<String>,
}
impl Run {
    fn new(args: &[String], out: Stdio) -> Result<Run, Trouble> {
        let mut child = Command::new(program())
            .args(args)
            // Its words have to be in English to be understood here.
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Trouble::Cable(if e.kind() == std::io::ErrorKind::NotFound { "the program scanimage is not installed".into() } else { e.to_string() }))?;
        let (tx, said) = channel();
        if let Some(e) = child.stderr.take() {
            std::thread::spawn(move || {
                for l in BufReader::new(e).lines().map_while(Result::ok) {
                    if tx.send(l).is_err() {
                        // Keep reading, or it would get stuck.
                    }
                }
            });
        }
        Ok(Run { child, said, words: vec![] })
    }
    fn hear(&mut self) {
        while let Ok(l) = self.said.try_recv() {
            self.words.push(l);
        }
    }
    /// Wait until it is over. What went wrong, if anything did.
    fn end(mut self, cancel: &Cancel, patience: Duration) -> Result<(), Trouble> {
        let until = Instant::now() + patience;
        let status = loop {
            if let Ok(Some(s)) = self.child.try_wait() {
                break s;
            }
            cancel.check()?;
            if Instant::now() > until {
                return Err(Trouble::Asleep);
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        // The last words may still be on their way.
        while let Ok(l) = self.said.recv_timeout(Duration::from_millis(200)) {
            self.words.push(l);
        }
        if status.success() { Ok(()) } else { Err(trouble(&self.words, status.code())) }
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        if let Ok(Some(_)) = self.child.try_wait() {
            return;
        }
        // SAFETY: our own child, which has not been collected yet.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGINT) };
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Its exit number is SANE's own number for what happened.
fn trouble(words: &[String], code: Option<i32>) -> Trouble {
    match code {
        Some(2) => return Trouble::Cancelled,
        Some(3) => return Trouble::Busy,
        Some(6) => return Trouble::PaperJam,
        Some(7) => return Trouble::FeederEmpty,
        Some(8) => return Trouble::LidOpen,
        Some(11) => return Trouble::NotAllowed,
        _ => {}
    }
    let all = words.join("\n");
    if let Some(t) = by_words(&all) {
        return t;
    }
    if all.contains("open of device") || all.contains("no SANE devices") {
        return Trouble::OutOfReach;
    }
    // The first complaint says what happened; the later ones are about stopping.
    fn says(l: &String) -> Option<&str> {
        let l = l.strip_prefix("scanimage: ")?.trim();
        (!["received signal", "trying to stop", "rounded value"].iter().any(|b| l.starts_with(b))).then_some(l)
    }
    let first = words.iter().find_map(says).unwrap_or("");
    let first = first.split_once("sane_start: ").or(first.split_once("sane_read: ")).map_or(first, |f| f.1);
    Trouble::Cable(first.trim_end_matches('.').into())
}

/// Run it and take what it writes.
fn answer(args: &[String], cancel: &Cancel, seconds: u64) -> Result<String, Trouble> {
    let mut r = Run::new(args, Stdio::piped())?;
    let mut out = r.child.stdout.take().ok_or(Trouble::OutOfReach)?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut v = vec![];
        let _ = out.read_to_end(&mut v);
        let _ = tx.send(v);
    });
    let until = Instant::now() + Duration::from_secs(seconds);
    let v = loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(v) => break v,
            Err(RecvTimeoutError::Disconnected) => break vec![],
            Err(_) => {}
        }
        cancel.check()?;
        if Instant::now() > until {
            return Err(Trouble::Asleep);
        }
    };
    r.end(cancel, Duration::from_secs(5))?;
    Ok(String::from_utf8_lossy(&v).into_owned())
}

struct Device {
    key: String,
    name: String,
    /// The same after the next start of the computer, when the key may be another one.
    id: String,
}

/// One line for each device: key, maker, model, kind.
fn devices(list: &str) -> Vec<Device> {
    let mut v: Vec<Device> = vec![];
    for l in list.lines() {
        let f: Vec<&str> = l.split('\t').map(str::trim).collect();
        let [key, maker, model, kind] = f[..] else { continue };
        let backend = key.split(':').next().unwrap_or("");
        let here = ["127.0.0.1", "localhost", "[::1]", "ip=::1"].iter().any(|w| key.contains(w) || kind.contains(w));
        // Webcams are not scanners. Scanners on the network are found without SANE; the ones that new
        // printers offer over their USB cable look the same but live on this computer.
        let skip = match backend {
            "v4l" => true,
            "airscan" | "escl" => !here,
            "hpaio" => key.contains(":/net/"),
            _ => false,
        };
        if skip || key.is_empty() {
            continue;
        }
        let nobody = ["noname", "escl", "wsd"].iter().any(|n| maker.eq_ignore_ascii_case(n));
        let name = if nobody || model.to_lowercase().starts_with(&maker.to_lowercase()) { model.to_string() } else { format!("{maker} {model}") };
        let name = name.replace('_', " ");
        // Two ways to the same scanner: the first one is SANE's own choice.
        if backend == "escl" && v.iter().any(|d| d.key.starts_with("airscan")) {
            continue;
        }
        let mut id = format!("{backend}:{name}").to_lowercase();
        if v.iter().any(|d| d.id == id) {
            id = key.to_string();
        }
        v.push(Device { key: key.into(), name, id });
    }
    v
}
fn list(cancel: &Cancel) -> Result<Vec<Device>, Trouble> {
    Ok(devices(&answer(&["-f".into(), "%d\t%v\t%m\t%t%n".into()], cancel, 60)?))
}

/// What is plugged in, as far as the system tells without waking anything.
fn plugged() -> Vec<OsString> {
    let mut v: Vec<OsString> = std::fs::read_dir("/sys/bus/usb/devices").map(|d| d.filter_map(|e| Some(e.ok()?.file_name())).collect()).unwrap_or_default();
    v.sort();
    v
}

pub(super) fn look(stop: &Cancel, on: &mut dyn FnMut(Found)) {
    let mut told: Vec<Scanner> = vec![];
    let mut looked = false;
    let begun = Instant::now();
    loop {
        let before = plugged();
        // Some of SANE's parts take many seconds to look round. Do not let the person wait for them.
        let (tx, rx) = channel();
        let s = stop.clone();
        std::thread::spawn(move || {
            let _ = tx.send(list(&s));
        });
        let found = loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(l) => break l,
                Err(RecvTimeoutError::Disconnected) => break Err(Trouble::OutOfReach),
                Err(_) => {}
            }
            if stop.is_cancelled() {
                return;
            }
            if !looked && begun.elapsed() > Duration::from_secs(5) {
                looked = true;
                on(Found::Looked);
            }
        };
        // Without the program there is nothing to do here.
        let missing = matches!(&found, Err(Trouble::Cable(w)) if w.contains("not installed"));
        if let Ok(l) = found {
            let now: Vec<Scanner> = l.iter().map(|d| scanner(&d.key, &d.name, &d.id)).collect();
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
        if missing {
            return;
        }
        // Look again when something is plugged in or pulled out.
        loop {
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(100));
                if stop.is_cancelled() {
                    return;
                }
            }
            if plugged() != before {
                // Give it a moment to settle.
                std::thread::sleep(Duration::from_secs(1));
                break;
            }
        }
    }
}

/// Asking SANE takes seconds, so believe that it is there. Scanning finds out.
pub(super) fn here(_key: &str) -> bool {
    true
}

/// One setting of a scanner, as `scanimage -A` lists it.
#[derive(Debug, Clone, PartialEq)]
enum Offer {
    List(Vec<String>),
    /// From, to, and the unit.
    Range(f32, f32, String),
}
#[derive(Debug, Clone, Default)]
struct Offers(Vec<(String, Offer)>);
impl Offers {
    fn read(text: &str) -> Offers {
        let mut v = vec![];
        for l in text.lines() {
            // Settings are set in by four places, their explanations by eight.
            let Some(l) = l.strip_prefix("    ").filter(|l| l.starts_with('-')) else { continue };
            if l.trim_end().ends_with("[inactive]") {
                continue;
            }
            let Some((name, rest)) = l.split_once([' ', '[', '=']) else { continue };
            let rest = rest.split(" [").next().unwrap_or("").split(" (in steps").next().unwrap_or("").trim();
            let offer = match rest.split_once("..") {
                Some((a, b)) if a.parse::<f32>().is_ok() => {
                    let end = b.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(b.len());
                    Offer::Range(a.parse().unwrap_or(0.), b[..end].parse().unwrap_or(0.), b[end..].trim_matches(|c: char| c == ',' || c == '.').into())
                }
                _ => Offer::List(rest.split('|').map(|s| s.trim().to_string()).collect()),
            };
            v.push((name.to_string(), offer));
        }
        Offers(v)
    }
    fn get(&self, name: &str) -> Option<&Offer> {
        self.0.iter().find(|o| o.0 == name).map(|o| &o.1)
    }
    fn list(&self, name: &str) -> &[String] {
        match self.get(name) {
            Some(Offer::List(l)) => l,
            _ => &[],
        }
    }
    /// The longest length this allows, in millimetres.
    fn length(&self, name: &str, dpi: f32) -> f32 {
        match self.get(name) {
            Some(Offer::Range(_, to, unit)) if unit == "pel" => to / dpi * 25.4,
            Some(Offer::Range(_, to, _)) => *to,
            _ => 0.,
        }
    }
    fn dpi(&self) -> Vec<u32> {
        let number = |s: &String| s.trim_end_matches("dpi").parse::<f32>().ok().map(|n| n.round() as u32);
        match self.get("--resolution") {
            Some(Offer::List(l)) => {
                let mut v: Vec<u32> = l.iter().filter_map(number).filter(|n| *n > 0).collect();
                v.sort_unstable();
                v
            }
            Some(Offer::Range(a, b, _)) => [75, 100, 150, 200, 300, 400, 600, 1200].into_iter().filter(|d| (*a..=*b).contains(&(*d as f32))).collect(),
            None => vec![],
        }
    }
    /// The name of the mode for this kind of picture.
    fn mode(&self, c: Colour) -> Option<String> {
        let l = self.list("--mode");
        let wanted: &[&str] = if c == Colour::Colour { &["color", "colour"] } else { &["gray", "grey"] };
        let bad = ["halftone", "diffusion", "lineart", "16", "48", "1 bit", "binary"];
        l.iter()
            .filter(|m| wanted.iter().any(|w| m.to_lowercase().contains(w)))
            .min_by_key(|m| (bad.iter().any(|b| m.to_lowercase().contains(b)), m.len()))
            .cloned()
    }
}

/// The names this scanner has for its glass, its feeder, and its feeder with both sides.
#[derive(Debug, Default, Clone, PartialEq)]
struct Sources {
    glass: Option<String>,
    feeder: Option<String>,
    both: Option<String>,
}
fn sources(l: &[String]) -> Sources {
    let mut s = Sources::default();
    for name in l {
        let n = name.to_lowercase();
        let feeds = ["adf", "feeder", "document feed"].iter().any(|w| n.contains(w));
        let both = ["duplex", "both"].iter().any(|w| n.contains(w));
        let slot = if both {
            &mut s.both
        } else if feeds && !n.contains("back") {
            &mut s.feeder
        } else if ["flat", "normal", "glass", "platen"].iter().any(|w| n.contains(w)) {
            &mut s.glass
        } else {
            continue;
        };
        slot.get_or_insert_with(|| name.clone());
    }
    s
}

fn offers(key: &str, source: Option<&String>, cancel: &Cancel) -> Result<Offers, Trouble> {
    let mut a = vec!["-d".to_string(), key.into()];
    if let Some(s) = source {
        a.extend(["--source".into(), s.clone()]);
    }
    a.push("-A".into());
    Ok(Offers::read(&answer(&a, cancel, 60)?))
}
fn limits(o: &Offers) -> Limits {
    let dpi = o.dpi();
    let at = 300.;
    let mut colours = vec![];
    for c in [Colour::Colour, Colour::Grey] {
        if o.mode(c).is_some() {
            colours.push(c);
        }
    }
    if colours.is_empty() {
        colours.push(Colour::Grey);
    }
    Limits { width_mm: o.length("-x", at), height_mm: o.length("-y", at), colours, dpi: if dpi.is_empty() { vec![300] } else { dpi } }
}

/// The scanner may have another key than last time.
fn key_now(s: &Scanner, key: &str, cancel: &Cancel) -> Result<String, Trouble> {
    let l = list(cancel)?;
    let same = l.iter().find(|d| format!("cable:{}", d.id) == s.id).or(l.iter().find(|d| d.key == key));
    same.map(|d| d.key.clone()).ok_or(Trouble::OutOfReach)
}

pub(super) fn abilities(s: &Scanner, key: &str, cancel: &Cancel) -> Result<(Abilities, State), Trouble> {
    let (key, first) = match offers(key, None, cancel) {
        Err(Trouble::OutOfReach) => {
            let k = key_now(s, key, cancel)?;
            let o = offers(&k, None, cancel)?;
            (k, o)
        }
        r => (key.to_string(), r?),
    };
    let names = sources(first.list("--source"));
    let mut a = Abilities { name: s.name.clone(), ..Default::default() };
    if names == Sources::default() {
        // Only one place to put paper, and it does not say which.
        a.glass = Some(limits(&first));
    }
    for (name, to) in [(&names.glass, &mut a.glass), (&names.feeder, &mut a.feeder), (&names.both, &mut a.both_sides)] {
        if name.is_some() {
            *to = Some(limits(&offers(&key, name.as_ref(), cancel)?));
        }
    }
    if a.feeder.is_none() {
        a.feeder = a.both_sides.clone();
    }
    // SANE has no common way to ask whether paper is in the feeder.
    Ok((a, State { ready: true, ..Default::default() }))
}

pub(super) fn scan(s: &Scanner, key: &str, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    on(Event::Stage(Stage::Connecting));
    let first = offers(key, None, cancel);
    let (key, first) = match first {
        Err(Trouble::OutOfReach) => {
            let k = key_now(s, key, cancel)?;
            let o = offers(&k, None, cancel)?;
            (k, o)
        }
        r => (key.to_string(), r?),
    };
    let names = sources(first.list("--source"));
    let feeder = if settings.both_sides { names.both.clone().or(names.feeder.clone()) } else { names.feeder.clone().or(names.both.clone()) };
    let both = settings.both_sides && feeder.is_some() && feeder == names.both;
    let has_glass = names.glass.is_some() || feeder.is_none();
    match settings.source {
        Source::Glass if !has_glass => return Err(Trouble::NotOffered("it has no glass".into())),
        Source::Feeder if feeder.is_none() => return Err(Trouble::NotOffered("it has no feeder".into())),
        _ => {}
    }
    if settings.source != Source::Glass
        && let Some(f) = &feeder
    {
        // Only trying tells whether there is paper in the feeder.
        match from_feeder(&key, f, both, settings, cancel, on) {
            Err(Trouble::FeederEmpty) if settings.source == Source::Auto && has_glass => {}
            r => return r,
        }
    }
    from_glass(&key, names.glass.as_ref(), &first, settings, cancel, on)
}

fn order(key: &str, source: Option<&String>, o: &Offers, settings: &Settings) -> (Vec<String>, f32) {
    let l = limits(o);
    let dpi = crate::net::escl::nearest(&l.dpi, settings.dpi).unwrap_or(300);
    let mut a = vec!["-d".to_string(), key.into()];
    let mut set = |name: &str, value: String| a.extend([name.to_string(), value]);
    if let Some(s) = source {
        set("--source", s.clone());
    }
    let colour = if l.colours.contains(&settings.colour) { settings.colour } else { l.colours[0] };
    if let Some(m) = o.mode(colour) {
        set("--mode", m);
    }
    if o.list("--depth").iter().any(|d| d.trim_end_matches("bit") == "8") {
        set("--depth", "8".into());
    }
    if o.get("--resolution").is_some() {
        set("--resolution", dpi.to_string());
    }
    let (mut w, mut h) = (l.width_mm, l.height_mm);
    // Feeders for long strips offer metres. A sheet is not longer than this.
    h = h.min(440.);
    if let Paper::Size(x, y) = settings.paper {
        (w, h) = (w.min(x), h.min(y));
    }
    if w > 10. && h > 10. {
        let pel = |mm: f32, name: &str| if matches!(o.get(name), Some(Offer::Range(_, _, u)) if u == "pel") { format!("{:.0}", mm / 25.4 * dpi as f32) } else { format!("{mm}") };
        for (n, v) in [("-l", 0.), ("-t", 0.), ("-x", w), ("-y", h)] {
            if o.get(n).is_some() {
                set(n, pel(v, n));
            }
        }
    }
    set("--format", "pnm".into());
    (a, dpi as f32)
}

/// The start of a PNM file: width, height, channels, bits, and where the pixels begin.
fn head(b: &[u8]) -> Option<(usize, usize, usize, usize, usize)> {
    let (c, bits) = match b.get(..2)? {
        b"P6" => (3, 8),
        b"P5" => (1, 8),
        b"P4" => (1, 1),
        _ => return None,
    };
    let mut at = 2;
    let mut n = vec![];
    while n.len() < if bits == 1 { 2 } else { 3 } {
        while b.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        if b[at] == b'#' {
            while *b.get(at)? != b'\n' {
                at += 1;
            }
            continue;
        }
        let from = at;
        while b.get(at)?.is_ascii_digit() {
            at += 1;
        }
        if at == from {
            return None;
        }
        n.push(std::str::from_utf8(&b[from..at]).ok()?.parse::<usize>().ok()?);
    }
    let bits = if bits == 8 && n[2] > 255 { 16 } else { bits };
    (n[0] > 0 && n[0] < 1 << 20 && n[1] < 1 << 20).then_some((n[0], n[1], c, bits, at + 1))
}

/// Turn a PNM file into a picture, as far as it is there.
fn picture(b: &[u8], dpi: f32) -> Option<Picture> {
    let (w, h, c, bits, at) = head(b)?;
    let row = if bits == 1 { w.div_ceil(8) } else { w * c * bits / 8 };
    let body = &b[at.min(b.len())..];
    let rows = h.min(body.len() / row);
    if rows == 0 {
        return None;
    }
    let body = &body[..rows * row];
    let pixels = match bits {
        8 => body.to_vec(),
        16 => body.chunks_exact(2).map(|p| p[0]).collect(),
        _ => body.chunks_exact(row).flat_map(|r| (0..w).map(|x| if r[x / 8] >> (7 - x % 8) & 1 == 1 { 0 } else { 255 })).collect(),
    };
    Some(Picture { width: w as u32, height: rows as u32, colour: c == 3, dpi, pixels })
}

/// A small copy of what is there so far.
fn partly(b: &[u8], dpi: f32) -> Option<(Picture, u32)> {
    const STEP: usize = 4;
    let (w, h, c, bits, at) = head(b)?;
    let (sw, sh) = (w / STEP, h / STEP);
    if bits != 8 || sw < 2 || sh < 2 {
        return None;
    }
    let rows = ((b.len() - at.min(b.len())) / (w * c * STEP)).min(sh);
    let mut p = Picture::filled(sw as u32, sh as u32, c == 3, dpi / STEP as f32, 255);
    for y in 0..rows {
        for x in 0..sw {
            for k in 0..c {
                let one = |dy: usize, dx: usize| b[at + ((y * STEP + dy) * w + x * STEP + dx) * c + k] as u32;
                p.pixels[(y * sw + x) * c + k] = ((one(0, 0) + one(1, 2) + one(2, 1) + one(3, 3)) / 4) as u8;
            }
        }
    }
    (rows > 0).then_some((p, rows as u32))
}

fn from_glass(key: &str, source: Option<&String>, first: &Offers, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    let own;
    let o = if source.is_some() {
        own = offers(key, source, cancel)?;
        &own
    } else {
        first
    };
    let (args, dpi) = order(key, source, o, settings);
    let mut r = Run::new(&args, Stdio::piped())?;
    let mut out = r.child.stdout.take().ok_or(Trouble::OutOfReach)?;
    on(Event::Stage(Stage::Scanning(1)));
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut part = vec![0; 256 << 10];
        while let Ok(n) = out.read(&mut part) {
            if n == 0 || tx.send(part[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut file = vec![];
    let mut shown = Instant::now();
    let mut heard = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(60)) {
            Ok(p) => {
                file.extend_from_slice(&p);
                heard = Instant::now();
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(_) => {}
        }
        cancel.check()?;
        r.hear();
        if heard.elapsed() > Duration::from_secs(120) {
            return Err(Trouble::Asleep);
        }
        if shown.elapsed() > Duration::from_millis(250) {
            shown = Instant::now();
            if let Some((p, rows)) = partly(&file, dpi) {
                on(Event::Partly(p, rows));
            }
        }
    }
    let end = r.end(cancel, Duration::from_secs(30));
    let all = head(&file).map_or(0, |h| h.1 as u32);
    match (picture(&file, dpi), end) {
        (Some(p), Ok(())) => {
            on(Event::Page(Page { number: 1, source: Source::Glass, back: false, whole: true, picture: p, jpeg: None }));
            Ok(1)
        }
        // It broke off in the middle: keep what there is, if it is worth keeping.
        (Some(p), Err(t)) if p.height * 5 > all && t != Trouble::Cancelled => {
            on(Event::Page(Page { number: 1, source: Source::Glass, back: false, whole: false, picture: p, jpeg: None }));
            Err(t)
        }
        (_, Err(t)) => Err(t),
        (None, Ok(())) => Err(Trouble::Strange("no picture".into())),
    }
}

fn from_feeder(key: &str, source: &String, both: bool, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    let o = offers(key, Some(source), cancel)?;
    let (mut args, dpi) = order(key, Some(source), &o, settings);
    let place = folder()?;
    args.push(format!("--batch={}/%d.pnm", place.0.display()));
    // It then names every page on its own line as soon as the file is finished.
    args.push("--batch-print".into());
    let mut r = Run::new(&args, Stdio::piped())?;
    let out = r.child.stdout.take().ok_or(Trouble::OutOfReach)?;
    on(Event::Stage(Stage::Scanning(1)));
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let mut pages = 0;
    let mut heard = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(60)) {
            Ok(l) => {
                heard = Instant::now();
                let p = std::path::PathBuf::from(l.trim());
                if p.parent() != Some(&place.0) {
                    continue;
                }
                let file = std::fs::read(&p).map_err(|e| Trouble::Cable(e.to_string()))?;
                let _ = std::fs::remove_file(&p);
                // The sheet that got stuck gives a file too, with the end missing.
                let whole = head(&file).is_some_and(|(w, h, c, bits, at)| file.len() - at >= if bits == 1 { w.div_ceil(8) } else { w * c * bits / 8 } * h);
                if !whole {
                    continue;
                }
                let Some(picture) = picture(&file, dpi) else { continue };
                pages += 1;
                on(Event::Page(Page { number: pages, source: Source::Feeder, back: both && pages % 2 == 0, whole: true, picture, jpeg: None }));
                on(Event::Stage(Stage::Scanning(pages + 1)));
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(_) => {}
        }
        cancel.check()?;
        r.hear();
        if heard.elapsed() > Duration::from_secs(180) {
            return Err(Trouble::Asleep);
        }
    }
    r.hear();
    match r.end(cancel, Duration::from_secs(30)) {
        Err(Trouble::FeederEmpty) if pages > 0 => Ok(pages),
        Err(t) => Err(t),
        Ok(()) if pages == 0 => Err(Trouble::FeederEmpty),
        Ok(()) => Ok(pages),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_devices() {
        let l = "genesys:libusb:001:004\tCanon\tLiDE 210\tflatbed scanner\n\
                 v4l:/dev/video0\tNoname\tIntegrated Camera\tvirtual device\n\
                 airscan:e0:Canon G3020 series\teSCL\tCanon G3020 series\tip=192.168.1.20\n\
                 airscan:e1:HP LaserJet M28\teSCL\tHP LaserJet M28\tip=127.0.0.1\n\
                 escl:http://127.0.0.1:60000\tHP\tLaserJet M28\tflatbed scanner\n\
                 hpaio:/net/OfficeJet?ip=1.2.3.4\tHewlett-Packard\tOfficeJet\tall-in-one\n\
                 hpaio:/usb/Deskjet_2540?serial=X\tHewlett-Packard\tDeskjet_2540\tall-in-one\n\n";
        let d: Vec<String> = devices(l).iter().map(|d| format!("{} | {}", d.name, d.id)).collect();
        assert_eq!(d, ["Canon LiDE 210 | genesys:canon lide 210", "HP LaserJet M28 | airscan:hp laserjet m28", "Hewlett-Packard Deskjet 2540 | hpaio:hewlett-packard deskjet 2540"]);
    }

    #[test]
    fn reads_the_list_of_settings() {
        let o = Offers::read(
            "All options specific to device `x':\n  Scan Mode:\n    --mode Lineart|Gray|Color [Gray]\n        Selects the scan mode.\n    --depth 8|16 [8]\n    --resolution 75|100|150|300|600dpi [75]\n    --source Flatbed|ADF|ADF Duplex [Flatbed]\n    --threshold 0..100% (in steps of 1) [inactive]\n  Geometry:\n    -l 0..215.9mm [0]\n    -x 0..215.9mm [215.9]\n    -y 0..297.18mm (in steps of 0.1) [297.18]\n",
        );
        assert_eq!(o.dpi(), [75, 100, 150, 300, 600]);
        assert_eq!(o.length("-y", 300.), 297.18);
        assert_eq!(o.mode(Colour::Colour).as_deref(), Some("Color"));
        assert_eq!(o.mode(Colour::Grey).as_deref(), Some("Gray"));
        assert!(o.get("--threshold").is_none());
        let s = sources(o.list("--source"));
        assert_eq!((s.glass.as_deref(), s.feeder.as_deref(), s.both.as_deref()), (Some("Flatbed"), Some("ADF"), Some("ADF Duplex")));
        let (a, dpi) = order("x", None, &o, &Settings { paper: Paper::A4, dpi: 250, ..Default::default() });
        assert_eq!(dpi, 300.);
        assert_eq!(a.join(" "), "-d x --mode Color --depth 8 --resolution 300 -l 0 -x 210 -y 297 --format pnm");
    }

    #[test]
    fn says_what_happened_first() {
        let w = ["scanimage: sane_read: Error during device I/O", "scanimage: received signal 13", "scanimage: trying to stop scanner"].map(String::from);
        assert_eq!(trouble(&w, Some(9)), Trouble::Cable("Error during device I/O".into()));
        assert_eq!(trouble(&["scanimage: open of device x failed: Invalid argument".into()], Some(1)), Trouble::OutOfReach);
    }

    #[test]
    fn reads_pnm() {
        let mut f = b"P6\n# SANE data follows\n2 3\n255\n".to_vec();
        f.extend(1..=12);
        let p = picture(&f, 100.).unwrap();
        assert_eq!((p.width, p.height, p.colour, p.pixels.len()), (2, 2, true, 12));
        let p = picture(b"P4\n9 1\n\x7F\x80", 100.).unwrap();
        assert_eq!(p.pixels, [255, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(picture(b"P5\n2", 100.).is_none());
    }
}
