//! A scanner that does not exist. It speaks the shared scanning method on this computer only, and has
//! the odd habits of real makes on request: slow, busy, asleep, jams, wrong lengths, odd endings,
//! home-made certificates, connections that break.

use scan_engine::testing::Both;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the scanner has: glass, feeder, both sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Build {
    #[default]
    GlassOnly,
    GlassAndFeeder,
    /// The feeder scans both sides at once.
    BothSides,
    FeederOnly,
}

/// How it tells the length of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Length {
    #[default]
    Right,
    Chunked,
    /// Chunks with notes, capital letters and spaces, as the standard allows.
    ChunkedFancy,
    /// The last, empty chunk never comes; the connection just ends.
    ChunkedNoEnd,
    /// Says more than it sends.
    TooLong,
    /// Says less than it sends.
    TooShort,
    /// Says nothing and hangs up at the end.
    None,
}

/// How it says that there are no more pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Ending {
    #[default]
    NotFound,
    Gone,
    /// "Not ready" for ever; only the status page tells that the job is over.
    NeverReady,
    /// 200 with nothing in it.
    Empty,
    Conflict,
}

/// Where it says the new job is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Where {
    #[default]
    Full,
    PathOnly,
    /// `http://localhost/...` whatever its real address is.
    WrongHost,
    /// Says nothing at all.
    Missing,
}

#[derive(Clone, Debug, Default)]
pub struct Habits {
    pub build: Build,
    /// Hears nothing for this long after the first call.
    pub asleep: Duration,
    /// At work for somebody else for this long after the start.
    pub busy: Duration,
    /// "Not ready yet" this many times before each page.
    pub warming: u32,
    /// Bytes per second.
    pub speed: Option<usize>,
    /// The paper gets stuck after this many pages.
    pub jam_after: Option<u32>,
    pub two_sheets_after: Option<u32>,
    pub lid_open: bool,
    pub length: Length,
    pub ending: Ending,
    pub location: Where,
    /// Break the connection this many times in the middle of a page.
    pub breaks: u32,
    /// A page that was cut off is offered once more.
    pub offers_again: bool,
    /// Lines end in the old way, header names are in small letters.
    pub sloppy_lines: bool,
    /// Turns down orders in the newer wording.
    pub picky: bool,
    /// Sends pages in this resolution, whatever it was asked for.
    pub own_dpi: Option<u32>,
    /// The page's file says it is taller than it is.
    pub tall_tale: bool,
    pub password: bool,
    /// Sends everybody to the encrypted address.
    pub only_secure: bool,
    /// Pages come as PDF files.
    pub pdf: bool,
    /// Has no status page.
    pub no_status: bool,
    /// Certificate and key for an encrypted side.
    pub secure: Option<(PathBuf, PathBuf)>,
}

/// What a page was asked to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub feeder: bool,
    pub back: bool,
    /// Counted from 0.
    pub page: u32,
    pub dpi: u32,
    pub colour: bool,
    /// In 300ths of an inch.
    pub width: u32,
    pub height: u32,
}

/// Makes the JPEG file for an order.
pub type Pages = Arc<dyn Fn(&Order) -> Vec<u8> + Send + Sync>;

struct Job {
    number: u32,
    order: Order,
    given: u32,
    state: &'static str,
    waits: u32,
}

struct Inside {
    habits: Habits,
    pages: Pages,
    port: AtomicU32,
    secure_port: AtomicU32,
    sheets: AtomicU32,
    jobs: Mutex<Vec<Job>>,
    first_call: Mutex<Option<Instant>>,
    born: Instant,
    breaks: AtomicU32,
    log: Mutex<Vec<String>>,
    stop: AtomicBool,
}

pub struct Pretend {
    pub port: u16,
    pub secure_port: Option<u16>,
    inside: Arc<Inside>,
}

impl Drop for Pretend {
    fn drop(&mut self) {
        self.inside.stop.store(true, SeqCst);
        for p in [Some(self.port), self.secure_port].into_iter().flatten() {
            let _ = TcpStream::connect(("127.0.0.1", p));
        }
    }
}

impl Pretend {
    /// Start one, with this many sheets in its feeder.
    pub fn start(habits: Habits, sheets: u32, pages: Pages) -> std::io::Result<Pretend> {
        Self::start_at(0, habits, sheets, pages)
    }
    pub fn start_at(port: u16, habits: Habits, sheets: u32, pages: Pages) -> std::io::Result<Pretend> {
        let inside = Arc::new(Inside {
            breaks: AtomicU32::new(habits.breaks),
            pages,
            port: AtomicU32::new(0),
            secure_port: AtomicU32::new(0),
            sheets: AtomicU32::new(sheets),
            jobs: Mutex::default(),
            first_call: Mutex::default(),
            born: Instant::now(),
            log: Mutex::default(),
            stop: AtomicBool::new(false),
            habits,
        });
        let listen = |port: u16, secure: bool| -> std::io::Result<u16> {
            let l = TcpListener::bind(("127.0.0.1", port))?;
            let port = l.local_addr()?.port();
            let me = inside.clone();
            std::thread::spawn(move || {
                for s in l.incoming() {
                    if me.stop.load(SeqCst) {
                        return;
                    }
                    let (Ok(s), me) = (s, me.clone()) else { continue };
                    std::thread::spawn(move || me.serve(s, secure));
                }
            });
            Ok(port)
        };
        let port = listen(port, false)?;
        inside.port.store(port as u32, SeqCst);
        let secure_port = if inside.habits.secure.is_some() { Some(listen(0, true)?) } else { None };
        inside.secure_port.store(secure_port.unwrap_or(0) as u32, SeqCst);
        Ok(Pretend { port, secure_port, inside })
    }
    /// Every request so far, as `GET /eSCL/ScannerStatus`.
    pub fn log(&self) -> Vec<String> {
        self.inside.log.lock().unwrap().clone()
    }
    pub fn load(&self, sheets: u32) {
        self.inside.sheets.store(sheets, SeqCst);
    }
    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
    /// The orders it has been given.
    pub fn orders(&self) -> Vec<Order> {
        self.inside.jobs.lock().unwrap().iter().map(|j| j.order.clone()).collect()
    }
    /// How its jobs have ended.
    pub fn ends(&self) -> Vec<&'static str> {
        self.inside.jobs.lock().unwrap().iter().map(|j| j.state).collect()
    }
}

/// A home-made certificate, as every scanner has one. Needs the `openssl` program.
pub fn certificate(dir: &std::path::Path) -> Option<(PathBuf, PathBuf)> {
    let (c, k) = (dir.join("pretend-cert.pem"), dir.join("pretend-key.pem"));
    let ok = std::process::Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=pretend-scanner", "-keyout"])
        .arg(&k)
        .arg("-out")
        .arg(&c)
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some((c, k))
}

fn between<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let at = s.find(&format!(":{tag}>"))? + tag.len() + 2;
    s[at..].split('<').next()
}

impl Inside {
    fn serve(&self, tcp: TcpStream, secure: bool) {
        // A sleeping scanner takes the call and says nothing.
        {
            let mut f = self.first_call.lock().unwrap();
            let first = *f.get_or_insert_with(Instant::now);
            drop(f);
            if first.elapsed() < self.habits.asleep {
                std::thread::sleep(self.habits.asleep - first.elapsed());
                return;
            }
        }
        let _ = tcp.set_read_timeout(Some(Duration::from_millis(100)));
        let _ = tcp.set_nodelay(true);
        let mut wire: Box<dyn Both> = match (&self.habits.secure, secure) {
            (Some((c, k)), true) => match scan_engine::testing::serve(tcp, c, k) {
                Ok(w) => w,
                Err(_) => return,
            },
            _ => Box::new(tcp),
        };
        // Several requests may come over one connection.
        while let Some((line, headers, body)) = self.hear(&mut wire) {
            let mut it = line.split(' ');
            let (method, path) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
            self.log.lock().unwrap().push(format!("{method} {path}{}", if secure { " (secure)" } else { "" }));
            let close = headers.get("connection").is_some_and(|c| c == "close");
            if !self.answer(&mut wire, &method, &path, &body, secure) || close {
                return;
            }
        }
    }

    fn hear(&self, wire: &mut Box<dyn Both>) -> Option<(String, HashMap<String, String>, String)> {
        let mut all = vec![];
        let mut buf = [0; 4096];
        let start = Instant::now();
        loop {
            if let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&all[..end]).to_string();
                let mut lines = head.split("\r\n");
                let first = lines.next()?.to_string();
                let h: HashMap<String, String> =
                    lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string())).collect();
                let n: usize = h.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
                if all.len() >= end + 4 + n {
                    return Some((first, h, String::from_utf8_lossy(&all[end + 4..end + 4 + n]).to_string()));
                }
            }
            match wire.read(&mut buf) {
                Ok(0) => return None,
                Ok(n) => all.extend(&buf[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if start.elapsed() > Duration::from_secs(5) || self.stop.load(SeqCst) {
                        return None;
                    }
                }
                Err(_) => return None,
            }
        }
    }

    fn head(&self, status: u16, more: &[(&str, String)]) -> Vec<u8> {
        let end = if self.habits.sloppy_lines { "\n" } else { "\r\n" };
        let mut s = if self.habits.sloppy_lines { format!("HTTP/1.0 {status}{end}") } else { format!("HTTP/1.1 {status} Said{end}") };
        for (k, v) in more {
            let k = if self.habits.sloppy_lines { k.to_lowercase() } else { k.to_string() };
            s += &format!("{k}: {v}{end}");
        }
        (s + end).into_bytes()
    }

    /// A short answer. `true` when the connection may be used again.
    fn say(&self, wire: &mut dyn Write, status: u16, more: &[(&str, String)], body: &str) -> bool {
        let mut h = more.to_vec();
        h.push(("Content-Length", body.len().to_string()));
        if !body.is_empty() {
            h.push(("Content-Type", "text/xml".into()));
        }
        let mut m = self.head(status, &h);
        m.extend(body.as_bytes());
        wire.write_all(&m).is_ok()
    }

    fn answer(&self, wire: &mut Box<dyn Both>, method: &str, path: &str, body: &str, secure: bool) -> bool {
        let h = &self.habits;
        let wire: &mut dyn Write = wire;
        if h.only_secure && !secure {
            let to = format!("https://127.0.0.1:{}{path}", self.secure_port.load(SeqCst));
            return self.say(wire, 301, &[("Location", to)], "");
        }
        match (method, path) {
            ("GET", "/eSCL/ScannerCapabilities") => self.say(wire, 200, &[], &self.caps()),
            ("GET", "/eSCL/ScannerStatus") if h.no_status => self.say(wire, 404, &[], ""),
            ("GET", "/eSCL/ScannerStatus") => self.say(wire, 200, &[], &self.status()),
            ("POST", "/eSCL/ScanJobs") => self.order(wire, body),
            ("GET", p) if p.ends_with("/NextDocument") => {
                let n = p.trim_end_matches("/NextDocument").rsplit('/').next().and_then(|n| n.parse().ok()).unwrap_or(0);
                self.next(wire, n)
            }
            ("DELETE", p) => {
                let n: u32 = p.rsplit('/').next().and_then(|n| n.parse().ok()).unwrap_or(0);
                if let Some(j) = self.jobs.lock().unwrap().iter_mut().find(|j| j.number == n) {
                    j.state = "Canceled";
                }
                self.say(wire, 200, &[], "")
            }
            _ => self.say(wire, 404, &[], ""),
        }
    }

    fn caps(&self) -> String {
        let h = &self.habits;
        let profile = "<scan:SettingProfiles><scan:SettingProfile><scan:ColorModes><scan:ColorMode>Grayscale8</scan:ColorMode>\
            <scan:ColorMode>RGB24</scan:ColorMode></scan:ColorModes><scan:DocumentFormats><pwg:DocumentFormat>FORMAT</pwg:DocumentFormat>\
            <scan:DocumentFormatExt>FORMAT</scan:DocumentFormatExt></scan:DocumentFormats><scan:SupportedResolutions><scan:DiscreteResolutions>RES\
            </scan:DiscreteResolutions></scan:SupportedResolutions></scan:SettingProfile></scan:SettingProfiles>";
        let res: String = [75, 150, 300, 600]
            .iter()
            .map(|d| format!("<scan:DiscreteResolution><scan:XResolution>{d}</scan:XResolution><scan:YResolution>{d}</scan:YResolution></scan:DiscreteResolution>"))
            .collect();
        let profile = profile.replace("RES", &res).replace("FORMAT", if h.pdf { "application/pdf" } else { "image/jpeg" });
        let bed = |tag: &str, height: u32| {
            format!(
                "<scan:{tag}><scan:MinWidth>16</scan:MinWidth><scan:MaxWidth>2550</scan:MaxWidth><scan:MinHeight>16</scan:MinHeight>\
                 <scan:MaxHeight>{height}</scan:MaxHeight>{profile}</scan:{tag}>"
            )
        };
        let mut s = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><scan:ScannerCapabilities xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" \
             xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\"><pwg:Version>2.63</pwg:Version><pwg:MakeAndModel>Pretend 100</pwg:MakeAndModel>\
             <pwg:SerialNumber>P100</pwg:SerialNumber><scan:UUID>f0f0f0f0-0000-1000-8000-0000000",
        );
        s += &format!("{:05}</scan:UUID>", self.port.load(SeqCst));
        if h.build != Build::FeederOnly {
            s += &format!("<scan:Platen>{}</scan:Platen>", bed("PlatenInputCaps", 3508));
        }
        if h.build != Build::GlassOnly {
            s += "<scan:Adf>";
            s += &bed("AdfSimplexInputCaps", 4200);
            if h.build != Build::GlassAndFeeder {
                s += &bed("AdfDuplexInputCaps", 4200);
            }
            let duplex = if h.build != Build::GlassAndFeeder { "<scan:AdfOption>Duplex</scan:AdfOption>" } else { "" };
            s += &format!("<scan:FeederCapacity>50</scan:FeederCapacity><scan:AdfOptions><scan:AdfOption>DetectPaperLoaded</scan:AdfOption>{duplex}</scan:AdfOptions></scan:Adf>");
        }
        s + "</scan:ScannerCapabilities>"
    }

    fn jammed(&self) -> Option<&'static str> {
        let given = self.jobs.lock().unwrap().iter().filter(|j| j.order.feeder).map(|j| j.given).sum::<u32>();
        if self.habits.jam_after.is_some_and(|n| given >= n) {
            Some("ScannerAdfJam")
        } else if self.habits.two_sheets_after.is_some_and(|n| given >= n) {
            Some("ScannerAdfMultipickDetected")
        } else {
            None
        }
    }

    fn status(&self) -> String {
        let h = &self.habits;
        let jam = self.jammed();
        let running = self.jobs.lock().unwrap().iter().any(|j| j.state == "Processing");
        let state = if h.lid_open || jam.is_some() {
            "Stopped"
        } else if self.born.elapsed() < h.busy || running {
            "Processing"
        } else {
            "Idle"
        };
        let mut s = format!(
            "<?xml version=\"1.0\"?><scan:ScannerStatus xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" \
             xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\"><pwg:Version>2.63</pwg:Version><pwg:State>{state}</pwg:State>"
        );
        if h.lid_open {
            s += "<pwg:StateReasons><pwg:StateReason>CoverOpen</pwg:StateReason></pwg:StateReasons>";
        }
        if h.build != Build::GlassOnly {
            let f = jam.unwrap_or(if self.sheets.load(SeqCst) > 0 { "ScannerAdfLoaded" } else { "ScannerAdfEmpty" });
            s += &format!("<scan:AdfState>{f}</scan:AdfState>");
        }
        s += "<scan:Jobs>";
        for j in self.jobs.lock().unwrap().iter().rev() {
            s += &format!(
                "<scan:JobInfo><pwg:JobUri>/eSCL/ScanJobs/{}</pwg:JobUri><pwg:ImagesCompleted>{}</pwg:ImagesCompleted><pwg:JobState>{}</pwg:JobState></scan:JobInfo>",
                j.number, j.given, j.state
            );
        }
        s + "</scan:Jobs></scan:ScannerStatus>"
    }

    fn order(&self, wire: &mut dyn Write, body: &str) -> bool {
        let h = &self.habits;
        if h.password {
            return self.say(wire, 401, &[], "");
        }
        if self.born.elapsed() < h.busy || self.jobs.lock().unwrap().iter().any(|j| j.state == "Processing") {
            return self.say(wire, 503, &[("Retry-After", "1".into())], "");
        }
        if h.lid_open || self.jammed().is_some() {
            return self.say(wire, 409, &[], "");
        }
        if h.picky && (body.contains("DocumentFormatExt") || !body.contains(">2.0<")) {
            return self.say(wire, 400, &[], "");
        }
        let feeder = between(body, "InputSource") == Some("Feeder");
        if feeder && self.sheets.load(SeqCst) == 0 {
            return self.say(wire, 409, &[], "");
        }
        let n = |t: &str, or: u32| between(body, t).and_then(|v| v.parse().ok()).unwrap_or(or);
        let mut jobs = self.jobs.lock().unwrap();
        let number = 100 + jobs.len() as u32;
        jobs.push(Job {
            number,
            order: Order {
                feeder,
                back: between(body, "Duplex") == Some("true"),
                page: 0,
                dpi: n("XResolution", 300),
                colour: between(body, "ColorMode").is_some_and(|m| m.starts_with("RGB")),
                width: n("Width", 2550),
                height: n("Height", 3508),
            },
            given: 0,
            state: "Processing",
            waits: h.warming,
        });
        drop(jobs);
        let path = format!("/eSCL/ScanJobs/{number}");
        let more: Vec<(&str, String)> = match h.location {
            Where::Full => vec![("Location", format!("http://127.0.0.1:{}{path}", self.port.load(SeqCst)))],
            Where::PathOnly => vec![("Location", format!("{path}/"))],
            Where::WrongHost => vec![("Location", format!("http://localhost{path}"))],
            Where::Missing => vec![],
        };
        self.say(wire, 201, &more, "")
    }

    fn next(&self, wire: &mut dyn Write, number: u32) -> bool {
        let h = &self.habits;
        let mut jobs = self.jobs.lock().unwrap();
        let Some(j) = jobs.iter_mut().find(|j| j.number == number) else {
            drop(jobs);
            return self.say(wire, 404, &[], "");
        };
        if j.waits > 0 {
            j.waits -= 1;
            drop(jobs);
            return self.say(wire, 503, &[], "");
        }
        let (both, feeder, given) = (j.order.back, j.order.feeder, j.given);
        let sheets = self.sheets.load(SeqCst);
        let more = if feeder { sheets > 0 || both && given % 2 == 1 } else { given == 0 };
        if j.state != "Processing" || !more {
            if j.state == "Processing" {
                j.state = "Completed";
            }
            drop(jobs);
            return match h.ending {
                Ending::NotFound => self.say(wire, 404, &[], ""),
                Ending::Gone => self.say(wire, 410, &[], ""),
                Ending::NeverReady => self.say(wire, 503, &[], ""),
                Ending::Empty => self.say(wire, 200, &[], ""),
                Ending::Conflict => self.say(wire, 409, &[], ""),
            };
        }
        let mut order = Order { page: given, back: both && given % 2 == 1, ..j.order.clone() };
        drop(jobs);
        if feeder && self.jammed().is_some() {
            if let Some(j) = self.jobs.lock().unwrap().iter_mut().find(|j| j.number == number) {
                j.state = "Aborted";
            }
            return self.say(wire, 409, &[], "");
        }
        if let Some(d) = h.own_dpi {
            order.dpi = d;
        }
        let mut page = (self.pages)(&order);
        if h.tall_tale
            && let Some(at) = page.windows(2).position(|w| w == [0xFF, 0xC0])
        {
            let old = u16::from_be_bytes([page[at + 5], page[at + 6]]);
            page[at + 5..at + 7].copy_from_slice(&(old + old / 4).to_be_bytes());
        }
        if h.pdf {
            let mut f = b"%PDF-1.4\n5 0 obj<</Subtype/Image/Filter/DCTDecode>>stream\n".to_vec();
            f.extend(&page);
            f.extend(b"\nendstream endobj\n%%EOF");
            page = f;
        }
        let cut = self.breaks.load(SeqCst) > 0;
        let taken = |me: &Self| {
            if let Some(j) = me.jobs.lock().unwrap().iter_mut().find(|j| j.number == number) {
                j.given += 1;
                j.waits = me.habits.warming;
            }
            if feeder && !(both && !given.is_multiple_of(2)) {
                me.sheets.fetch_sub(1, SeqCst);
            }
        };
        if cut {
            self.breaks.fetch_sub(1, SeqCst);
            page.truncate(page.len() * 6 / 10);
        }
        if !(cut && h.offers_again) {
            taken(self);
        }
        let kind = ("Content-Type", if h.pdf { "application/pdf".to_string() } else { "image/jpeg".into() });
        let full = if cut { page.len() * 10 / 6 } else { page.len() };
        let (more, chunk) = match h.length {
            Length::Right => (Some(("Content-Length", full.to_string())), false),
            Length::TooLong => (Some(("Content-Length", (full + 5000).to_string())), false),
            Length::TooShort => (Some(("Content-Length", (full / 2).to_string())), false),
            Length::None => (None, false),
            _ => (Some(("Transfer-Encoding", "chunked".into())), true),
        };
        let mut heads = vec![kind];
        heads.extend(more);
        // What does not end clearly must end the connection.
        let ends = cut || !matches!(h.length, Length::Right | Length::Chunked | Length::ChunkedFancy);
        if ends {
            heads.push(("Connection", "close".into()));
        }
        if wire.write_all(&self.head(200, &heads)).is_err() {
            return false;
        }
        let size = h.speed.map_or(16_000, |s| (s / 20).max(1));
        for b in page.chunks(size) {
            let ok = if !chunk {
                wire.write_all(b)
            } else {
                let line = if h.length == Length::ChunkedFancy { format!("{:X} ;note=yes\r\n", b.len()) } else { format!("{:x}\r\n", b.len()) };
                let mut m = line.into_bytes();
                m.extend(b);
                m.extend(b"\r\n");
                wire.write_all(&m)
            };
            if ok.is_err() || wire.flush().is_err() {
                return false;
            }
            if h.speed.is_some() {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if chunk && !cut && h.length != Length::ChunkedNoEnd {
            let _ = wire.write_all(if h.length == Length::ChunkedFancy { b"0\r\nX-Note: end\r\n\r\n" } else { b"0\r\n\r\n" });
        }
        !ends
    }
}

/// Answer "is there a scanner here?" on this computer only, at the returned address.
pub fn announce(name: &str, port: u16, secure: bool, stop: Arc<AtomicBool>) -> std::io::Result<SocketAddr> {
    let s = UdpSocket::bind("127.0.0.1:0")?;
    let at = s.local_addr()?;
    s.set_read_timeout(Some(Duration::from_millis(50)))?;
    let name = name.to_string();
    std::thread::spawn(move || {
        let mut buf = [0; 2000];
        while !stop.load(SeqCst) {
            let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
            let kind = if secure { "_uscans" } else { "_uscan" };
            if !buf[..n].windows(kind.len() + 1).any(|w| w[0] as usize == kind.len() && &w[1..] == kind.as_bytes()) {
                continue;
            }
            let part = |m: &mut Vec<u8>, s: &str| {
                m.push(s.len() as u8);
                m.extend(s.as_bytes());
            };
            let mut m = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
            // Kind of service at 12, its owner's name later, both pointed to.
            part(&mut m, kind);
            part(&mut m, "_tcp");
            part(&mut m, "local");
            m.push(0);
            m.extend([0, 12, 0, 1, 0, 0, 0, 120]);
            m.extend(((name.len() + 3) as u16).to_be_bytes());
            let owner = m.len() as u16 | 0xC000;
            part(&mut m, &name);
            m.extend([0xC0, 12]);
            m.extend(owner.to_be_bytes());
            m.extend([0, 33, 0x80, 1, 0, 0, 0, 120, 0, 17, 0, 0, 0, 0]);
            m.extend(port.to_be_bytes());
            let host = m.len() as u16 | 0xC000;
            part(&mut m, "pretend");
            m.extend([0xC0, 12 + kind.len() as u8 + 6]);
            m.push(0);
            let uuid = format!("UUID=f0f0f0f0-0000-1000-8000-0000000{port:05}");
            let notes = ["txtvers=1", "rs=eSCL", "ty=Pretend 100", "note=Study", &uuid];
            m.extend(owner.to_be_bytes());
            m.extend([0, 16, 0x80, 1, 0, 0, 0, 120]);
            m.extend((notes.iter().map(|n| n.len() + 1).sum::<usize>() as u16).to_be_bytes());
            for n in notes {
                part(&mut m, n);
            }
            m.extend(host.to_be_bytes());
            m.extend([0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4, 127, 0, 0, 1]);
            let _ = s.send_to(&m, from);
        }
    });
    Ok(at)
}
