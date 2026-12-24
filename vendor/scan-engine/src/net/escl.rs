//! The method most network scanners share, called eSCL: a few web pages on the scanner that say what it
//! can do and how it is, take an order, and hand out the finished pages one by one.

use super::http::{Client, Head, Site};
use super::xml::{Node, safe};
use crate::picture::Incoming;
use crate::scan::{Abilities, Colour, Event, Feeder, Limits, Page, Paper, Settings, Source, Stage, State};
use crate::{Cancel, Trouble};
use std::time::{Duration, Instant};

/// Sizes are told in 300ths of an inch.
const PER_INCH: f32 = 300.;

/// The number on offer that is nearest to the one asked for; the higher one when two are as near.
pub(crate) fn nearest(offer: &[u32], dpi: u32) -> Option<u32> {
    let far = |d: u32| (d.max(1) as f32 / dpi.max(1) as f32).ln().abs();
    offer.iter().copied().min_by(|a, b| far(*a).total_cmp(&far(*b)).then(b.cmp(a)))
}

/// What one way of scanning offers, in the scanner's own terms.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Bed {
    pub min: (u32, u32),
    pub max: (u32, u32),
    pub modes: Vec<String>,
    pub dpi: Vec<u32>,
    pub formats: Vec<String>,
    /// It wants the format said a second time, in the newer way.
    pub ext: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Caps {
    pub name: String,
    pub version: String,
    /// Its own unmistakable name.
    pub id: String,
    pub glass: Option<Bed>,
    pub feeder: Option<Bed>,
    pub both: Option<Bed>,
    /// Narrow paper lies in the middle of the feeder.
    pub centred: bool,
}

impl Bed {
    fn read(n: &Node, shared: &[&Node]) -> Bed {
        let mut profiles = n.every("SettingProfile");
        if profiles.iter().all(|p| p.kids.is_empty()) {
            // Some list the profiles once and only point to them.
            profiles = shared.to_vec();
        }
        let mut b = Bed {
            min: (n.number("MinWidth").unwrap_or(1), n.number("MinHeight").unwrap_or(1)),
            max: (n.number("MaxWidth").unwrap_or(2550), n.number("MaxHeight").unwrap_or(3508)),
            ..Default::default()
        };
        for p in &profiles {
            for m in p.every("ColorMode") {
                push(&mut b.modes, m.text.trim().to_string());
            }
            for (tag, ext) in [("DocumentFormat", false), ("DocumentFormatExt", true)] {
                for f in p.every(tag) {
                    push(&mut b.formats, f.text.trim().to_ascii_lowercase());
                    b.ext |= ext;
                }
            }
            for r in p.every("DiscreteResolution") {
                if let (Some(x), Some(y)) = (r.number("XResolution"), r.number("YResolution"))
                    && x == y
                    && x > 0
                {
                    push(&mut b.dpi, x);
                }
            }
            if let Some(r) = p.find("XResolutionRange") {
                let (lo, hi) = (r.number("Min").unwrap_or(75), r.number("Max").unwrap_or(300));
                let step = r.number("Step").unwrap_or(1).max(1);
                for d in [lo, 75, 100, 150, 200, 240, 300, 400, 600, 1200, hi] {
                    if (lo..=hi).contains(&d) && (d - lo).is_multiple_of(step) {
                        push(&mut b.dpi, d);
                    }
                }
            }
        }
        b.dpi.sort_unstable();
        if b.dpi.is_empty() {
            b.dpi = vec![300];
        }
        if b.max.0 == 0 || b.max.1 == 0 {
            b.max = (2550, 3508);
        }
        b
    }
    fn limits(&self) -> Limits {
        let mm = |v: u32| (v as f32 / PER_INCH * 25.4 * 10.).round() / 10.;
        let mut colours = vec![];
        if self.modes.iter().any(|m| m.starts_with("RGB")) || self.modes.is_empty() {
            colours.push(Colour::Colour);
        }
        if self.modes.iter().any(|m| m.starts_with("Gray")) || colours.is_empty() {
            colours.push(Colour::Grey);
        }
        Limits { width_mm: mm(self.max.0), height_mm: mm(self.max.1), colours, dpi: self.dpi.clone() }
    }
    /// The resolution on offer that is nearest to the one asked for.
    fn nearest(&self, dpi: u32) -> u32 {
        nearest(&self.dpi, dpi).unwrap_or(300)
    }
    fn mode(&self, c: Colour) -> &str {
        let want: &[&str] = if c == Colour::Colour { &["RGB24", "RGB48", "Grayscale8"] } else { &["Grayscale8", "Grayscale16", "RGB24"] };
        want.iter().find(|w| self.modes.iter().any(|m| m == *w)).copied().unwrap_or(if c == Colour::Colour { "RGB24" } else { "Grayscale8" })
    }
}

fn push<T: PartialEq>(v: &mut Vec<T>, x: T) {
    if !v.contains(&x) {
        v.push(x);
    }
}

impl Caps {
    pub fn read(bytes: &[u8]) -> Result<Caps, Trouble> {
        let root = Node::read(bytes).filter(|r| r.find("ScannerCapabilities").is_some()).ok_or(Trouble::NotAScanner)?;
        let text = |n: &str| root.get(n).unwrap_or("").trim().to_string();
        let shared: Vec<&Node> = root.every("SettingProfile").into_iter().filter(|p| !p.kids.is_empty()).collect();
        let bed = |names: &[&str]| names.iter().find_map(|n| root.find(n)).map(|n| Bed::read(n, &shared));
        let mut name = text("MakeAndModel");
        let maker = text("Manufacturer");
        if !maker.is_empty() && !name.to_lowercase().starts_with(&maker.to_lowercase()) {
            name = format!("{maker} {name}");
        }
        let id = [text("UUID"), text("SerialNumber")].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
        Ok(Caps {
            name,
            version: text("Version"),
            id: tidy_id(&id),
            glass: bed(&["PlatenInputCaps"]),
            feeder: bed(&["AdfSimplexInputCaps"]).or_else(|| root.find("Adf").filter(|a| a.find("MaxWidth").is_some()).map(|n| Bed::read(n, &shared))),
            both: bed(&["AdfDuplexInputCaps"]),
            centred: root.get("XImagePosition").is_some_and(|x| x.trim() == "Center"),
        })
    }
    pub fn abilities(&self) -> Abilities {
        let l = |b: &Option<Bed>| b.as_ref().map(Bed::limits);
        Abilities { name: self.name.clone(), glass: l(&self.glass), feeder: l(&self.feeder), both_sides: l(&self.both) }
    }
}

/// The same identity whatever way it is written.
pub(crate) fn tidy_id(s: &str) -> String {
    s.trim().trim_start_matches("urn:").trim_start_matches("uuid:").to_ascii_lowercase()
}

/// What the scanner says about itself at this moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Status {
    state: String,
    reasons: Vec<String>,
    feeder: String,
    jobs: Vec<Job>,
}
#[derive(Clone, Debug, Default, PartialEq)]
struct Job {
    uri: String,
    state: String,
    /// Pages it has scanned.
    done: u32,
    reasons: Vec<String>,
}

impl Status {
    pub fn read(bytes: &[u8]) -> Result<Status, Trouble> {
        let root = Node::read(bytes).ok_or_else(|| Trouble::Strange("status".into()))?;
        let s = root.find("ScannerStatus").ok_or_else(|| Trouble::Strange("status".into()))?;
        let words = |n: &Node, tag: &str| -> Vec<String> { n.every(tag).iter().map(|r| r.text.trim().to_string()).collect() };
        // Only its own reasons, not those of its jobs.
        let own = s.kids.iter().filter(|k| k.name != "Jobs").flat_map(|k| if k.name == "StateReasons" { words(k, "StateReason") } else { vec![] });
        Ok(Status {
            state: s.kids.iter().find(|k| k.name == "State").map(|k| k.text.trim().to_string()).unwrap_or_default(),
            reasons: own.collect(),
            feeder: s.get("AdfState").unwrap_or("").trim().to_string(),
            jobs: s
                .every("JobInfo")
                .iter()
                .map(|j| Job {
                    uri: j.get("JobUri").unwrap_or("").trim().to_string(),
                    state: j.get("JobState").unwrap_or("").trim().to_string(),
                    done: j.number("ImagesCompleted").unwrap_or(0),
                    reasons: words(j, "JobStateReason"),
                })
                .collect(),
        })
    }
    fn busy(&self) -> bool {
        matches!(self.state.as_str(), "Processing" | "Testing") || self.reasons.iter().any(|r| r.contains("Warming") || r.contains("Calibrating"))
    }
    /// What is wrong with the feeder.
    fn feeder_trouble(&self) -> Option<Trouble> {
        let f = self.feeder.as_str();
        Some(match f {
            _ if f.contains("Jam") || f.contains("TrayFailed") => Trouble::PaperJam,
            _ if f.contains("Multipick") => Trouble::TwoSheets,
            _ if f.contains("Open") => Trouble::LidOpen,
            _ => return None,
        })
    }
    fn trouble(&self) -> Option<Trouble> {
        let has = |w: &str| self.reasons.iter().any(|r| r.contains(w));
        if has("Jam") {
            Some(Trouble::PaperJam)
        } else if has("Cover") || has("Interlock") || has("Door") {
            Some(Trouble::LidOpen)
        } else if has("MultipleFeed") {
            Some(Trouble::TwoSheets)
        } else if matches!(self.state.as_str(), "Down" | "Stopped") && !self.busy() {
            Some(self.feeder_trouble().unwrap_or(Trouble::OutOfOrder))
        } else {
            None
        }
    }
    fn paper(&self) -> Feeder {
        match self.feeder.as_str() {
            "" => Feeder::Unknown,
            f if f.contains("Empty") => Feeder::Empty,
            f if f.contains("Loaded") || f.contains("Processing") => Feeder::Loaded,
            _ => Feeder::Unknown,
        }
    }
    pub fn state(&self) -> State {
        let trouble = self.feeder_trouble().or_else(|| self.trouble());
        State { ready: trouble.is_none() && !self.busy(), feeder: self.paper(), trouble }
    }
    fn job(&self, path: &str) -> Option<&Job> {
        let tail = |s: &str| s.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
        self.jobs.iter().find(|j| !j.uri.is_empty() && tail(&j.uri) == tail(path))
    }
}

/// Looks for a scanner that has moved to another address.
pub(crate) type FindAgain = Box<dyn FnMut(&Cancel) -> Option<Site>>;

pub(crate) struct Escl {
    http: Client,
    root: String,
    pub again: Option<FindAgain>,
}

/// How long to wait for a scanner that is busy with somebody else.
const WAIT_BUSY: Duration = Duration::from_secs(45);
/// How long to wait for one that is asleep.
const WAIT_ASLEEP: Duration = Duration::from_secs(60);
/// The longest silence while a page is being scanned. Slow ones need over a minute for a fine page.
const WAIT_PAGE: Duration = Duration::from_secs(150);

impl Escl {
    pub fn new(site: Site, path: &str, cancel: &Cancel) -> Self {
        let p = path.trim().trim_matches('/');
        let root = if p.is_empty() { "/eSCL".into() } else { format!("/{p}") };
        Self { http: Client::new(site, cancel, Duration::from_secs(20)), root, again: None }
    }

    /// Nobody answers at the address we know. Look whether the scanner is somewhere else now.
    pub fn look_again(&mut self) -> bool {
        let Some(mut f) = self.again.take() else { return false };
        match f(&self.http.cancel) {
            Some(s) if s != self.http.site => {
                self.http.site = s;
                true
            }
            _ => false,
        }
    }

    pub fn site(&self) -> &Site {
        &self.http.site
    }

    /// Fetch a page of the scanner's, following it when it has moved.
    fn page(&mut self, name: &str) -> Result<Vec<u8>, Trouble> {
        for _ in 0..4 {
            let path = format!("{}/{name}", self.root);
            let (h, body) = self.http.fetch("GET", &path, None)?;
            match h.status {
                200 => return Ok(body),
                301 | 302 | 307 | 308 => {
                    let to = h.get("location").unwrap_or("").to_string();
                    self.moved(&to, name)?;
                }
                401 | 403 => return Err(Trouble::Password),
                404 | 410 => return Err(Trouble::NotAScanner),
                503 => {
                    self.http.cancel.sleep(h.retry_after().unwrap_or(Duration::from_millis(700)).min(Duration::from_secs(3)))?;
                }
                s => return Err(Trouble::Refused(s.to_string())),
            }
        }
        Err(Trouble::Busy)
    }

    /// Follow the scanner to another address of its own, usually the encrypted one.
    fn moved(&mut self, to: &str, name: &str) -> Result<(), Trouble> {
        let strange = || Trouble::Strange(format!("moved to {to}"));
        let path = if let Some((scheme, rest)) = to.split_once("://") {
            let (place, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
            self.http.site.secure = scheme.eq_ignore_ascii_case("https");
            let port = if place.ends_with(']') { None } else { place.rsplit_once(':').and_then(|p| p.1.parse().ok()) };
            self.http.site.port = port.unwrap_or(if self.http.site.secure { 443 } else { 80 });
            path.to_string()
        } else if to.starts_with('/') {
            to.to_string()
        } else {
            return Err(strange());
        };
        self.root = path.strip_suffix(name).unwrap_or(&path).trim_end_matches('/').to_string();
        if self.root.is_empty() { Err(Trouble::NotAScanner) } else { Ok(()) }
    }

    pub fn caps(&mut self) -> Result<Caps, Trouble> {
        Caps::read(&self.page("ScannerCapabilities")?)
    }
    pub fn status(&mut self) -> Result<Status, Trouble> {
        Status::read(&self.page("ScannerStatus")?)
    }

    /// Ask how it is until it is ready, awake and free.
    pub fn ready(&mut self, on: &mut dyn FnMut(Event)) -> Result<Status, Trouble> {
        let start = Instant::now();
        let (mut stage, mut odd) = (Stage::Connecting, 0);
        on(Event::Stage(stage));
        let mut show = |s: Stage, on: &mut dyn FnMut(Event)| {
            if s != stage {
                stage = s;
                on(Event::Stage(s));
            }
        };
        loop {
            match self.status() {
                Ok(s) if s.busy() => {
                    if start.elapsed() > WAIT_BUSY {
                        return Err(Trouble::Busy);
                    }
                    show(Stage::Waiting, on);
                }
                Ok(s) => return Ok(s),
                Err(Trouble::OutOfReach) if self.look_again() => continue,
                Err(t @ (Trouble::OutOfReach | Trouble::Asleep | Trouble::Dropped | Trouble::Busy)) => {
                    // Sleeping scanners refuse or ignore the first calls. One that nobody hears for this
                    // long is switched off.
                    let limit = if t == Trouble::OutOfReach { Duration::from_secs(25) } else { WAIT_ASLEEP };
                    if start.elapsed() > limit {
                        return Err(t);
                    }
                    if start.elapsed() > Duration::from_secs(2) {
                        show(Stage::Waking, on);
                    }
                }
                // Some have no status page, or a broken one. Scanning may work all the same.
                Err(Trouble::Strange(_) | Trouble::NotAScanner | Trouble::Refused(_)) if odd >= 1 => return Ok(Status::default()),
                Err(Trouble::Strange(_) | Trouble::NotAScanner | Trouble::Refused(_)) => odd += 1,
                Err(t) => return Err(t),
            }
            self.http.cancel.sleep(Duration::from_millis(500))?;
        }
    }

    /// Do the whole job, on a scanner that is ready. Returns the number of pages.
    pub fn scan(&mut self, caps: &Caps, now: &Status, want: &Settings, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
        let source = match want.source {
            Source::Auto if caps.feeder.is_some() && now.feeder_trouble().is_some() && caps.glass.is_none() => Source::Feeder,
            Source::Auto if caps.feeder.is_some() && (now.paper() == Feeder::Loaded || caps.glass.is_none()) => Source::Feeder,
            Source::Auto => Source::Glass,
            s => s,
        };
        let both = source == Source::Feeder && want.both_sides && caps.both.is_some();
        let bed = match source {
            Source::Feeder if both => caps.both.as_ref(),
            Source::Feeder => caps.feeder.as_ref(),
            _ => caps.glass.as_ref(),
        };
        let bed = bed.ok_or_else(|| {
            Trouble::NotOffered(if source == Source::Feeder { "it has no feeder".into() } else { "it has no glass".into() })
        })?;
        if source == Source::Feeder {
            if let Some(t) = now.feeder_trouble() {
                return Err(t);
            }
            if now.paper() == Feeder::Empty {
                return Err(Trouble::FeederEmpty);
            }
        }
        if let Some(t) = now.trouble() {
            return Err(t);
        }
        let order = Order::new(caps, bed, source, both, want);
        // A page from the glass can simply be scanned again when the connection breaks.
        let mut again = if source == Source::Glass { 2 } else { 0 };
        loop {
            let job = self.start(&order, source)?;
            let r = self.pages(&job, &order, source, both, on);
            match r {
                Err(Trouble::Dropped | Trouble::Strange(_) | Trouble::NotAPicture(_)) if again > 0 => {
                    again -= 1;
                    self.drop_job(&job, false);
                    self.http.cancel.sleep(Duration::from_millis(400))?;
                    self.ready(on)?;
                }
                Err(t) => {
                    self.drop_job(&job, t == Trouble::Cancelled);
                    return Err(t);
                }
                Ok(n) => return Ok(n),
            }
        }
    }

    /// Place the order. Returns the path of the new job.
    fn start(&mut self, order: &Order, source: Source) -> Result<String, Trouble> {
        let path = format!("{}/ScanJobs", self.root);
        let start = Instant::now();
        let mut way = 0;
        loop {
            let (h, _) = self.http.fetch("POST", &path, Some(&order.text(way)))?;
            match h.status {
                200..=299 => {
                    if let Some(l) = h.get("location").filter(|l| !l.is_empty()) {
                        return Ok(self.job_path(l));
                    }
                    // It forgot to say where. The newest job is the first one listed.
                    let jobs = self.status()?.jobs;
                    let j = jobs.iter().find(|j| matches!(j.state.as_str(), "Processing" | "Pending")).or(jobs.first());
                    return j.map(|j| self.job_path(&j.uri)).ok_or_else(|| Trouble::Strange("no job".into()));
                }
                301 | 302 | 307 | 308 => {
                    let to = h.get("location").unwrap_or("").to_string();
                    self.moved(&to, "ScanJobs")?;
                    return self.start(order, source);
                }
                401 | 403 => return Err(Trouble::Password),
                503 => {
                    if start.elapsed() > WAIT_BUSY {
                        return Err(Trouble::Busy);
                    }
                    self.http.cancel.sleep(h.retry_after().unwrap_or(Duration::from_secs(1)))?;
                }
                s => {
                    // Is it the paper, the lid, or did it not like the wording?
                    if let Ok(now) = self.status() {
                        if source == Source::Feeder {
                            if let Some(t) = now.feeder_trouble() {
                                return Err(t);
                            }
                            if now.paper() == Feeder::Empty {
                                return Err(Trouble::FeederEmpty);
                            }
                        }
                        if let Some(t) = now.trouble() {
                            return Err(t);
                        }
                        if now.busy() && start.elapsed() < WAIT_BUSY {
                            self.http.cancel.sleep(Duration::from_secs(1))?;
                            continue;
                        }
                    }
                    way += 1;
                    if way >= Order::WAYS {
                        return Err(Trouble::Refused(s.to_string()));
                    }
                }
            }
        }
    }

    /// The job's path from what the scanner said, which may hold a wrong host, or none.
    fn job_path(&self, l: &str) -> String {
        let p = match l.split_once("://") {
            Some((_, rest)) => rest.find('/').map_or("", |i| &rest[i..]),
            None => l,
        };
        let p = p.trim_end_matches('/');
        if p.starts_with('/') { p.into() } else { format!("{}/{}", self.root, p.trim_start_matches("eSCL/")) }
    }

    fn pages(&mut self, job: &str, order: &Order, source: Source, both: bool, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
        let path = format!("{job}/NextDocument");
        let mut n = 0;
        let mut quiet = Instant::now();
        let (mut empty, mut lost, mut missing, mut broke, mut told) = (0, 0, 0, false, 0);
        // A page of which only a part arrived, and its file so far.
        let mut cut: Option<(Option<Came>, Vec<u8>)> = None;
        let mut give = |c: Came, on: &mut dyn FnMut(Event)| {
            n += 1;
            let back = both && n % 2 == 0;
            on(Event::Page(Page { number: n, source, back, whole: c.whole, picture: order.sized(c.picture), jpeg: c.jpeg }));
            n
        };
        let mut got = 0;
        let old = std::mem::replace(&mut self.http.patience, WAIT_PAGE);
        let r = loop {
            if told != got + 1 {
                told = got + 1;
                on(Event::Stage(Stage::Scanning(told)));
            }
            let mut page = Incoming::new(order.dpi as f32, order.longest());
            let (mut kind, mut shown) = (String::new(), Instant::now());
            let r = self.http.call("GET", &path, None, &mut |h: &Head, b| {
                if h.status != 200 {
                    return;
                }
                if page.len() == 0 {
                    kind = h.get("content-type").unwrap_or("").to_ascii_lowercase();
                }
                page.push(b);
                if shown.elapsed() > Duration::from_millis(200) {
                    shown = Instant::now();
                    if let Some((p, rows)) = page.partly() {
                        on(Event::Partly(p, rows));
                    }
                }
            });
            match r {
                Ok(h) if h.status == 200 && page.len() > 0 => {
                    if let Some((half, begin)) = cut.take()
                        && !page.starts_with(&begin)
                    {
                        // The scanner went on with the next page.
                        match half {
                            Some(c) => got = give(c, on),
                            None => missing += 1,
                        }
                    }
                    let file = page.copy();
                    match take(page, &kind) {
                        Ok(c) if c.whole => {
                            got = give(c, on);
                            (quiet, empty, lost) = (Instant::now(), 0, 0);
                            if source == Source::Glass {
                                break Ok(());
                            }
                        }
                        Err(t) if source == Source::Glass => break Err(t),
                        _ if source == Source::Glass => break Err(Trouble::Dropped),
                        half => {
                            // Some scanners offer such a page again, others go on with the next one.
                            cut = Some((half.ok(), file));
                            (broke, quiet) = (true, Instant::now());
                            lost += 1;
                            if lost > 3 {
                                break Err(Trouble::Dropped);
                            }
                            if let Err(t) = self.http.cancel.sleep(Duration::from_millis(300)) {
                                break Err(t);
                            }
                        }
                    }
                }
                Ok(h) => match h.status {
                    // No more pages.
                    404 | 410 | 204 => break Ok(()),
                    200 if empty >= 2 => break Ok(()),
                    401 | 403 => break Err(Trouble::Password),
                    s => {
                        // Not ready, or in trouble. Its status page knows more.
                        empty += u32::from(s == 200);
                        let now = self.status().unwrap_or_default();
                        if source == Source::Feeder
                            && let Some(t) = now.feeder_trouble()
                        {
                            break Err(t);
                        }
                        if let Some(t) = now.trouble() {
                            break Err(t);
                        }
                        if now.job(job).is_some_and(|j| matches!(j.state.as_str(), "Completed" | "Canceled" | "Aborted")) {
                            break Ok(());
                        }
                        if s != 503 && s != 200 {
                            empty += 1;
                            if empty > 3 {
                                break if got > 0 { Ok(()) } else { Err(Trouble::Refused(s.to_string())) };
                            }
                        }
                        if quiet.elapsed() > WAIT_PAGE {
                            break Err(Trouble::Asleep);
                        }
                        if let Err(t) = self.http.cancel.sleep(h.retry_after().unwrap_or(Duration::from_millis(400))) {
                            break Err(t);
                        }
                    }
                },
                // The connection broke before anything came. Ask again where that cannot do harm.
                Err(Trouble::Dropped | Trouble::OutOfReach) if source == Source::Feeder && lost < 3 => {
                    lost += 1;
                    broke = true;
                    if let Err(t) = self.http.cancel.sleep(Duration::from_millis(300 * lost)) {
                        break Err(t);
                    }
                }
                Err(t) => break Err(t),
            }
        };
        self.http.patience = old;
        match cut {
            Some((Some(c), _)) => got = give(c, on),
            Some((None, _)) => missing += 1,
            None => {}
        }
        r?;
        on(Event::Stage(Stage::Finishing));
        self.after(job, &path, source, got, missing, broke)
    }

    /// Learn why the pages ended, and leave the scanner free for the next job.
    fn after(&mut self, job: &str, path: &str, source: Source, n: u32, mut missing: u32, broke: bool) -> Result<u32, Trouble> {
        self.http.patience = Duration::from_secs(4);
        if source == Source::Glass {
            // Asking once more tells it that we are done; only then do some of them become free. If it
            // does not understand, end the job.
            if n > 0 && !matches!(self.http.fetch("GET", path, None), Ok((h, _)) if matches!(h.status, 404 | 410)) {
                self.drop_job(job, false);
            }
        }
        let now = self.status().unwrap_or_default();
        self.http.patience = Duration::from_secs(20);
        if source == Source::Feeder
            && let Some(t) = now.feeder_trouble()
        {
            return Err(t);
        }
        if broke {
            // Has it scanned more than what came here?
            missing = missing.max(now.job(job).map_or(0, |j| j.done).saturating_sub(n));
        }
        if missing > 0 {
            return Err(Trouble::Missing(missing));
        }
        if n > 0 {
            let stopped = now.job(job).is_some_and(|j| j.state == "Aborted" || j.reasons.iter().any(|r| r.contains("Abort")));
            return if stopped && now.paper() == Feeder::Loaded { Err(now.trouble().unwrap_or(Trouble::Refused("it stopped early".into()))) } else { Ok(n) };
        }
        Err(match now.trouble() {
            Some(t) => t,
            None if source == Source::Feeder && now.paper() != Feeder::Loaded => Trouble::FeederEmpty,
            None => Trouble::Refused("no page came".into()),
        })
    }

    /// End a job on the scanner. After a cancel this happens in the background, so that nobody waits.
    fn drop_job(&self, job: &str, cancelled: bool) {
        let (site, job) = (self.http.site.clone(), job.to_string());
        let go = move || {
            let _ = Client::new(site, &Cancel::new(), Duration::from_secs(5)).fetch("DELETE", &job, None);
        };
        if cancelled {
            std::thread::spawn(go);
        } else {
            go();
        }
    }
}

/// A page as it came.
struct Came {
    picture: crate::Picture,
    jpeg: Option<Vec<u8>>,
    whole: bool,
}

/// Make a picture from what was sent.
fn take(page: Incoming, kind: &str) -> Result<Came, Trouble> {
    if kind.contains("pdf") || page.starts_with(b"%PDF") {
        // One that only makes PDF files: the page is a JPEG inside.
        let (file, dpi) = page.into_file();
        let jpeg = jpeg_in(&file).ok_or_else(|| Trouble::NotAPicture("a PDF without a picture".into()))?;
        let mut p = Incoming::new(dpi, f32::INFINITY);
        p.push(jpeg);
        let (picture, f, whole) = p.finish()?;
        return Ok(Came { picture, jpeg: whole.then_some(f), whole });
    }
    if page.starts_with(b"\x89PNG") {
        let (file, dpi) = page.into_file();
        let mut picture = crate::picture::from_png(&file)?;
        picture.dpi = dpi;
        return Ok(Came { picture, jpeg: None, whole: true });
    }
    let (picture, f, whole) = page.finish()?;
    Ok(Came { picture, jpeg: whole.then_some(f), whole })
}

fn jpeg_in(pdf: &[u8]) -> Option<&[u8]> {
    let at = pdf.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF])?;
    let end = pdf[at..].windows(9).position(|w| w == b"endstream").map_or(pdf.len(), |e| at + e);
    Some(&pdf[at..end])
}

/// What the scanner is asked for.
struct Order {
    version: String,
    region: (u32, u32, u32, u32),
    max: (u32, u32),
    source: &'static str,
    /// `None` for the glass, where the question does not come up.
    both: Option<bool>,
    mode: String,
    pub dpi: u32,
    format: String,
    ext: bool,
}

impl Order {
    /// How many wordings to try before believing a no.
    const WAYS: u32 = 4;

    fn new(caps: &Caps, bed: &Bed, source: Source, both: bool, want: &Settings) -> Self {
        let units = |mm: f32| (mm / 25.4 * PER_INCH).round().max(1.) as u32;
        let (mut w, mut h) = match want.paper {
            Paper::Size(w, h) => (units(w), units(h)),
            Paper::Whole => bed.max,
        };
        if want.paper == Paper::Whole && source == Source::Feeder {
            // Some feeders take metres of paper and would send metres of nothing.
            h = h.min((w as f32 * 1.7) as u32).max(h.min(4200));
        }
        w = w.clamp(bed.min.0.min(bed.max.0), bed.max.0);
        h = h.clamp(bed.min.1.min(bed.max.1), bed.max.1);
        let x = if source == Source::Feeder && caps.centred { (bed.max.0 - w) / 2 } else { 0 };
        let format = ["image/jpeg", "application/pdf", "image/png"].iter().find(|f| bed.formats.iter().any(|b| b == *f)).unwrap_or(&"image/jpeg");
        Order {
            version: if caps.version.is_empty() { "2.0".into() } else { caps.version.clone() },
            region: (x, 0, w, h),
            max: bed.max,
            source: if source == Source::Feeder { "Feeder" } else { "Platen" },
            both: (source == Source::Feeder && caps.both.is_some()).then_some(both),
            mode: bed.mode(want.colour).into(),
            dpi: bed.nearest(want.dpi),
            format: format.to_string(),
            ext: bed.ext,
        }
    }

    /// The order in the scanner's language. The first way says everything; the others leave out what
    /// some scanners stumble over.
    fn text(&self, way: u32) -> String {
        let version = if way == 0 { self.version.as_str() } else { "2.0" };
        let (x, y, w, h) = if way == 3 { (0, 0, self.max.0, self.max.1) } else { self.region };
        let mut s = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<scan:ScanSettings xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\" xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\">\
             <pwg:Version>{}</pwg:Version>\
             <pwg:ScanRegions><pwg:ScanRegion>\
             <pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits>\
             <pwg:XOffset>{x}</pwg:XOffset><pwg:YOffset>{y}</pwg:YOffset><pwg:Width>{w}</pwg:Width><pwg:Height>{h}</pwg:Height>\
             </pwg:ScanRegion></pwg:ScanRegions>\
             <pwg:InputSource>{}</pwg:InputSource>",
            safe(version),
            self.source
        );
        if let Some(b) = self.both {
            s += &format!("<scan:Duplex>{b}</scan:Duplex>");
        }
        s += &format!("<scan:ColorMode>{}</scan:ColorMode>", safe(&self.mode));
        if way != 2 {
            s += &format!("<pwg:DocumentFormat>{}</pwg:DocumentFormat>", safe(&self.format));
        }
        if self.ext && way != 1 || way == 2 {
            s += &format!("<scan:DocumentFormatExt>{}</scan:DocumentFormatExt>", safe(&self.format));
        }
        s += &format!("<scan:XResolution>{0}</scan:XResolution><scan:YResolution>{0}</scan:YResolution></scan:ScanSettings>", self.dpi);
        s
    }

    /// How long a page of this order can be, as a multiple of its width.
    fn longest(&self) -> f32 {
        self.max.1.max(self.region.3) as f32 / self.region.2.max(1) as f32 * 1.1
    }

    /// Some scanners send another resolution than the one they were asked for. The width tells.
    fn sized(&self, mut p: crate::Picture) -> crate::Picture {
        let inches = self.region.2 as f32 / PER_INCH;
        let real = p.width as f32 / inches;
        let off = (real / self.dpi as f32 - 1.).abs();
        p.dpi = if off < 0.04 || real < 30. {
            self.dpi as f32
        } else {
            [75., 100., 150., 200., 240., 300., 400., 600., 1200.].into_iter().find(|d| (real / d - 1.).abs() < 0.03).unwrap_or(real.round())
        };
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANON: &[u8] = include_bytes!("../../tests/data/canon-g3020-capabilities.xml");

    #[test]
    fn reads_a_real_canon() {
        let c = Caps::read(CANON).unwrap();
        assert_eq!(c.name, "Canon G3020 series");
        assert_eq!(c.version, "2.63");
        assert!(c.feeder.is_none() && c.both.is_none());
        let g = c.abilities().glass.unwrap();
        assert_eq!(g.dpi, [75, 100, 150, 200, 300, 600]);
        assert_eq!((g.width_mm, g.height_mm), (215.9, 297.));
        assert_eq!(g.colours, [Colour::Colour, Colour::Grey]);
    }

    #[test]
    fn status_in_all_its_moods() {
        let s = |x: &str| {
            Status::read(format!("<scan:ScannerStatus><pwg:Version>2.6</pwg:Version>{x}</scan:ScannerStatus>").as_bytes()).unwrap().state()
        };
        assert!(s("<pwg:State>Idle</pwg:State>").ready);
        assert!(!s("<pwg:State>Processing</pwg:State>").ready);
        assert_eq!(s("<pwg:State>Idle</pwg:State><scan:AdfState>ScannerAdfLoaded</scan:AdfState>").feeder, Feeder::Loaded);
        assert_eq!(s("<pwg:State>Idle</pwg:State><scan:AdfState>ScannerAdfEmpty</scan:AdfState>").feeder, Feeder::Empty);
        assert_eq!(s("<pwg:State>Stopped</pwg:State><scan:AdfState>ScannerAdfJam</scan:AdfState>").trouble, Some(Trouble::PaperJam));
        assert_eq!(s("<pwg:State>Stopped</pwg:State><scan:AdfState>ScannerAdfHatchOpen</scan:AdfState>").trouble, Some(Trouble::LidOpen));
        assert_eq!(s("<pwg:State>Idle</pwg:State><scan:AdfState>ScannerAdfMultipickDetected</scan:AdfState>").trouble, Some(Trouble::TwoSheets));
        let cover = "<pwg:State>Stopped</pwg:State><pwg:StateReasons><pwg:StateReason>CoverOpen</pwg:StateReason></pwg:StateReasons>";
        assert_eq!(s(cover).trouble, Some(Trouble::LidOpen));
        assert_eq!(s("<pwg:State>Down</pwg:State>").trouble, Some(Trouble::OutOfOrder));
        // An old job that went wrong says nothing about now.
        let old = "<pwg:State>Idle</pwg:State><scan:Jobs><scan:JobInfo><pwg:JobState>Aborted</pwg:JobState><pwg:JobStateReasons>\
                   <pwg:JobStateReason>MediaJam</pwg:JobStateReason></pwg:JobStateReasons></scan:JobInfo></scan:Jobs>";
        assert_eq!(s(old).trouble, None);
    }

    #[test]
    fn nearest_resolution() {
        let b = Bed { dpi: vec![75, 200, 400, 600], ..Default::default() };
        assert_eq!(b.nearest(300), 400);
        assert_eq!(b.nearest(150), 200);
        assert_eq!(b.nearest(1200), 600);
        assert_eq!(b.nearest(75), 75);
    }
}
