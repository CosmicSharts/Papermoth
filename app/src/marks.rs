//! Headers, footers, watermarks, backgrounds and running numbers.

use crate::app::{App, Shared};
use crate::command::Cmd;
use crate::dialogs::{Dialog, Pages, Say, Which, buttons, lines, problem};
use crate::files::stem;
use crate::kit;
use crate::platform::{self, Ask, Picked};
use crate::tab::Touch;
use egui::{Color32, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use papermoth_core::marks::{Facts, Header, Look, Mark, Source, Watermark, add_background, add_header, add_watermark, has, remove};
use papermoth_core::render::Paint;
use papermoth_core::{Doc, Id};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

pub fn ask(app: &mut App, c: Cmd) {
    app.finish_work();
    let Some(t) = app.tabs.get(app.now) else { return };
    let pages = Pages::new(Some(t), Which::All);
    match c {
        Cmd::HeaderFooter => {
            let have = has_any(&t.doc, Mark::Header);
            let set: HeadSet = load("header.json");
            app.show_dialog(Head { set, pages, replace: have, have, at: 0, look: Preview::default(), why: String::new() });
        }
        Cmd::Watermark => {
            let have = has_any(&t.doc, Mark::Watermark);
            let set: WaterSet = load("watermark.json");
            app.show_dialog(Water { set, file: None, pages, replace: have, have, look: Preview::default(), why: String::new() });
        }
        Cmd::Background => {
            let have = has_any(&t.doc, Mark::Background);
            app.show_dialog(Back { color: Some([1., 0.98, 0.9]), file: None, strength: 100., pages, replace: have, have, look: Preview::default(), why: String::new() });
        }
        Cmd::Bates => {
            let set: BatesSet = load("bates.json");
            app.show_dialog(Bates { set, files: crate::batch::Files::default(), many: false, look: Preview::default(), why: String::new() });
        }
        Cmd::RemoveMarks => {
            let v: Vec<(Mark, &'static str, usize, bool)> = [
                (Mark::Header, "Headers and footers"),
                (Mark::Watermark, "Watermarks"),
                (Mark::Background, "Backgrounds"),
                (Mark::Bates, "Bates numbers"),
            ]
            .into_iter()
            .map(|(m, n)| (m, n, t.doc.page_ids().iter().filter(|p| has(&t.doc, **p, m)).count(), true))
            .filter(|x| x.2 > 0)
            .collect();
            if v.is_empty() {
                return app.show_dialog(Say::new(
                    "Nothing to Remove",
                    "No headers, watermarks, backgrounds or numbers put on by Papermoth or Acrobat were found. For those of other programs, use Edit Text or Edit Object and press Delete.",
                ));
            }
            app.show_dialog(Off { v });
        }
        _ => {}
    }
}

fn has_any(d: &Doc, m: Mark) -> bool {
    // A few pages tell enough in a long file.
    d.page_ids().iter().take(30).any(|p| has(d, *p, m))
}

fn load<T: Default + for<'a> Deserialize<'a>>(name: &str) -> T {
    platform::read_setting(name).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn keep<T: Serialize>(name: &str, v: &T) {
    if let Ok(b) = serde_json::to_vec(v) {
        platform::write_setting(name, &b);
    }
}

/// Today in one of four ways of writing it.
const DATES: [&str; 4] = ["24 December 2026", "24/12/2026", "12/24/2026", "2026-12-24"];
pub fn date_as(kind: usize) -> (String, String) {
    const M: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let z = papermoth_core::ZONE.load(std::sync::atomic::Ordering::Relaxed) as i64 * 60;
    let (y, m, d, h, mi, _) = papermoth_core::civil(papermoth_core::unix_time() + z);
    let date = match kind {
        0 => format!("{d} {} {y}", M[(m as usize - 1).min(11)]),
        1 => format!("{d:02}/{m:02}/{y}"),
        2 => format!("{m:02}/{d:02}/{y}"),
        _ => format!("{y}-{m:02}-{d:02}"),
    };
    (date, format!("{h:02}:{mi:02}"))
}
pub fn facts(doc: &Doc, name: &str, date: usize) -> Facts {
    let i = doc.info();
    let (d, t) = date_as(date);
    Facts { file: stem(name), title: i.title, author: i.author, date: d, time: t, start: 1, digits: 6, first: 1, ..Default::default() }
}

// ---- The small picture beside the settings -----------------------------------------------

#[derive(Default)]
pub struct Preview {
    key: u64,
    tex: Option<(egui::TextureHandle, Vec2)>,
}
impl Preview {
    /// Show the page that is open with a change put on. It is drawn again only when `key` changes.
    pub fn show(&mut self, ui: &mut Ui, app: &mut App, size: Vec2, key: impl Hash, f: impl FnOnce(&mut Doc, Id)) {
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let Some(t) = app.tabs.get(app.now) else { return };
        let page = t.page_id(t.page());
        let mut h = rustc_hash::FxHasher::default();
        key.hash(&mut h);
        (page.num, t.doc.rev()).hash(&mut h);
        let h = h.finish() | 1;
        let s = &mut app.s;
        if self.key != h {
            self.key = h;
            let mut d = t.doc.clone();
            f(&mut d, page);
            let (w, ph) = d.page_size(page);
            let k = ((size.x as f64 - 8.) / w).min((size.y as f64 - 8.) / ph);
            let ppp = s.ctx.pixels_per_point() as f64;
            let g = s.service.painter.whole(&d, page, k * ppp, &Paint::default());
            let img = crate::service::image(g, false);
            self.tex = Some((s.ctx.load_texture("preview", img, egui::TextureOptions::LINEAR), vec2((w * k) as f32, (ph * k) as f32)));
        }
        let p = ui.painter();
        p.rect(area, 0., s.look.desk, Stroke::new(1., s.look.edge), StrokeKind::Inside);
        if let Some((t, z)) = &self.tex {
            let r = Rect::from_center_size(area.center(), *z);
            p.rect_filled(r.translate(vec2(2., 2.)), 0., Color32::from_black_alpha(50));
            p.image(t.id(), r, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
        }
    }
}

/// Font, size and color in one line.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Face {
    family: String,
    bold: bool,
    italic: bool,
    size: f64,
    color: [f32; 3],
}
impl Default for Face {
    fn default() -> Self {
        Self { family: "Helvetica".into(), bold: false, italic: false, size: 9., color: [0.; 3] }
    }
}
impl Face {
    fn look(&self) -> Look {
        Look { family: self.family.clone(), bold: self.bold, italic: self.italic, size: self.size, color: self.color }
    }
    fn show(&mut self, ui: &mut Ui, s: &Shared, size: bool) {
        kit::row(ui, 74., "Font", |ui| {
            crate::options::font_picker(ui, s, &mut self.family, 130.);
            if size {
                ui.add(egui::DragValue::new(&mut self.size).range(3.0..=300.).speed(0.2).max_decimals(1).suffix(" pt"));
            }
            for (n, v) in [("B", &mut self.bold), ("I", &mut self.italic)] {
                let t = egui::RichText::new(n).font(if n == "B" { kit::strong(13.) } else { kit::font(13.) });
                let t = if n == "I" { t.italics() } else { t };
                if ui.add(egui::Button::new(t).selected(*v).min_size(vec2(22., 20.))).clicked() {
                    *v = !*v;
                }
            }
            let mut c = Some(self.color);
            if kit::color_button(ui, s, &mut c, false, "Color") {
                self.color = c.unwrap_or(self.color);
            }
        });
    }
}

fn bits(v: &impl Serialize) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// The end shared by all these dialogs: pages chosen, change made, dialog closed.
fn put(app: &mut App, pages: &Pages, why: &mut String, name: &str, old: Option<Mark>, f: impl FnOnce(&mut Doc, &[Id], &Facts), date: usize) -> bool {
    let Some((t, _)) = app.both() else { return true };
    let v: Vec<Id> = match pages.get(t) {
        Ok(v) => v.iter().map(|i| t.page_id(*i)).collect(),
        Err(e) => {
            *why = e;
            return false;
        }
    };
    let facts = facts(&t.doc, &t.name, date);
    t.change(name, Touch::Pages(v.clone()), |d| {
        if let Some(m) = old {
            remove(d, &v, m);
        }
        f(d, &v, &facts);
    });
    true
}
fn replace_box(ui: &mut Ui, have: bool, on: &mut bool, what: &str) {
    if have {
        ui.checkbox(on, format!("Take off the {what} that is there now"));
    }
}

// ---- Headers and footers -----------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct HeadSet {
    words: [String; 6],
    face: Face,
    margin: [f64; 4],
    mirror: bool,
    first: usize,
    date: usize,
}
impl Default for HeadSet {
    fn default() -> Self {
        let mut words: [String; 6] = Default::default();
        words[4] = "Page {page} of {pages}".into();
        Self { words, face: Face::default(), margin: [36.; 4], mirror: false, first: 1, date: 0 }
    }
}
impl HeadSet {
    fn header(&self) -> Header {
        Header { words: self.words.clone(), look: self.face.look(), margin: self.margin, mirror: self.mirror }
    }
}

struct Head {
    set: HeadSet,
    pages: Pages,
    have: bool,
    replace: bool,
    at: usize,
    look: Preview,
    why: String,
}
impl Dialog for Head {
    fn title(&self) -> String {
        "Header and Footer".into()
    }
    fn width(&self) -> f32 {
        702.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(440.);
                let w = 440. / 3. - 6.;
                for (n, from) in [("Header", 0), ("Footer", 3)] {
                    kit::heading(ui, &app.s, n);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        for (i, hint) in ["Left", "Middle", "Right"].iter().enumerate() {
                            let r = ui.add(egui::TextEdit::singleline(&mut self.set.words[from + i]).hint_text(*hint).desired_width(w - 8.)).accessible_name(format!("{}, {}", if from == 0 { "Header" } else { "Footer" }, hint.to_lowercase()));
                            if r.has_focus() {
                                self.at = from + i;
                            }
                        }
                    });
                }
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    ui.label("Add");
                    for (n, t) in [("Page number", "{page}"), ("Page count", "{pages}"), ("Date", "{date}"), ("File name", "{file}"), ("Title", "{title}")] {
                        if ui.small_button(n).clicked() {
                            self.set.words[self.at].push_str(t);
                        }
                    }
                });
                ui.add_space(4.);
                self.set.face.show(ui, &app.s, true);
                kit::row(ui, 74., "Date as", |ui| {
                    kit::combo("date").selected_text(date_as(self.set.date).0).width(150.).show_ui(ui, |ui| {
                        for i in 0..DATES.len() {
                            ui.selectable_value(&mut self.set.date, i, date_as(i).0);
                        }
                    });
                    ui.label("First number");
                    ui.add(egui::DragValue::new(&mut self.set.first).range(1..=1_000_000).speed(0.1));
                });
                let unit = app.s.prefs.unit;
                kit::row(ui, 74., "Margins", |ui| {
                    for (i, n) in [(0, "Left"), (1, "Top"), (2, "Right"), (3, "Bottom")] {
                        length(ui, &mut self.set.margin[i], unit).on_hover_text(n);
                    }
                });
                ui.checkbox(&mut self.set.mirror, "Swap left and right on even pages");
                self.pages.show(ui, &app.s, app.tabs.get(app.now), true);
                ui.add_space(2.);
                replace_box(ui, self.have, &mut self.replace, "header or footer");
            });
            ui.add_space(8.);
            let (set, replace) = (self.set.clone(), self.replace);
            let name = app.tabs.get(app.now).map_or(String::new(), |t| t.name.clone());
            let (nth, of) = app.tabs.get(app.now).map_or((0, 1), |t| (t.page(), t.doc.page_count()));
            self.look.show(ui, app, vec2(220., 330.), (bits(&set), replace), |d, p| {
                let f = Facts { first: set.first, ..facts(d, &name, set.date) };
                if replace {
                    remove(d, &[p], Mark::Header);
                }
                add_header(d, &[p], &set.header(), Mark::Header, &f, nth, of);
            });
        });
        problem(ui, &self.why);
        let any = self.set.words.iter().any(|w| !w.trim().is_empty());
        match buttons(ui, &["Put On", "Cancel"], any) {
            Some(0) => {
                keep("header.json", &self.set);
                let set = self.set.clone();
                put(
                    app,
                    &self.pages,
                    &mut self.why,
                    "Header and Footer",
                    self.replace.then_some(Mark::Header),
                    |d, v, f| {
                        let f = Facts { first: set.first, ..f.clone() };
                        add_header(d, v, &set.header(), Mark::Header, &f, 0, v.len());
                    },
                    self.set.date,
                )
            }
            x => x.is_some(),
        }
    }
}

/// A length in the user's unit.
pub fn length(ui: &mut Ui, v: &mut f64, unit: crate::prefs::Unit) -> egui::Response {
    let k = unit.points();
    let mut x = *v / k;
    let (step, digits) = match unit {
        crate::prefs::Unit::Mm => (0.2, 1),
        crate::prefs::Unit::Inch => (0.01, 2),
        crate::prefs::Unit::Point => (0.5, 1),
    };
    let r = ui.add(egui::DragValue::new(&mut x).speed(step).max_decimals(digits).suffix(format!(" {}", unit.short())));
    if r.changed() {
        *v = x * k;
    }
    r
}

// ---- Watermarks --------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct WaterSet {
    picture: bool,
    words: String,
    face: Face,
    fit: bool,
    percent: f64,
    angle: f64,
    opacity: f32,
    under: bool,
    place: (i8, i8),
    tile: bool,
}
impl Default for WaterSet {
    fn default() -> Self {
        Self {
            picture: false,
            words: "DRAFT".into(),
            face: Face { bold: true, size: 72., color: [0.75, 0.1, 0.1], ..Face::default() },
            fit: true,
            percent: 80.,
            angle: 45.,
            opacity: 25.,
            under: false,
            place: (0, 0),
            tile: false,
        }
    }
}
impl WaterSet {
    fn mark(&self, d: &mut Doc, file: Option<&Doc>) -> Option<Watermark> {
        let what = if self.picture {
            let f = file?;
            let p = *f.page_ids().first()?;
            let (w, h) = f.page_size(p);
            Source::Form(d.import_page_form(f, p), w, h)
        } else {
            Source::Words(self.words.clone())
        };
        Some(Watermark {
            what,
            look: self.face.look(),
            fit: self.fit.then_some(self.percent / 100.),
            angle: self.angle,
            opacity: self.opacity / 100.,
            under: self.under,
            place: self.place,
            shift: (0., 0.),
            tile: self.tile,
        })
    }
}

struct Water {
    set: WaterSet,
    file: Option<(String, Doc)>,
    pages: Pages,
    have: bool,
    replace: bool,
    look: Preview,
    why: String,
}
impl Dialog for Water {
    fn title(&self) -> String {
        "Watermark".into()
    }
    fn width(&self) -> f32 {
        702.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if let Some(f) = app.s.picked_doc.take() {
            self.file = Some(f);
            self.set.picture = true;
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(440.);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.set.picture, false, "Words");
                    ui.radio_value(&mut self.set.picture, true, "Picture or PDF page");
                    if self.set.picture {
                        if ui.button("Choose…").clicked() {
                            pick(app);
                        }
                        if let Some(f) = &self.file {
                            ui.weak(&f.0);
                        }
                    }
                });
                if !self.set.picture {
                    ui.horizontal(|ui| {
                        for w in ["DRAFT", "CONFIDENTIAL", "COPY", "SAMPLE", "DO NOT COPY"] {
                            if ui.small_button(w).clicked() {
                                self.set.words = w.into();
                            }
                        }
                    });
                    lines(ui, &mut self.set.words, 2, "").accessible_name("Words of the watermark");
                    self.set.face.show(ui, &app.s, !self.set.fit);
                }
                kit::row(ui, 74., "Size", |ui| {
                    ui.checkbox(&mut self.set.fit, "Fit to the page");
                    if self.set.fit {
                        kit::slider(ui, egui::Slider::new(&mut self.set.percent, 10.0..=150.).suffix("%").step_by(1.));
                    }
                });
                kit::row(ui, 74., "Turn", |ui| {
                    for (n, a) in [("None", 0.), ("45°", 45.), ("-45°", -45.), ("90°", 90.)] {
                        ui.radio_value(&mut self.set.angle, a, n);
                    }
                    ui.add(egui::DragValue::new(&mut self.set.angle).range(-180.0..=180.).speed(1.).max_decimals(0).suffix("°"));
                });
                kit::row(ui, 74., "Strength", |ui| {
                    kit::slider(ui, egui::Slider::new(&mut self.set.opacity, 2.0..=100.).suffix("%").step_by(1.).max_decimals(0));
                });
                kit::row(ui, 74., "Place", |ui| {
                    nine(ui, &app.s, &mut self.set.place);
                    ui.vertical(|ui| {
                        ui.checkbox(&mut self.set.tile, "Repeat over the page");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut self.set.under, false, "On top");
                            ui.radio_value(&mut self.set.under, true, "Behind the contents");
                        });
                    });
                });
                self.pages.show(ui, &app.s, app.tabs.get(app.now), true);
                replace_box(ui, self.have, &mut self.replace, "watermark");
            });
            ui.add_space(8.);
            let (set, replace) = (self.set.clone(), self.replace);
            let file = self.file.as_ref().map(|f| f.1.clone());
            let name = app.tabs.get(app.now).map_or(String::new(), |t| t.name.clone());
            let key = (bits(&set), replace, self.file.as_ref().map(|f| f.1.rev()));
            self.look.show(ui, app, vec2(220., 330.), key, |d, p| {
                if replace {
                    remove(d, &[p], Mark::Watermark);
                }
                let f = facts(d, &name, 0);
                if let Some(w) = set.mark(d, file.as_ref()) {
                    add_watermark(d, &[p], &w, Mark::Watermark, &f, 0, 1);
                }
            });
        });
        problem(ui, &self.why);
        let ready = if self.set.picture { self.file.is_some() } else { !self.set.words.trim().is_empty() };
        match buttons(ui, &["Put On", "Cancel"], ready) {
            Some(0) => {
                keep("watermark.json", &WaterSet { picture: false, ..self.set.clone() });
                let (set, file) = (self.set.clone(), self.file.as_ref().map(|f| f.1.clone()));
                put(
                    app,
                    &self.pages,
                    &mut self.why,
                    "Watermark",
                    self.replace.then_some(Mark::Watermark),
                    |d, v, f| {
                        if let Some(w) = set.mark(d, file.as_ref()) {
                            add_watermark(d, v, &w, Mark::Watermark, f, 0, v.len());
                        }
                    },
                    0,
                )
            }
            x => x.is_some(),
        }
    }
}

/// Nine places on a page to choose from.
fn nine(ui: &mut Ui, s: &Shared, at: &mut (i8, i8)) {
    let (r, resp) = ui.allocate_exact_size(vec2(48., 60.), Sense::click());
    kit::told(&resp, egui::Role::Button, "Place on the page", false);
    let p = ui.painter();
    p.rect(r, 0., s.look.field, Stroke::new(1., s.look.edge), StrokeKind::Inside);
    let spot = |x: i8, y: i8| pos2(r.center().x + x as f32 * 15., r.center().y - y as f32 * 20.);
    for y in -1..=1 {
        for x in -1..=1 {
            let q = Rect::from_center_size(spot(x, y), vec2(10., 12.));
            let on = *at == (x, y);
            p.rect(q, 0., if on { s.look.accent } else { s.look.bar.0 }, Stroke::new(1., s.look.edge), StrokeKind::Inside);
        }
    }
    if resp.clicked()
        && let Some(m) = resp.interact_pointer_pos()
    {
        let f = |v: f32, n: f32| ((v / n * 3.).floor() as i8 - 1).clamp(-1, 1);
        *at = (f(m.x - r.min.x, r.width()), -f(m.y - r.min.y, r.height()));
    }
    resp.on_hover_text("Where it stands on the page");
}

/// Ask for a picture or PDF whose first page is used. It arrives in `picked_doc`.
pub fn pick(app: &mut App) {
    platform::ask_open(app, Ask::new("Choose a Picture or PDF", &[platform::READABLE]), false, |app, v| {
        let Some(f) = v.into_iter().next() else { return };
        let name = f.name.clone();
        match crate::files::read(&f, "") {
            crate::files::Opened::Doc(d, _) | crate::files::Opened::Made(d) if d.page_count() > 0 => app.s.picked_doc = Some((name, *d)),
            crate::files::Opened::Bad(e) => app.say(&e, true),
            _ => app.say("This file cannot be used here.", true),
        }
    });
}

// ---- Backgrounds -------------------------------------------------------------------------

struct Back {
    color: Option<[f32; 3]>,
    file: Option<(String, Doc)>,
    strength: f32,
    pages: Pages,
    have: bool,
    replace: bool,
    look: Preview,
    why: String,
}
fn behind(d: &mut Doc, v: &[Id], color: Option<[f32; 3]>, file: Option<&Doc>, strength: f32, f: &Facts) {
    if let Some(x) = file {
        let Some(p) = x.page_ids().first().copied() else { return };
        let (w, h) = x.page_size(p);
        let form = d.import_page_form(x, p);
        let m = Watermark { what: Source::Form(form, w, h), fit: Some(1.), angle: 0., opacity: strength / 100., under: true, ..Default::default() };
        add_watermark(d, v, &m, Mark::Background, f, 0, v.len());
    } else if let Some(c) = color {
        // Thinner color on white paper.
        let k = strength / 100.;
        add_background(d, v, c.map(|c| 1. - (1. - c) * k));
    }
}
impl Dialog for Back {
    fn title(&self) -> String {
        "Background".into()
    }
    fn width(&self) -> f32 {
        652.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if let Some(f) = app.s.picked_doc.take() {
            self.file = Some(f);
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(390.);
                let mut pic = self.file.is_some();
                kit::row(ui, 74., "Fill with", |ui| {
                    if ui.radio(!pic, "Color").clicked() {
                        pic = false;
                        self.file = None;
                    }
                    kit::color_button(ui, &app.s, &mut self.color, false, "Color of the background");
                    if ui.radio(pic, "Picture or PDF page").clicked() && !pic {
                        pick(app);
                    }
                });
                if let Some(f) = &self.file {
                    kit::row(ui, 74., "", |ui| {
                        ui.weak(&f.0);
                        if ui.small_button("Choose Another…").clicked() {
                            pick(app);
                        }
                    });
                }
                kit::row(ui, 74., "Strength", |ui| {
                    kit::slider(ui, egui::Slider::new(&mut self.strength, 5.0..=100.).suffix("%").step_by(1.).max_decimals(0));
                });
                self.pages.show(ui, &app.s, app.tabs.get(app.now), true);
                replace_box(ui, self.have, &mut self.replace, "background");
                ui.add_space(4.);
                ui.weak("Pages that bring their own white paper, such as scans, will cover it.");
            });
            ui.add_space(8.);
            let (color, strength, replace) = (self.color, self.strength, self.replace);
            let file = self.file.as_ref().map(|f| f.1.clone());
            let key = (color.map(|c| c.map(f32::to_bits)), strength.to_bits(), replace, file.as_ref().map(|f| f.rev()));
            self.look.show(ui, app, vec2(220., 300.), key, |d, p| {
                if replace {
                    remove(d, &[p], Mark::Background);
                }
                behind(d, &[p], color, file.as_ref(), strength, &Facts::default());
            });
        });
        problem(ui, &self.why);
        match buttons(ui, &["Put On", "Cancel"], true) {
            Some(0) => {
                let (color, strength, file) = (self.color, self.strength, self.file.as_ref().map(|f| f.1.clone()));
                put(app, &self.pages, &mut self.why, "Background", self.replace.then_some(Mark::Background), |d, v, f| behind(d, v, color, file.as_ref(), strength, f), 0)
            }
            x => x.is_some(),
        }
    }
}

// ---- Running numbers ---------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct BatesSet {
    prefix: String,
    suffix: String,
    start: u64,
    digits: usize,
    place: usize,
    face: Face,
    margin: f64,
}
impl Default for BatesSet {
    fn default() -> Self {
        Self { prefix: String::new(), suffix: String::new(), start: 1, digits: 6, place: 5, face: Face::default(), margin: 28. }
    }
}
impl BatesSet {
    fn header(&self) -> Header {
        let mut words: [String; 6] = Default::default();
        words[self.place.min(5)] = "{bates}".into();
        Header { words, look: self.face.look(), margin: [self.margin; 4], mirror: false }
    }
    fn facts(&self, start: u64) -> Facts {
        Facts { start, digits: self.digits, prefix: self.prefix.clone(), suffix: self.suffix.clone(), ..Default::default() }
    }
}

struct Bates {
    set: BatesSet,
    files: crate::batch::Files,
    many: bool,
    look: Preview,
    why: String,
}
impl Dialog for Bates {
    fn title(&self) -> String {
        "Bates Numbering".into()
    }
    fn width(&self) -> f32 {
        702.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(440.);
                ui.label("Numbers every page in one series, so that each can be named for certain.");
                ui.add_space(4.);
                kit::row(ui, 74., "Number", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.set.prefix).hint_text("Before").desired_width(90.)).accessible_name("Words before the number");
                    ui.add(egui::DragValue::new(&mut self.set.start).range(0..=9_999_999_999u64).speed(0.2));
                    ui.add(egui::TextEdit::singleline(&mut self.set.suffix).hint_text("After").desired_width(70.)).accessible_name("Words after the number");
                    ui.label("Digits");
                    ui.add(egui::DragValue::new(&mut self.set.digits).range(1..=15).speed(0.05));
                });
                let first = self.set.facts(self.set.start).fill("{bates}", 0, 1, "");
                kit::row(ui, 74., "", |ui| ui.weak(format!("First page: {first}")));
                kit::row(ui, 74., "Place", |ui| {
                    let names = ["Top left", "Top middle", "Top right", "Bottom left", "Bottom middle", "Bottom right"];
                    kit::combo("place").selected_text(names[self.set.place.min(5)]).width(130.).show_ui(ui, |ui| {
                        for (i, n) in names.iter().enumerate() {
                            ui.selectable_value(&mut self.set.place, i, *n);
                        }
                    });
                    ui.label("Margin");
                    length(ui, &mut self.set.margin, app.s.prefs.unit);
                });
                self.set.face.show(ui, &app.s, true);
                kit::heading(ui, &app.s, "Files");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.many, false, "This document");
                    ui.radio_value(&mut self.many, true, "Several files, one after the other");
                });
                if self.many {
                    self.files.show(ui, app, 150.);
                }
            });
            ui.add_space(8.);
            let set = self.set.clone();
            let nth = app.tabs.get(app.now).map_or(0, |t| t.page());
            self.look.show(ui, app, vec2(220., 330.), bits(&set), |d, p| {
                add_header(d, &[p], &set.header(), Mark::Bates, &set.facts(set.start), nth, nth + 1);
            });
        });
        problem(ui, &self.why);
        let ready = !self.many || !self.files.list.is_empty();
        match buttons(ui, &[if self.many { "Number and Save…" } else { "Number" }, "Cancel"], ready) {
            Some(0) => {
                keep("bates.json", &self.set);
                let set = self.set.clone();
                if self.many {
                    let files = std::mem::take(&mut self.files.list);
                    let a = Ask::new("Folder for the Numbered Files", &[]).within(&app.s.prefs.last_folder.clone());
                    platform::ask_folder(app, a, move |app, dir| many(app, files, dir, set));
                    return true;
                }
                let Some((t, s)) = app.both() else { return true };
                let v = t.doc.page_ids().to_vec();
                let n = v.len();
                t.change("Bates Numbering", Touch::Pages(v.clone()), |d| {
                    remove(d, &v, Mark::Bates);
                    add_header(d, &v, &set.header(), Mark::Bates, &set.facts(set.start), 0, n);
                });
                let last = set.facts(set.start).fill("{bates}", n - 1, n, "");
                s.say(&format!("Numbered up to {last}."), false);
                true
            }
            x => x.is_some(),
        }
    }
}

/// Number many files in one series and save them into a folder.
fn many(app: &mut App, files: Vec<Picked>, dir: PathBuf, set: BatesSet) {
    let mut next = set.start;
    let what = move |d: &mut Doc, _: &mut papermoth_core::render::Painter| -> Result<(), String> {
        let v = d.page_ids().to_vec();
        remove(d, &v, Mark::Bates);
        add_header(d, &v, &set.header(), Mark::Bates, &set.facts(next), 0, v.len());
        next += v.len() as u64;
        Ok(())
    };
    crate::batch::run(app, "Numbering", files, dir, String::new(), what);
}

// ---- Taking them off ---------------------------------------------------------------------

struct Off {
    v: Vec<(Mark, &'static str, usize, bool)>,
}
impl Dialog for Off {
    fn title(&self) -> String {
        "Remove from Pages".into()
    }
    fn width(&self) -> f32 {
        380.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        for (_, n, k, on) in &mut self.v {
            ui.checkbox(on, format!("{n} ({k} page{})", if *k == 1 { "" } else { "s" }));
        }
        match buttons(ui, &["Remove", "Cancel"], self.v.iter().any(|x| x.3)) {
            Some(0) => {
                let Some((t, _)) = app.both() else { return true };
                let p = t.doc.page_ids().to_vec();
                let v = &self.v;
                t.change("Remove Marks", Touch::Pages(p.clone()), |d| {
                    for (m, ..) in v.iter().filter(|x| x.3) {
                        remove(d, &p, *m);
                    }
                });
                true
            }
            x => x.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_there_and_back() {
        let s = HeadSet { first: 7, ..Default::default() };
        let b: HeadSet = serde_json::from_str(&bits(&s)).unwrap();
        assert_eq!(b.first, 7);
        assert_eq!(b.words[4], "Page {page} of {pages}");
        // Settings of an older version have fewer entries.
        let b: WaterSet = serde_json::from_str("{\"words\":\"X\"}").unwrap();
        assert_eq!((b.words.as_str(), b.angle), ("X", 45.));
    }
}
