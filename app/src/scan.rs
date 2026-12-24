//! Scanning paper into a new document or into the open one. No account, and nothing leaves this computer.
//! The scan engine finds the scanners, scans and cleans up; this is its window.

use crate::app::{App, Shared};
use crate::dialogs::{Dialog, buttons, problem};
use crate::kit;
use crate::platform::{self, Ask, Picked};
use crate::tab::Touch;
use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};
use papermoth_core::images::{self, Pixels};
use papermoth_core::render::Tile;
use papermoth_core::{Doc, Id};
use scan_engine::{Abilities, Cancel, CleanUp, Colour, Corners, Crop, Event, Finder, Found, Look, Paper, Picture, Reading, Scanner, Settings, Slot, Source, Trouble, Turn};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Set {
    /// The one used last, ready at once the next time.
    scanner: Option<Scanner>,
    /// Those whose address was typed in.
    typed: Vec<Scanner>,
    from: Source,
    /// 0 one side, 1 both, 2 both by turning the pile over.
    sides: u8,
    look: Look,
    dpi: u32,
    paper: u8,
    clean: bool,
    several: bool,
    words: bool,
    leave_blank: bool,
    split: bool,
}
impl Default for Set {
    fn default() -> Self {
        Self {
            scanner: None,
            typed: vec![],
            from: Source::Auto,
            sides: 0,
            look: Look::Auto,
            dpi: 300,
            paper: 0,
            clean: true,
            several: false,
            words: true,
            leave_blank: true,
            split: false,
        }
    }
}
const FILE: &str = "scan.json";
const LOOKS: [(Look, &str); 5] = [(Look::Auto, "Automatic"), (Look::Colour, "Color"), (Look::Grey, "Shades of gray"), (Look::BlackWhite, "Black and white"), (Look::Photo, "Photo, colors untouched")];
const PAPERS: [(&str, Paper); 5] = [("Find the edges", Paper::Whole), ("A4", Paper::A4), ("Letter", Paper::LETTER), ("A5", Paper::A5), ("Legal", Paper::LEGAL)];

/// A page as the scanner sent it. Kept packed, since an open pile would need gigabytes.
struct Raw {
    file: Vec<u8>,
    dpi: f32,
}
impl Raw {
    fn new(p: &Picture, file: Option<Vec<u8>>) -> Self {
        Self { file: file.unwrap_or_else(|| p.to_jpeg(93)), dpi: p.dpi }
    }
    fn open(&self) -> Option<Picture> {
        let mut p = Picture::open(&self.file).ok()?;
        p.dpi = self.dpi;
        Some(p)
    }
}

/// A page ready for the document.
#[derive(Clone)]
struct Made {
    /// A photo file, or rows of black and white.
    file: Arc<Vec<u8>>,
    two: bool,
    w: u32,
    h: u32,
    dpi: f32,
    blank: bool,
    turned: u8,
    corners: Corners,
    small: Arc<Pixels>,
}

struct Sheet {
    n: u64,
    raw: Arc<Raw>,
    how: CleanUp,
    made: Made,
    /// The scanner sent all of it.
    whole: bool,
    on: bool,
    busy: bool,
    reading: Option<Arc<Reading>>,
    tex: Option<TextureHandle>,
}

enum Msg {
    Stage(String),
    Partly(Pixels),
    Sheet(Box<Sheet>),
    Again(u64, Made),
    Reading(u64, Reading),
    Over(Result<u32, Trouble>),
    Able(String, Abilities),
    Typed(Result<Scanner, Trouble>),
    Found(Found),
    Bad(String),
}
enum Work {
    Page { p: Picture, file: Option<Vec<u8>>, whole: bool, several: bool, how: CleanUp },
    File(Picked, CleanUp),
    Again(u64, Arc<Raw>, CleanUp),
    Over(Result<u32, Trouble>),
}

/// Where the threads put what they have.
#[derive(Clone)]
struct Out {
    box_: Arc<Mutex<Vec<Msg>>>,
    ctx: egui::Context,
}
impl Out {
    fn put(&self, m: Msg) {
        self.box_.lock().unwrap_or_else(|e| e.into_inner()).push(m);
        self.ctx.request_repaint();
    }
}

fn pixels(p: &Picture) -> Pixels {
    Pixels { w: p.width, h: p.height, n: p.channels(), data: p.pixels.clone() }
}
/// Small enough for the window.
fn small(p: &Picture, most: u32) -> Pixels {
    let k = (most as f32 / p.width.max(p.height).max(1) as f32).min(1.);
    images::shrink(&pixels(p), (p.width as f32 * k) as u32, (p.height as f32 * k) as u32)
}

fn make(p: &Picture, how: &CleanUp) -> Result<Made, Trouble> {
    let c = scan_engine::clean(p, how, &Cancel::new())?;
    let q = c.picture;
    let two = c.look == Look::BlackWhite && !q.colour;
    let file = if two { images::fax_lines(&pixels(&q)) } else { q.to_jpeg(if c.look == Look::Photo { 88 } else { 80 }) };
    Ok(Made { file: Arc::new(file), two, w: q.width, h: q.height, dpi: q.dpi, blank: c.blank, turned: c.turned, corners: c.corners, small: Arc::new(small(&q, 1100)) })
}

fn sheet(p: &Picture, file: Option<Vec<u8>>, whole: bool, how: CleanUp) -> Result<Sheet, Trouble> {
    let made = make(p, &how)?;
    Ok(Sheet { n: crate::service::fresh(), raw: Arc::new(Raw::new(p, file)), how, on: true, made, whole, busy: false, reading: None, tex: None })
}

/// One piece of work of the thread that cleans up.
fn tidy(w: Work, out: &Out, read: &dyn Fn(u64, &Made)) {
    let add = |p: &Picture, file: Option<Vec<u8>>, whole: bool, how: CleanUp| match sheet(p, file, whole, how) {
        Ok(s) => {
            let (n, made) = (s.n, s.made.clone());
            out.put(Msg::Sheet(Box::new(s)));
            read(n, &made);
        }
        Err(e) => out.put(Msg::Bad(e.to_string())),
    };
    match w {
        Work::Page { p, file, whole, several, how } => {
            let things = if several { scan_engine::things(&p, &Cancel::new()).unwrap_or_default() } else { vec![] };
            if things.len() > 1 {
                for c in things {
                    add(&p, file.clone(), whole, CleanUp { crop: Crop::Corners(c), ..how.clone() });
                }
            } else {
                add(&p, file, whole, how);
            }
        }
        Work::File(f, how) => {
            let p = f.read().map_err(|e| e.to_string()).and_then(|b| {
                // What the engine does not know, such as TIFF, the document side can open.
                Picture::open(&b).map_err(|e| e.to_string()).or_else(|e| {
                    let q = images::decode(&b).map_err(|_| e)?;
                    let q = if q.n == 4 { Pixels { n: 3, data: q.data.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect(), ..q } } else { q };
                    let dpi = (q.w.max(q.h) as f32 / 11.7).clamp(50., 1200.).round();
                    Ok(Picture { width: q.w, height: q.h, colour: q.n == 3, dpi, pixels: q.data })
                })
            });
            match p {
                Ok(p) => add(&p, None, true, how),
                Err(e) => out.put(Msg::Bad(format!("{}: {e}", f.name))),
            }
        }
        Work::Again(n, raw, how) => {
            let r = raw.open().ok_or(Trouble::NotAPicture(String::new())).and_then(|p| make(&p, &how));
            match r {
                Ok(m) => {
                    out.put(Msg::Again(n, m.clone()));
                    read(n, &m);
                }
                Err(e) => out.put(Msg::Bad(e.to_string())),
            }
        }
        Work::Over(r) => out.put(Msg::Over(r)),
    }
}

fn read_words(n: u64, m: &Made, langs: &[String], out: &Out, stop: &Cancel) {
    let p = if m.two { None } else { Picture::open(&m.file).ok() };
    // Black and white is read from the small picture's big brother: unpacking fax rows is what the engine cannot do.
    let p = p.or_else(|| {
        let mut d = Doc::blank();
        let id = d.add_fax(m.w, m.h, m.file.to_vec());
        let q = images::gray(&papermoth_core::render::Painter::new().image(&d, id)?);
        Some(Picture { width: q.w, height: q.h, colour: false, dpi: m.dpi, pixels: q.data })
    });
    let Some(mut p) = p else { return };
    p.dpi = m.dpi;
    if let Ok(r) = crate::ocr::read(&p, langs, stop) {
        out.put(Msg::Reading(n, r));
    }
}

#[derive(PartialEq)]
enum Wait {
    No,
    /// The fronts are here, from this page on; the pile has to be turned over.
    Backs(usize, usize),
}

/// Stops what is going on when it goes away.
struct Stop(Cancel);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct ScanBox {
    set: Set,
    out: Out,
    work: Option<Sender<Work>>,
    /// Pages that were not read when the window closes are read by the document they are in.
    _reader: Stop,
    finder: Option<Finder>,
    looked: bool,
    trouble: Option<Trouble>,
    scanners: Vec<Scanner>,
    able: BTreeMap<String, Option<Abilities>>,
    typing: Option<String>,
    asking: bool,
    running: Option<Cancel>,
    stage: String,
    partly: Option<TextureHandle>,
    pages: Vec<Sheet>,
    /// How many were there when this pass began.
    from: usize,
    wait: Wait,
    at: usize,
    corners: Option<Hand>,
    /// 0 a new document, 1 the open one.
    into: usize,
    after: usize,
    sure: bool,
    why: String,
    left: usize,
}
/// Setting the corners by hand.
struct Hand {
    n: u64,
    c: Corners,
    size: Vec2,
    tex: TextureHandle,
    held: Option<usize>,
}

pub fn ask(app: &mut App) {
    app.finish_work();
    let set: Set = platform::read_setting(FILE).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let out = Out { box_: Default::default(), ctx: app.s.ctx.clone() };
    let langs = crate::ocr::how().langs;
    let stop = Cancel::new();
    let work = if cfg!(target_arch = "wasm32") {
        None
    } else {
        // One thread cleans up, another reads; the scanner waits for neither.
        let (tx, rx): (Sender<Work>, Receiver<Work>) = channel();
        let (to_read, words): (Sender<(u64, Made)>, Receiver<(u64, Made)>) = channel();
        let o = out.clone();
        platform::spawn(move || {
            let read = |n: u64, m: &Made| {
                let _ = to_read.send((n, m.clone()));
            };
            rx.into_iter().for_each(|w| tidy(w, &o, &read));
        });
        if set.words {
            let (o, stop) = (out.clone(), stop.clone());
            platform::spawn(move || {
                // Of a page that was changed again meanwhile, only the last state counts.
                let mut todo: Vec<(u64, Made)> = vec![];
                while !stop.is_cancelled() {
                    if todo.is_empty() {
                        let Ok(w) = words.recv() else { return };
                        todo.push(w);
                    }
                    for w in words.try_iter() {
                        todo.retain(|t| t.0 != w.0);
                        todo.push(w);
                    }
                    let (n, m) = todo.remove(0);
                    if !m.blank {
                        read_words(n, &m, &langs, &o, &stop);
                    }
                }
            });
        }
        Some(tx)
    };
    let finder = (cfg!(not(target_arch = "wasm32"))).then(|| {
        let o = out.clone();
        scan_engine::find(move |f| o.put(Msg::Found(f)))
    });
    let mut scanners = set.typed.clone();
    if let Some(s) = &set.scanner
        && !scanners.iter().any(|x| x.id == s.id)
    {
        scanners.insert(0, s.clone());
    }
    let (into, after) = app.tab().map_or((0, 0), |t| (0, t.page() + 1));
    app.show_dialog(ScanBox {
        set,
        out,
        work,
        _reader: Stop(stop),
        finder,
        looked: false,
        trouble: None,
        scanners,
        able: BTreeMap::new(),
        typing: None,
        asking: false,
        running: None,
        stage: String::new(),
        partly: None,
        pages: vec![],
        from: 0,
        wait: Wait::No,
        at: 0,
        corners: None,
        into,
        after,
        sure: false,
        why: String::new(),
        left: 0,
    });
}

impl ScanBox {
    fn how(&self) -> CleanUp {
        if self.set.clean { CleanUp { look: self.set.look, ..CleanUp::default() } } else { CleanUp { look: if self.set.look == Look::BlackWhite { Look::BlackWhite } else { Look::Photo }, ..CleanUp::nothing() } }
    }
    fn give(&mut self, w: Work) {
        self.left += 1;
        match &self.work {
            Some(tx) => {
                let _ = tx.send(w);
            }
            // In the browser there is only one thread.
            None => tidy(w, &self.out, &|_, _| {}),
        }
    }
    fn take(&mut self, app: &App) {
        let v = std::mem::take(&mut *self.out.box_.lock().unwrap_or_else(|e| e.into_inner()));
        for m in v {
            match m {
                Msg::Stage(s) => self.stage = s,
                Msg::Partly(p) => self.partly = Some(texture(app, &p)),
                Msg::Sheet(s) => {
                    self.left = self.left.saturating_sub(1);
                    self.partly = None;
                    let mut s = *s;
                    s.on = !(s.made.blank && self.set.leave_blank);
                    self.pages.push(s);
                    self.at = self.pages.len() - 1;
                }
                Msg::Again(n, m) => {
                    self.left = self.left.saturating_sub(1);
                    if let Some(s) = self.pages.iter_mut().find(|s| s.n == n) {
                        (s.made, s.busy, s.reading, s.tex) = (m, false, None, None);
                    }
                }
                Msg::Reading(n, r) => {
                    if let Some(s) = self.pages.iter_mut().find(|s| s.n == n && !s.busy) {
                        s.reading = Some(Arc::new(r));
                    }
                }
                Msg::Over(r) => {
                    self.running = None;
                    self.partly = None;
                    self.stage.clear();
                    match r {
                        Ok(_) => self.passed(),
                        Err(Trouble::Cancelled) => self.wait = Wait::No,
                        Err(e) => {
                            self.why = format!("{e} {}", e.advice());
                            if self.pages.len() > self.from {
                                self.passed();
                            }
                        }
                    }
                }
                Msg::Able(id, a) => {
                    self.able.insert(id, Some(a));
                }
                Msg::Typed(r) => {
                    self.asking = false;
                    match r {
                        Ok(s) => {
                            self.typing = None;
                            self.scanners.retain(|x| x.id != s.id);
                            self.scanners.push(s.clone());
                            self.set.typed.retain(|x| x.id != s.id);
                            self.set.typed.push(s.clone());
                            self.set.scanner = Some(s);
                            self.why.clear();
                        }
                        Err(e) => self.why = format!("{e} {}", e.advice()),
                    }
                }
                Msg::Found(Found::Here(s)) => {
                    match self.scanners.iter_mut().find(|x| x.id == s.id) {
                        Some(x) => *x = s.clone(),
                        None => self.scanners.push(s.clone()),
                    }
                    if self.set.scanner.as_ref().is_none_or(|x| x.id == s.id) {
                        self.set.scanner = Some(s);
                    }
                }
                Msg::Found(Found::Gone(id)) => {
                    // A scanner on a cable also goes when it turns out to be one on the network: go on with that.
                    if self.running.is_none()
                        && let Some(old) = self.set.scanner.as_ref().filter(|x| x.id == id)
                        && let Some(new) = twin(old, &self.scanners)
                    {
                        self.set.scanner = Some(new);
                    }
                    // Otherwise the chosen one stays: it may only be asleep.
                    if self.set.scanner.as_ref().is_none_or(|x| x.id != id) && !self.set.typed.iter().any(|x| x.id == id) {
                        self.scanners.retain(|x| x.id != id);
                    }
                }
                Msg::Found(Found::Looked) => self.looked = true,
                Msg::Found(Found::Trouble(t)) => self.trouble = Some(t),
                Msg::Bad(e) => {
                    self.left = self.left.saturating_sub(1);
                    self.why = e;
                }
            }
        }
        // Ask the chosen one what it can do.
        if let Some(s) = self.set.scanner.clone()
            && !self.able.contains_key(&s.id)
            && cfg!(not(target_arch = "wasm32"))
        {
            self.able.insert(s.id.clone(), None);
            let o = self.out.clone();
            platform::spawn(move || {
                if let Ok(a) = scan_engine::abilities(&s, &Cancel::new()) {
                    o.put(Msg::Able(s.id.clone(), a));
                }
            });
        }
    }

    /// A pass through the scanner is over.
    fn passed(&mut self) {
        match self.wait {
            Wait::Backs(start, fronts) => {
                let backs = self.pages.len().saturating_sub(start + fronts);
                let mut v: Vec<Option<Sheet>> = self.pages.drain(start..).map(Some).collect();
                for s in scan_engine::pair_sides(fronts, backs) {
                    let i = match s {
                        Slot::Front(i) => i,
                        Slot::Back(i) => fronts + i,
                    };
                    self.pages.extend(v.get_mut(i).and_then(Option::take));
                }
                self.at = start;
                self.wait = Wait::No;
            }
            Wait::No if self.set.sides == 2 && self.pages.len() > self.from => self.wait = Wait::Backs(self.from, self.pages.len() - self.from),
            Wait::No => {}
        }
    }

    fn scan(&mut self) {
        let Some(s) = self.set.scanner.clone() else { return };
        self.why.clear();
        if self.wait == Wait::No {
            self.from = self.pages.len();
        }
        let set = Settings {
            source: if self.set.sides == 2 { Source::Feeder } else { self.set.from },
            both_sides: self.set.sides == 1,
            // Black and white is made from gray, which looks far better than what scanners do.
            colour: if matches!(self.set.look, Look::Grey | Look::BlackWhite) { Colour::Grey } else { Colour::Colour },
            dpi: self.set.dpi,
            paper: PAPERS[self.set.paper.min(4) as usize].1,
        };
        let cancel = Cancel::new();
        self.running = Some(cancel.clone());
        self.stage = "Calling the scanner".into();
        let (o, how, several) = (self.out.clone(), self.how(), self.set.several);
        let Some(tx) = self.work.clone() else { return };
        self.keep();
        platform::spawn(move || {
            let r = scan_engine::scan(&s, &set, &cancel, &mut |e| match e {
                Event::Stage(s) => o.put(Msg::Stage(s.words())),
                Event::Partly(p, _) => o.put(Msg::Partly(small(&p, 700))),
                Event::Page(p) => {
                    let _ = tx.send(Work::Page { several: several && p.source == Source::Glass, p: p.picture, file: p.jpeg, whole: p.whole, how: how.clone() });
                }
            });
            // Through the same queue, so that it comes after the last page.
            let _ = tx.send(Work::Over(r));
        });
    }
    fn keep(&self) {
        platform::write_setting(FILE, &serde_json::to_vec(&self.set).unwrap_or_default());
    }
    fn again(&mut self, i: usize, f: impl FnOnce(&mut CleanUp, &Made)) {
        let Some(s) = self.pages.get_mut(i) else { return };
        let made = s.made.clone();
        f(&mut s.how, &made);
        s.busy = true;
        let w = Work::Again(s.n, s.raw.clone(), s.how.clone());
        self.give(w);
    }

    // ---- What is shown

    fn choices(&mut self, ui: &mut Ui, app: &mut App) {
        const W: f32 = 66.;
        let busy = self.running.is_some();
        ui.spacing_mut().item_spacing.y = 5.;
        if cfg!(target_arch = "wasm32") {
            kit::say(ui, "A web page cannot reach a scanner. Take photos of the pages with your phone, or use Papermoth as a program on your computer.");
        } else {
            kit::heading(ui, &app.s, "Scanner");
            ui.add_enabled_ui(!busy, |ui| self.which(ui, app));
            let able = self.set.scanner.as_ref().and_then(|s| self.able.get(&s.id)).cloned().flatten();
            let feeder = able.as_ref().is_none_or(|a| a.feeder.is_some());
            let glass = able.as_ref().is_none_or(|a| a.glass.is_some());
            let both = able.as_ref().is_none_or(|a| a.both_sides.is_some());
            if !feeder {
                (self.set.from, self.set.sides) = (Source::Auto, 0);
            } else if !both && self.set.sides == 1 {
                self.set.sides = 2;
            }
            ui.add_enabled_ui(!busy && self.wait == Wait::No, |ui| {
                kit::row(ui, W, "From", |ui| {
                    if !feeder {
                        return ui.label("The glass");
                    }
                    let name = |s: Source| match s {
                        Source::Auto => "Feeder if it has paper",
                        Source::Glass => "Glass",
                        Source::Feeder => "Feeder",
                    };
                    kit::combo("from").width(WIDE - 72.).selected_text(name(self.set.from)).show_ui(ui, |ui| {
                        for s in [Source::Auto, Source::Glass, Source::Feeder] {
                            if s != Source::Glass || glass {
                                ui.selectable_value(&mut self.set.from, s, name(s));
                            }
                        }
                    }).response
                });
                if feeder {
                    kit::row(ui, W, "Sides", |ui| {
                        let n = ["One side", "Both sides", "Both, I turn the pile over"];
                        kit::combo("sides").width(WIDE - 72.).selected_text(n[self.set.sides.min(2) as usize]).show_ui(ui, |ui| {
                            for (i, n) in n.iter().enumerate() {
                                if i != 1 || both {
                                    ui.selectable_value(&mut self.set.sides, i as u8, *n);
                                }
                            }
                        });
                    });
                }
                kit::row(ui, W, "Colors", |ui| {
                    let n = LOOKS.iter().find(|l| l.0 == self.set.look).map_or("", |l| l.1);
                    kit::combo("look").width(WIDE - 72.).selected_text(n).show_ui(ui, |ui| {
                        for (l, n) in LOOKS {
                            ui.selectable_value(&mut self.set.look, l, n);
                        }
                    });
                });
                kit::row(ui, W, "Paper", |ui| {
                    kit::combo("paper").width(124.).selected_text(PAPERS[self.set.paper.min(4) as usize].0).show_ui(ui, |ui| {
                        for (i, p) in PAPERS.iter().enumerate() {
                            ui.selectable_value(&mut self.set.paper, i as u8, p.0);
                        }
                    });
                    kit::combo("dpi").width(77.).selected_text(format!("{} dpi", self.set.dpi)).show_ui(ui, |ui| {
                        for (d, t) in [(150, "150 dpi, small files"), (200, "200 dpi"), (300, "300 dpi, right for most"), (600, "600 dpi, for fine print")] {
                            ui.selectable_value(&mut self.set.dpi, d, t);
                        }
                    })
                    .response
                    .accessible_name("Dots per inch");
                });
            });
        }
        kit::heading(ui, &app.s, "Then");
        ui.checkbox(&mut self.set.clean, "Straighten, crop and whiten");
        if cfg!(not(target_arch = "wasm32")) {
            ui.checkbox(&mut self.set.words, "Make the words searchable");
        }
        ui.checkbox(&mut self.set.leave_blank, "Leave out blank pages");
        ui.checkbox(&mut self.set.several, "Several things on the glass").on_hover_text("Each photo or receipt that lies on the glass becomes a page of its own");
        ui.add_space(6.);
        if cfg!(not(target_arch = "wasm32")) {
            if let Some(c) = &self.running {
                if ui.add_sized([WIDE, 30.], egui::Button::new("Stop")).clicked() {
                    c.cancel();
                    self.stage = "Stopping".into();
                }
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(&self.stage);
                });
            } else {
                if let Wait::Backs(_, n) = self.wait {
                    let c = app.s.look.accent;
                    app.s.say_wrapped(ui, &format!("The front sides are here, {n} pages. Take the whole pile, turn it over, put it back in the feeder and go on."), WIDE, c);
                }
                let t = match (&self.wait, self.pages.is_empty()) {
                    (Wait::Backs(..), _) => "Scan the Backs",
                    (_, true) => "Scan",
                    _ => "Scan More Pages",
                };
                let b = egui::Button::new(egui::RichText::new(t).font(kit::strong(14.)));
                if ui.add_enabled_ui(self.set.scanner.is_some(), |ui| ui.add_sized([WIDE, 30.], b)).inner.clicked() {
                    self.scan();
                }
                if matches!(self.wait, Wait::Backs(..)) && ui.link("Leave it at the front sides").clicked() {
                    self.wait = Wait::No;
                }
            }
        }
        ui.add_enabled_ui(!busy, |ui| {
            if ui.button("Use Photos of Pages…").on_hover_text("Photos from a phone are cropped and set straight too. You can also drop them here.").clicked() {
                let a = Ask::new("Photos of Pages", &[platform::PICTURES]).within(&app.s.prefs.last_folder.clone());
                platform::ask_open(app, a, true, |app, v| app.s.picked.extend(v));
            }
        });
    }

    fn which(&mut self, ui: &mut Ui, app: &mut App) {
        ui.horizontal(|ui| {
            let name = |s: &Scanner| if s.place.is_empty() { s.name.clone() } else { format!("{}, {}", s.name, s.place) };
            let t = match &self.set.scanner {
                Some(s) => name(s),
                None if self.looked => "No scanner found".into(),
                None => "Looking for scanners…".into(),
            };
            let mut all: Vec<String> = self.scanners.iter().map(name).collect();
            all.push("Type an address…".into());
            let at = self.set.scanner.as_ref().and_then(|n| self.scanners.iter().position(|s| s.id == n.id));
            match kit::choose(ui, &app.s, "Scanner", WIDE - 27., &t, &all, at) {
                Some(i) if i < self.scanners.len() => {
                    self.set.scanner = Some(self.scanners[i].clone());
                    self.why.clear();
                }
                Some(_) => self.typing = Some(String::new()),
                None => {}
            }
            if !self.looked {
                ui.spinner();
            }
        });
        if let Some(t) = &mut self.typing {
            let mut go = false;
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(t).hint_text("192.168.1.20").desired_width(150.)).accessible_name("Address of the scanner");
                go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if t.is_empty() && !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                go |= ui.add_enabled(!self.asking && !t.trim().is_empty(), egui::Button::new(if self.asking { "Asking…" } else { "Find It" })).clicked();
            });
            if go && !self.asking && !t.trim().is_empty() {
                self.asking = true;
                let (t, o) = (t.trim().to_string(), self.out.clone());
                platform::spawn(move || o.put(Msg::Typed(scan_engine::at_address(&t, &Cancel::new()))));
            }
        } else if self.set.scanner.is_none() && (self.looked || self.trouble.is_some()) {
            let t = self.trouble.as_ref().map_or("Check that the scanner is switched on and on the same network as this computer.", |t| t.advice());
            let c = app.s.look.weak;
            app.s.say_wrapped(ui, t, WIDE, c);
        }
    }

    fn view(&mut self, ui: &mut Ui, app: &mut App) {
        let (area, r) = ui.allocate_exact_size(VIEW, Sense::click_and_drag());
        let look = app.s.look.clone();
        let p = ui.painter_at(area);
        p.rect(area, 0., look.desk, Stroke::new(1., look.edge), StrokeKind::Inside);
        let inner = area.shrink(12.);
        let fit = |size: Vec2| Rect::from_center_size(inner.center(), size * (inner.width() / size.x.max(1.)).min(inner.height() / size.y.max(1.)));
        let uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
        let sheet = |r: Rect, t: &TextureHandle| {
            p.rect_filled(r.translate(vec2(2., 3.)), 0., Color32::from_black_alpha(60));
            p.image(t.id(), r, uv, Color32::WHITE);
        };
        let now = self.pages.get(self.at).map(|s| s.n);
        if self.corners.as_ref().is_some_and(|h| Some(h.n) != now) {
            self.corners = None;
        }
        if let Some(t) = &self.partly {
            sheet(fit(t.resolution_vec2()), t);
        } else if let Some(h) = &mut self.corners {
            let f = fit(h.size);
            sheet(f, &h.tex);
            let k = f.width() / h.size.x;
            let at = |c: (f32, f32)| f.min + vec2(c.0, c.1) * k;
            let q = h.c.0.map(at);
            for i in 0..4 {
                p.line_segment([q[i], q[(i + 1) % 4]], Stroke::new(2., look.accent));
            }
            if let Some(m) = r.interact_pointer_pos().filter(|_| r.drag_started()) {
                h.held = (0..4).min_by(|a, b| q[*a].distance(m).total_cmp(&q[*b].distance(m))).filter(|i| q[*i].distance(m) < 40.);
            }
            if let (Some(i), Some(m)) = (h.held, r.interact_pointer_pos()) {
                let c = (m - f.min) / k;
                h.c.0[i] = (c.x.clamp(0., h.size.x), c.y.clamp(0., h.size.y));
            }
            if !r.dragged() {
                h.held = None;
            }
            for (i, q) in q.iter().enumerate() {
                p.rect(Rect::from_center_size(*q, vec2(11., 11.)), 0., if h.held == Some(i) { look.accent } else { Color32::WHITE }, Stroke::new(2., look.accent), StrokeKind::Middle);
            }
        } else if let Some(s) = self.pages.get_mut(self.at) {
            let t = s.tex.get_or_insert_with(|| texture(app, &s.made.small)).clone();
            let f = fit(t.resolution_vec2());
            sheet(f, &t);
            if !s.on {
                p.rect_filled(f, 0., look.desk.gamma_multiply(0.6));
            }
            if s.busy {
                ui.put(Rect::from_center_size(area.center(), vec2(28., 28.)), egui::Spinner::new().size(28.));
            }
        } else {
            let c = area.center();
            app.s.icons.paint(&p, "scan", Rect::from_center_size(c - vec2(0., 40.), vec2(56., 56.)), 0.7);
            let t = if cfg!(target_arch = "wasm32") { "Choose photos of pages, or drop them here." } else { "Put a page on the glass or a pile in the feeder, then press Scan.\nYou can also drop photos of pages here." };
            let mut job = egui::text::LayoutJob::simple(t.into(), kit::font(13.), look.text, 300.);
            job.halign = egui::Align::Center;
            p.galley(pos2(c.x, c.y + 4.), p.layout_job(job), look.text);
        }
    }

    fn strip(&mut self, ui: &mut Ui, s: &Shared) {
        let mut go = None;
        egui::ScrollArea::horizontal().id_salt("strip").auto_shrink([false, true]).min_scrolled_height(84.).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                for (i, x) in self.pages.iter_mut().enumerate() {
                    let (r, q) = ui.allocate_exact_size(vec2(58., 80.), Sense::click());
                    kit::told(&q, egui::Role::Button, &format!("Page {}", i + 1), x.on);
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let t = x.tex.get_or_insert_with(|| s.ctx.load_texture("sheet", image(&x.made.small), TextureOptions::LINEAR));
                    let box_ = Rect::from_min_size(r.min, vec2(58., 66.)).shrink(3.);
                    let z = t.resolution_vec2();
                    let k = (box_.width() / z.x).min(box_.height() / z.y);
                    let f = Rect::from_center_size(box_.center(), z * k);
                    let p = ui.painter();
                    p.image(t.id(), f, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::from_white_alpha(if x.on { 255 } else { 90 }));
                    let on = i == self.at;
                    p.rect_stroke(f.expand(1.), 0., Stroke::new(if on { 2.5 } else { 1. }, if on { s.look.accent } else { s.look.edge }), StrokeKind::Outside);
                    let (t, c) = if !x.whole { ("cut off".into(), Color32::from_rgb(200, 40, 30)) } else if !x.on { ("left out".into(), s.look.weak) } else { ((i + 1).to_string(), s.look.text) };
                    p.text(pos2(r.center().x, r.max.y - 1.), Align2::CENTER_BOTTOM, t, kit::font(11.), c);
                    if q.clicked() {
                        go = Some(i);
                    }
                    if on && self.left == 0 && q.gained_focus() {
                        q.scroll_to_me(None);
                    }
                }
            });
        });
        if let Some(i) = go {
            self.at = i;
        }
    }

    fn tools(&mut self, ui: &mut Ui, app: &mut App) {
        let n = self.pages.len();
        let i = self.at;
        let has = i < n && self.partly.is_none();
        let b = vec2(26., 24.);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            for (icon, by, tip) in [("rotl", 3u8, "Turn left"), ("rotr", 1, "Turn right")] {
                if kit::icon_button(ui, &app.s, icon, b, false, has).on_hover_text(tip).clicked() {
                    self.again(i, |h, m| h.turn = Turn::Quarters((m.turned + by) % 4));
                }
            }
            if kit::icon_button(ui, &app.s, "left", b, false, has && i > 0).on_hover_text("Earlier").clicked() {
                self.pages.swap(i, i - 1);
                self.at -= 1;
            }
            if kit::icon_button(ui, &app.s, "right", b, false, has && i + 1 < n).on_hover_text("Later").clicked() {
                self.pages.swap(i, i + 1);
                self.at += 1;
            }
            let on = self.corners.is_some();
            if kit::label_button(ui, &app.s, "crop", if on { "Done" } else { "Corners" }, 24., on, has, false).on_hover_text("Set by hand where the paper ends").clicked() {
                if let Some(h) = self.corners.take() {
                    self.again(i, |x, _| x.crop = Crop::Corners(h.c));
                } else if let Some(p) = self.pages[i].raw.open() {
                    let t = small(&p, 1400);
                    self.corners = Some(Hand { n: self.pages[i].n, c: self.pages[i].made.corners, size: vec2(p.width as f32, p.height as f32), tex: texture(app, &t), held: None });
                }
            }
            if has {
                let look = self.pages[i].how.look;
                let name = LOOKS.iter().find(|l| l.0 == look).map_or("", |l| l.1);
                kit::combo("this look").width(150.).selected_text(name).show_ui(ui, |ui| {
                    for (l, n) in LOOKS {
                        if ui.selectable_label(l == look, n).clicked() && l != look {
                            self.again(i, |h, _| h.look = l);
                        }
                    }
                })
                .response
                .accessible_name("Look of this page");
                let s = &mut self.pages[i];
                if ui.button(if s.on { "Leave Out" } else { "Take In" }).clicked() {
                    s.on = !s.on;
                }
            }
            if kit::icon_button(ui, &app.s, "trash", b, false, has).on_hover_text("Throw this page away").clicked() {
                self.pages.remove(i);
                self.at = i.min(self.pages.len().saturating_sub(1));
            }
        });
    }

    /// Piles that a blank page separates, or everything in one.
    fn groups(&self) -> Vec<Vec<usize>> {
        let mut out = vec![vec![]];
        for (i, s) in self.pages.iter().enumerate() {
            if self.set.split && self.into == 0 && s.made.blank {
                out.push(vec![]);
            } else if s.on
                && let Some(l) = out.last_mut()
            {
                l.push(i);
            }
        }
        out.retain(|g: &Vec<usize>| !g.is_empty());
        out
    }

    fn finish(&mut self, app: &mut App) {
        self.keep();
        let mut later: Vec<(u64, Vec<Id>)> = vec![];
        for g in self.groups() {
            let v: Vec<&Sheet> = g.iter().map(|i| &self.pages[*i]).collect();
            let none = |ids: &[Id]| -> Vec<Id> { v.iter().zip(ids).filter(|(s, _)| s.reading.is_none() && !s.made.blank).map(|x| *x.1).collect() };
            if self.into == 1
                && let Some(t) = app.tab()
            {
                let at = self.after.min(t.doc.page_count());
                let ids = t.change("Scan Pages", Touch::Order, |d| put(d, at, &v));
                t.view().go_page(at, true);
                later.push((t.id, none(&ids)));
            } else {
                let mut d = Doc::blank();
                let ids = put(&mut d, 0, &v);
                let r: Vec<&Reading> = v.iter().filter_map(|s| s.reading.as_deref()).collect();
                let name = scan_save::suggest(&r, &today()) + ".pdf";
                app.add_tab(d, &name, None, "");
                if let Some(t) = app.tab() {
                    t.mark_new();
                    later.push((t.id, none(&ids)));
                }
            }
        }
        if self.set.words && cfg!(not(target_arch = "wasm32")) {
            // Words that were not read yet follow while people carry on.
            for (tab, ids) in later.into_iter().filter(|l| !l.1.is_empty()) {
                crate::ocr::start(app, tab, ids, crate::ocr::How { turn: false, straighten: false, ..crate::ocr::how() }, false);
            }
        }
    }
}

/// The choices on the left, and the page beside them.
const WIDE: f32 = 285.;
const VIEW: Vec2 = vec2(482., 372.);

fn today() -> scan_save::Date {
    let z = papermoth_core::ZONE.load(std::sync::atomic::Ordering::Relaxed);
    let (y, mo, d, h, mi, s) = papermoth_core::civil(papermoth_core::unix_time() + z as i64 * 60);
    scan_save::Date { year: y as i32, month: mo as u8, day: d as u8, hour: h as u8, minute: mi as u8, second: s as u8, ahead: z as i16 }
}
fn image(p: &Pixels) -> egui::ColorImage {
    let rgba = if p.n == 1 { p.data.iter().flat_map(|v| [*v, *v, *v, 255]).collect() } else { p.data.chunks_exact(p.n).flat_map(|c| [c[0], c[1], c[2], 255]).collect() };
    crate::service::image(Tile { w: p.w as usize, h: p.h as usize, rgba }, false)
}
fn texture(app: &App, p: &Pixels) -> TextureHandle {
    app.s.ctx.load_texture("sheet", image(p), TextureOptions::LINEAR)
}

/// Put pages into a document.
fn put(d: &mut Doc, at: usize, v: &[&Sheet]) -> Vec<Id> {
    let mut ids = vec![];
    let mut words = vec![];
    for (i, s) in v.iter().enumerate() {
        let m = &s.made;
        let k = 72. / m.dpi.max(1.) as f64;
        let (w, h) = (m.w as f64 * k, m.h as f64 * k);
        let p = d.insert_blank(at + i, w, h);
        let pic = if m.two { d.add_fax(m.w, m.h, m.file.to_vec()) } else { d.add_picture(&m.file).map_or_else(|_| d.add_pixels(&m.small), |p| p.id) };
        d.stamp_page(p, pic, kurbo::Affine::new([w, 0., 0., h, 0., 0.]), false, None);
        if let Some(r) = &s.reading {
            words.push((p, crate::ocr::rows(r, m.dpi)));
        }
        ids.push(p);
    }
    d.add_unseen(&words);
    ids
}

impl Dialog for ScanBox {
    fn title(&self) -> String {
        "Scan".into()
    }
    fn width(&self) -> f32 {
        810.
    }
    fn can_escape(&self) -> bool {
        self.pages.is_empty() && self.running.is_none()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        self.take(app);
        app.s.wants_files = self.running.is_none();
        for f in std::mem::take(&mut app.s.picked) {
            let how = self.how();
            self.give(Work::File(crate::create::known(f), how));
        }
        if self.set.words && !self.pages.is_empty() || self.running.is_some() {
            crate::ocr::warm_up(&crate::ocr::how().langs);
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(WIDE);
                self.choices(ui, app);
            });
            ui.add_space(8.);
            ui.vertical(|ui| {
                self.view(ui, app);
                self.tools(ui, app);
                self.strip(ui, &app.s);
            });
        });
        let count = self.pages.iter().filter(|s| s.on).count();
        let open = app.tab().map(|t| (t.name.clone(), t.doc.page_count(), crate::state::allowed(t).assemble));
        ui.horizontal(|ui| {
            ui.label("Put the pages into");
            ui.radio_value(&mut self.into, 0, "a new document");
            if let Some((name, n, true)) = open {
                if kit::radio(ui, &app.s, self.into == 1, &name, 170.) {
                    self.into = 1;
                }
                if self.into == 1 {
                    ui.label("after page");
                    ui.add(egui::DragValue::new(&mut self.after).range(0..=n)).accessible_name("after page");
                }
            } else {
                self.into = 0;
            }
            if self.into == 0 {
                ui.add_space(14.);
                ui.checkbox(&mut self.set.split, "A new one after each blank page");
            }
        });
        problem(ui, &self.why);
        if self.sure {
            app.s.say_wrapped(ui, "The scanned pages have not been put into a document yet. Throw them away?", ui.available_width(), app.s.look.text);
            return match buttons(ui, &["Keep Them", "Throw Them Away"], true) {
                Some(0) => {
                    self.sure = false;
                    false
                }
                Some(_) => true,
                None => false,
            };
        }
        let t = match count {
            0 => "Make PDF".to_string(),
            1 => "Make PDF of 1 Page".into(),
            n => format!("Make PDF of {n} Pages"),
        };
        match buttons(ui, &[if self.into == 1 { "Add the Pages" } else { &t }, "Cancel"], count > 0 && self.running.is_none() && self.left == 0) {
            Some(0) => {
                self.finish(app);
                true
            }
            Some(_) if !self.pages.is_empty() => {
                self.sure = true;
                false
            }
            Some(_) => {
                self.keep();
                true
            }
            None => false,
        }
    }
    fn closed(self: Box<Self>, app: &mut App) {
        if let Some(c) = &self.running {
            c.cancel();
        }
        drop(self.finder);
        app.s.wants_files = false;
    }
}

/// The same scanner on the network as one on a cable: the model, a word with a number such as G3010, is in both names.
fn twin(old: &Scanner, all: &[Scanner]) -> Option<Scanner> {
    use scan_engine::Link;
    if !matches!(old.link, Link::Cable { .. }) {
        return None;
    }
    let model = |w: &&str| w.len() < 9 && w.bytes().any(|b| b.is_ascii_digit()) && w.bytes().any(|b| b.is_ascii_alphabetic());
    let words: Vec<&str> = old.name.split([' ', '_', '(', ')']).filter(model).collect();
    all.iter().find(|n| matches!(n.link, Link::Network { .. }) && n.name.split(' ').any(|w| words.contains(&w))).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: bool) -> Picture {
        let mut p = Picture::filled(620, 877, false, 75., 255);
        if text {
            for y in (100..700).step_by(30) {
                for x in (80..540).filter(|x| x % 17 < 11) {
                    for i in 0..9 {
                        p.pixels[(y + i) * 620 + x] = 20;
                    }
                }
            }
        }
        p
    }

    #[test]
    fn pages_become_a_document() {
        let a = sheet(&page(true), None, true, CleanUp::default()).unwrap();
        let b = sheet(&page(true), None, true, CleanUp { look: Look::BlackWhite, ..CleanUp::default() }).unwrap();
        assert!(!a.made.blank && !a.made.two && b.made.two);
        assert!(sheet(&page(false), None, true, CleanUp::default()).unwrap().made.blank);
        let mut d = Doc::blank();
        let ids = put(&mut d, 0, &[&a, &b]);
        assert_eq!(d.page_count(), 2);
        for i in ids {
            let (w, h) = d.page_size(i);
            assert!((w - 595.).abs() < 4. && (h - 842.).abs() < 4., "{w} x {h}");
            let t = papermoth_core::render::Painter::new().whole(&d, i, 0.5, &Default::default());
            let dark = t.rgba.chunks_exact(4).filter(|c| c[0] < 128).count();
            assert!(dark > 1000, "{dark}");
        }
        // The page as it came can be opened again and cleaned another way.
        let r = a.raw.open().unwrap();
        assert_eq!((r.width, r.dpi), (620, 75.));
    }
}
