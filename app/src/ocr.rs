//! Reading the words on scanned pages, so that they can be searched, marked and copied. It happens on this computer.

use crate::app::App;
use crate::command::Cmd;
use crate::dialogs::{Dialog, Pages, Say, Which, buttons, problem};
use crate::kit;
use crate::platform;
use crate::tab::Touch;
use egui::Ui;
use papermoth_core::render::{Paint, Painter};
use papermoth_core::unseen::{Row, Word};
use papermoth_core::{Doc, Id, par};
use scan_engine::{Cancel, CleanUp, Crop, Look, Picture, ReadSettings, Reading, Trouble, Turn};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::Duration;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct How {
    pub langs: Vec<String>,
    /// Turn pages that lie on their side or on their head.
    pub turn: bool,
    pub straighten: bool,
    /// Pages that have words already, too.
    pub again: bool,
    /// The reader has worked before, so it starts quickly.
    pub used: bool,
}
impl Default for How {
    fn default() -> Self {
        Self { langs: vec!["en".into(), "ar".into()], turn: true, straighten: true, again: false, used: false }
    }
}
const FILE: &str = "ocr.json";
pub fn how() -> How {
    platform::read_setting(FILE).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn keep(h: &How) {
    platform::write_setting(FILE, &serde_json::to_vec(h).unwrap_or_default());
}

const NAMES: [(&str, &str); 45] = [
    ("en", "English"), ("ar", "Arabic"), ("fr", "French"), ("de", "German"), ("es", "Spanish"), ("it", "Italian"), ("pt", "Portuguese"), ("ru", "Russian"),
    ("uk", "Ukrainian"), ("nl", "Dutch"), ("pl", "Polish"), ("sv", "Swedish"), ("da", "Danish"), ("no", "Norwegian"), ("nb", "Norwegian (Bokmål)"), ("nn", "Norwegian (Nynorsk)"),
    ("fi", "Finnish"), ("cs", "Czech"), ("sk", "Slovak"), ("hu", "Hungarian"), ("ro", "Romanian"), ("bg", "Bulgarian"), ("el", "Greek"), ("tr", "Turkish"),
    ("hr", "Croatian"), ("sl", "Slovenian"), ("sr", "Serbian"), ("lt", "Lithuanian"), ("lv", "Latvian"), ("et", "Estonian"), ("he", "Hebrew"), ("fa", "Persian"),
    ("ur", "Urdu"), ("hi", "Hindi"), ("bn", "Bengali"), ("ta", "Tamil"), ("th", "Thai"), ("vi", "Vietnamese"), ("id", "Indonesian"), ("ms", "Malay"),
    ("zh", "Chinese"), ("yue", "Cantonese"), ("ja", "Japanese"), ("ko", "Korean"), ("ca", "Catalan"),
];
fn title(code: &str) -> String {
    NAMES.iter().find(|n| n.0 == code).map_or_else(|| code.to_uppercase(), |n| n.1.to_string())
}

/// The languages this computer can read; asked once, on a thread of its own.
pub fn languages(ctx: &egui::Context) -> Option<&'static Result<Vec<String>, String>> {
    static KNOWN: OnceLock<Result<Vec<String>, String>> = OnceLock::new();
    static ASKED: OnceLock<()> = OnceLock::new();
    if ASKED.set(()).is_ok() {
        let ctx = ctx.clone();
        platform::spawn(move || {
            let r = scan_engine::languages().map_err(|e| e.to_string());
            let _ = KNOWN.set(r.and_then(|v| if v.is_empty() { Err("This computer has nothing to read words with.".into()) } else { Ok(v) }));
            ctx.request_repaint();
        });
    }
    KNOWN.get()
}
/// The languages the reader is ready for.
static READY: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn is_ready(langs: &[String]) -> bool {
    READY.try_lock().is_ok_and(|r| langs.iter().all(|l| r.contains(l)))
}

/// Get the reader ready, or wait until somebody else has done so. The first time a program reads on a Mac
/// the system prepares its reader for a minute or two. Pages read side by side would each ask for that, so
/// this goes alone.
fn prepare(langs: &[String], cancel: &Cancel) -> Result<(), Trouble> {
    loop {
        if cancel.is_cancelled() {
            return Err(Trouble::Cancelled);
        }
        let mut ready = match READY.try_lock() {
            Ok(r) => r,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
        };
        let new: Vec<String> = langs.iter().filter(|l| !ready.contains(l)).cloned().collect();
        if new.is_empty() {
            return Ok(());
        }
        scan_engine::warm_up(&ReadSettings { languages: new.clone() }, cancel);
        if cancel.is_cancelled() {
            return Err(Trouble::Cancelled);
        }
        ready.extend(new);
        let h = how();
        if !h.used {
            keep(&How { used: true, ..h });
        }
        return Ok(());
    }
}

/// Get the reader ready while there is something else to wait for.
pub fn warm_up(langs: &[String]) {
    if cfg!(not(target_arch = "wasm32")) && !is_ready(langs) {
        let langs = langs.to_vec();
        platform::spawn(move || {
            let _ = prepare(&langs, &Cancel::new());
        });
    }
}

/// The words in a picture.
pub fn read(p: &Picture, langs: &[String], cancel: &Cancel) -> Result<Reading, Trouble> {
    prepare(langs, cancel)?;
    scan_engine::read(p, &ReadSettings { languages: langs.to_vec() }, cancel)
}

/// Boxes for the languages: those in use first, the rest on demand.
pub fn choose_languages(ui: &mut Ui, app: &App, v: &mut Vec<String>, more: &mut bool) -> Option<String> {
    let known = match languages(&app.s.ctx) {
        Some(Ok(k)) => k,
        Some(Err(e)) => return Some(e.clone()),
        None => {
            ui.weak("Looking which languages this computer can read…");
            return None;
        }
    };
    let mut all: Vec<&String> = known.iter().collect();
    let rank = |c: &str| NAMES.iter().position(|n| n.0 == c).unwrap_or(99);
    all.sort_by_key(|c| rank(c));
    let first: Vec<&String> = all.iter().copied().filter(|c| ["en", "ar"].contains(&c.as_str()) || v.contains(c)).collect();
    let mut line = |ui: &mut Ui, c: &String| {
        let mut on = v.contains(c);
        if ui.checkbox(&mut on, title(c)).changed() {
            if on { v.push(c.clone()) } else { v.retain(|x| x != c) }
        }
    };
    ui.horizontal_wrapped(|ui| {
        first.iter().for_each(|c| line(ui, c));
        if all.len() > first.len() {
            ui.checkbox(more, "More…");
        }
    });
    if *more {
        egui::ScrollArea::vertical().max_height(120.).show(ui, |ui| {
            egui::Grid::new("languages").num_columns(3).spacing([18., 4.]).show(ui, |ui| {
                for (i, c) in all.iter().filter(|c| !first.contains(c)).enumerate() {
                    line(ui, c);
                    if i % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
        });
    }
    None
}

// ---- The window --------------------------------------------------------------------------

struct Box_ {
    how: How,
    pages: Pages,
    /// Only straighten and turn.
    only: bool,
    more: bool,
    why: String,
}

pub fn ask(app: &mut App, c: Cmd) {
    app.finish_work();
    let h = how();
    let Some(t) = app.tab() else { return };
    if !crate::state::allowed(t).change {
        return app.show_dialog(Say::new("Recognize Text", "The author of this file does not allow changing it."));
    }
    let only = c == Cmd::Straighten;
    let pages = Pages::new(app.tab().map(|t| &*t), Which::All);
    if !only {
        warm_up(&h.langs);
    }
    app.show_dialog(Box_ { how: h, pages, only, more: false, why: String::new() });
}

impl Dialog for Box_ {
    fn title(&self) -> String {
        if self.only { "Straighten Pages" } else { "Recognize Text" }.into()
    }
    fn width(&self) -> f32 {
        450.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if self.only {
            kit::say(ui, "Scanned pages that lie askew are set straight, and pages on their side or on their head are turned.");
        } else {
            kit::say(ui, "Reads the words on scanned pages and puts them behind the picture, so that you can search, mark and copy them. The pages look as before.");
        }
        self.pages.show(ui, &app.s, app.tabs.get(app.now), false);
        let mut none = None;
        if !self.only {
            kit::heading(ui, &app.s, "Languages on the pages");
            none = choose_languages(ui, app, &mut self.how.langs, &mut self.more);
            kit::heading(ui, &app.s, "Before reading");
        }
        ui.checkbox(&mut self.how.straighten, "Straighten pages that lie askew");
        ui.checkbox(&mut self.how.turn, "Turn pages the right way up");
        if !self.only {
            ui.checkbox(&mut self.how.again, "Also read pages that have words already");
            if !self.how.used && none.is_none() {
                ui.add_space(4.);
                ui.weak("The first time, the computer gets its reader ready. That can take a minute or two.");
            }
        }
        problem(ui, none.as_deref().unwrap_or(&self.why));
        let ready = none.is_none() && (self.only || !self.how.langs.is_empty()) && (!self.only || self.how.turn || self.how.straighten);
        match buttons(ui, &[if self.only { "Straighten" } else { "Recognize" }, "Cancel"], ready) {
            Some(0) => {
                let Some(t) = app.tabs.get(app.now) else { return true };
                let v = match self.pages.get(t) {
                    Ok(v) => v,
                    Err(e) => {
                        self.why = e;
                        return false;
                    }
                };
                let v: Vec<Id> = v.iter().map(|i| t.page_id(*i)).collect();
                let id = t.id;
                keep(&self.how);
                start(app, id, v, self.how.clone(), self.only);
                true
            }
            Some(_) => true,
            None => false,
        }
    }
}

// ---- The work ----------------------------------------------------------------------------

/// What was found on a page, and what has to be done to it first.
pub struct Page {
    pub id: Id,
    quarters: i32,
    /// Degrees to turn it back, clockwise.
    back: f64,
    pub rows: Vec<Row>,
}
impl Page {
    pub fn is_same(&self) -> bool {
        self.quarters == 0 && self.back == 0. && self.rows.is_empty()
    }
    fn set_right(&self, d: &mut Doc) {
        d.tilt_page(self.id, self.back);
        if self.quarters != 0 {
            d.rotate_page(self.id, self.quarters * 90);
        }
    }
}

/// The words with their places in points on the page as it is seen.
pub fn rows(r: &Reading, dpi: f32) -> Vec<Row> {
    let k = 72. / dpi.max(1.) as f64;
    let area = |a: &scan_engine::Area| kurbo::Rect::new(a.left as f64 * k, a.top as f64 * k, a.right as f64 * k, a.bottom as f64 * k);
    r.lines
        .iter()
        .map(|l| Row { words: l.words.iter().map(|w| Word { text: w.text.clone(), area: area(&w.area) }).collect(), area: area(&l.area), rtl: l.right_to_left })
        .collect()
}

/// A page as a gray picture for reading: 300 dots per inch, fewer for very large pages.
fn picture(d: &Doc, painter: &mut Painter, page: Id) -> Picture {
    let (w, h) = d.page_size(page);
    let k = (300f64 / 72.).min((36e6 / (w * h).max(1.)).sqrt()).min(16_000. / w.max(h).max(1.));
    let t = painter.whole(d, page, k, &Paint { notes: false, ..Paint::default() });
    let pixels = t.rgba.chunks_exact(4).map(|c| ((c[0] as u32 * 77 + c[1] as u32 * 151 + c[2] as u32 * 28) >> 8) as u8).collect();
    Picture { width: t.w as u32, height: t.h as u32, colour: false, dpi: (k * 72.) as f32, pixels }
}

/// Whether a page has words that can be searched.
pub fn has_words(d: &Doc, painter: &mut Painter, page: Id) -> bool {
    painter.text(d, page, &Default::default()).0.plain().chars().filter(|c| c.is_alphanumeric()).count() > 2
}

/// Read one page. `None`: there was nothing to do.
pub fn look(d: &Doc, painter: &mut Painter, page: Id, how: &How, only: bool, cancel: &Cancel) -> Result<Option<Page>, Trouble> {
    let mut out = Page { id: page, quarters: 0, back: 0., rows: vec![] };
    let words = has_words(d, painter, page);
    if words && !(how.again && !only) {
        return Ok(None);
    }
    let mut e = d.clone();
    let mut pic = picture(&e, painter, page);
    // Pages with words of their own were not scanned, so they are straight.
    if (how.turn || how.straighten) && !words {
        let plan = CleanUp { straighten: how.straighten, crop: Crop::Whole, turn: if how.turn { Turn::Auto } else { Turn::Quarters(0) }, look: Look::Photo, ..CleanUp::nothing() };
        let c = scan_engine::clean(&pic, &plan, cancel)?;
        if c.tilt.abs() > 0.1 && c.tilt.abs() < 20. {
            out.back = -c.tilt as f64;
        }
        out.quarters = c.turned as i32 % 4;
        if out.back != 0. || out.quarters != 0 {
            out.set_right(&mut e);
            if !only {
                pic = picture(&e, painter, page);
            }
        }
    }
    if !only {
        let r = read(&pic, &how.langs, cancel)?;
        out.rows = rows(&r, pic.dpi);
    }
    Ok(Some(out))
}

/// Put what was found into the document.
pub fn take_in(d: &mut Doc, v: &[Page]) {
    let have = d.page_ids();
    let v: Vec<&Page> = v.iter().filter(|p| have.contains(&p.id)).collect();
    v.iter().for_each(|p| p.set_right(d));
    let words: Vec<(Id, Vec<Row>)> = v.iter().filter(|p| !p.rows.is_empty()).map(|p| (p.id, p.rows.clone())).collect();
    d.add_unseen(&words);
}

/// Read these pages in the background.
pub fn start(app: &mut App, tab: u64, pages: Vec<Id>, how: How, only: bool) {
    let Some(t) = app.tabs.iter().find(|t| t.id == tab) else { return };
    let doc = t.doc.clone();
    let n = pages.len();
    app.s.service.task(if only { "Straightening pages" } else { "Reading the words" }, n, move |_, pr| {
        let cancel = Cancel::new();
        if !only && !is_ready(&how.langs) {
            // Said in the status bar, as people wonder what takes so long.
            let title = |t: &str| {
                if let Ok(mut x) = pr.title.lock() {
                    *x = t.into();
                }
            };
            title("Getting this computer’s text reader ready, only this once");
            let over = AtomicBool::new(false);
            std::thread::scope(|s| {
                s.spawn(|| {
                    while !over.load(Relaxed) && !cancel.is_cancelled() {
                        if pr.stopped() {
                            cancel.cancel();
                        }
                        std::thread::sleep(Duration::from_millis(40));
                    }
                });
                let _ = prepare(&how.langs, &cancel);
                over.store(true, Relaxed);
            });
            title("Reading the words");
        }
        let bad: Mutex<Option<Trouble>> = Mutex::new(None);
        let unread = Unread::default();
        let step = || {
            pr.step();
            if pr.stopped() || bad.lock().is_ok_and(|b| b.is_some()) {
                cancel.cancel();
                return false;
            }
            true
        };
        let r = par::each(&pages, &step, |painter, _, p| match look(&doc, painter, *p, &how, only, &cancel) {
            Ok(p) => {
                unread.read.fetch_add(p.is_some() as usize, Relaxed);
                p
            }
            Err(e) => {
                if e != Trouble::Cancelled
                    && !unread.passes(&e)
                    && let Ok(mut b) = bad.lock()
                {
                    b.get_or_insert(e);
                }
                None
            }
        });
        if let Some(e) = bad.into_inner().ok().flatten().or(unread.nothing()) {
            return Some(Box::new(move |app: &mut App| app.show_dialog(Say::new("Recognize Text", &format!("{e}\n\n{}", e.advice())))));
        }
        let Some(r) = r else { return crate::service::nothing() };
        let left = unread.pages.load(Relaxed);
        let had = r.iter().filter(|p| p.is_none()).count() - left;
        let v: Vec<Page> = r.into_iter().flatten().filter(|p| !p.is_same()).collect();
        Some(Box::new(move |app: &mut App| {
            let words: usize = v.iter().flat_map(|p| &p.rows).map(|r| r.words.len()).sum();
            let moved = v.iter().filter(|p| p.quarters != 0 || p.back != 0.).count();
            let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) else { return };
            if !v.is_empty() {
                let ids: Vec<Id> = v.iter().map(|p| p.id).collect();
                let touch = if moved > 0 { Touch::Shape(ids) } else { Touch::Pages(ids) };
                t.change(if only { "Straighten Pages" } else { "Recognize Text" }, touch, |d| take_in(d, &v));
                if words > 0 {
                    t.scan = Some(false);
                }
            }
            let pages = |n: usize| if n == 1 { "1 page".to_string() } else { format!("{n} pages") };
            let mut say = if only {
                if moved == 0 { "All pages are straight already.".to_string() } else { format!("{} straightened.", pages(moved)) }
            } else if words == 0 {
                if had == n { "All pages have words already. They can be searched.".into() } else { "No words were found.".to_string() }
            } else {
                format!("{} read, {words} words. You can search and copy them now.", pages(v.iter().filter(|p| !p.rows.is_empty()).count()))
            };
            if !only && had > 0 && had < n {
                say += &format!(" {} had words already.", pages(had));
            }
            if left > 0 {
                say += &format!(" {} could not be read.", pages(left));
            }
            app.say(&say, left > 0);
        }))
    });
}

/// Pages that make no sense to the reader. They do not hold up the others, unless it seems that none can be read.
#[derive(Default)]
struct Unread {
    pages: AtomicUsize,
    read: AtomicUsize,
    why: Mutex<Option<Trouble>>,
}

impl Unread {
    /// Go on without this page?
    fn passes(&self, e: &Trouble) -> bool {
        if !matches!(e, Trouble::CannotRead(_)) {
            return false;
        }
        if let Ok(mut w) = self.why.lock() {
            w.get_or_insert(e.clone());
        }
        self.pages.fetch_add(1, Relaxed) < 7 || self.read.load(Relaxed) > 0
    }
    /// What to say when no page at all was read.
    fn nothing(&self) -> Option<Trouble> {
        if self.read.load(Relaxed) > 0 { None } else { self.why.lock().ok()?.clone() }
    }
}

/// Make all scanned pages of a document searchable.
pub fn whole(d: &mut Doc, _: &mut Painter) -> Result<(), String> {
    let how = how();
    let ids: Vec<Id> = d.page_ids().to_vec();
    let cancel = Cancel::new();
    let bad: Arc<Mutex<Option<Trouble>>> = Default::default();
    let unread = Unread::default();
    let v = par::each(&ids, &|| bad.lock().is_ok_and(|b| b.is_none()), |painter, _, p| match look(d, painter, *p, &how, false, &cancel) {
        Ok(p) => {
            unread.read.fetch_add(p.is_some() as usize, Relaxed);
            p
        }
        Err(e) => {
            if !unread.passes(&e)
                && let Ok(mut b) = bad.lock()
            {
                b.get_or_insert(e);
            }
            None
        }
    });
    if let Some(e) = bad.lock().ok().and_then(|b| b.clone()).or(unread.nothing()) {
        return Err(e.to_string());
    }
    let v: Vec<Page> = v.into_iter().flatten().flatten().filter(|p| !p.is_same()).collect();
    if !v.is_empty() {
        take_in(d, &v);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use papermoth_core::draw::Pen;
    use papermoth_core::fonts::Font;

    /// A page that is only a picture of words, askew and lying on its side.
    fn scan(tilt: f64, turn: i32) -> (Doc, Id) {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 420., 595.);
        let mut pen = Pen::new();
        let f = Font::pick("Helvetica", false, false);
        for (i, l) in ["Minutes of the meeting", "The lighthouse keeper wrote down", "every ship that passed the island", "and sent the book to the harbor", "at the end of each month."].iter().enumerate() {
            pen.say(&mut d, l, &f, 16., 50., 520. - i as f64 * 30.);
        }
        let (c, r) = (pen.out.clone(), pen.resources());
        d.set_page_content(p, &c);
        d.edit(p, |x| {
            x.set("Resources", r);
        });
        d.tilt_page(p, tilt);
        d.rotate_page(p, turn);
        let t = Painter::new().whole(&d, p, 200. / 72., &Paint::default());
        let mut e = Doc::blank();
        let (w, h) = d.page_size(p);
        let q = e.insert_blank(0, w, h);
        let pic = e.add_pixels(&papermoth_core::images::Pixels { w: t.w as u32, h: t.h as u32, n: 1, data: t.rgba.chunks_exact(4).map(|c| c[0]).collect() });
        e.stamp_page(q, pic, kurbo::Affine::new([w, 0., 0., h, 0., 0.]), false, None);
        (e, q)
    }

    #[test]
    fn one_page_does_not_hold_up_the_others() {
        let e = Trouble::CannotRead("no sense".into());
        let u = Unread::default();
        assert!(!u.passes(&Trouble::Cancelled) && u.nothing().is_none());
        assert!((0..7).all(|_| u.passes(&e)) && !u.passes(&e) && u.nothing().is_some());
        u.read.fetch_add(1, Relaxed);
        assert!(u.passes(&e) && u.nothing().is_none());
    }

    #[test]
    fn set_straight() {
        for (tilt, turn) in [(3., 0), (-2., 90), (0., 180)] {
            let (d, p) = scan(tilt, turn);
            let r = look(&d, &mut Painter::new(), p, &How::default(), true, &Cancel::new()).unwrap().unwrap();
            assert!((r.back + tilt).abs() < 0.3, "{tilt}: turned back by {}", r.back);
            assert_eq!((r.quarters * 90 + turn) % 360, 0);
            let mut e = d.clone();
            take_in(&mut e, &[r]);
            assert_eq!(e.page_size(p), (420., 595.));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn words_are_read() {
        let (mut d, p) = scan(2., 90);
        let mut painter = Painter::new();
        assert!(!has_words(&d, &mut painter, p));
        let how = How { langs: vec!["en".into()], ..How::default() };
        let r = look(&d, &mut painter, p, &how, false, &Cancel::new()).unwrap().unwrap();
        take_in(&mut d, &[r]);
        let t = painter.text(&d, p, &Default::default()).0.plain();
        assert!(t.contains("The lighthouse keeper wrote down"), "{t}");
        // Nothing is read twice.
        assert!(look(&d, &mut painter, p, &how, false, &Cancel::new()).unwrap().is_none());
    }
}
