//! Making files smaller. Every choice shows its size and how it looks before anything is saved.

use crate::app::App;
use crate::dialogs::{Dialog, buttons, problem};
use crate::files::{plain_error, stem, write_doc};
use crate::kit;
use crate::panels::size_text;
use crate::platform::{self, Ask};
use crate::service::{After, Progress, nothing};
use egui::{Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use kurbo::Affine;
use papermoth_core::optimize::{self, Level, Options, Part, Small};
use papermoth_core::render::{Paint, Painter};
use papermoth_core::write::{SaveOptions, Security};
use papermoth_core::{Doc, Id};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

pub fn ask(app: &mut App, simple: bool) {
    let Some(t) = app.tab() else { return };
    if t.doc.is_signed() {
        app.show_dialog(crate::dialogs::Choose::new(
            "This Document Is Signed",
            "A smaller copy is a new file, and the signature is not valid for it. The signed document itself stays as it is.",
            &["Make a Copy", "Cancel"],
            move |app, k| {
                if k == 0 {
                    open(app, simple);
                }
            },
        ));
        return;
    }
    open(app, simple);
}

fn open(app: &mut App, simple: bool) {
    let Some(t) = app.tab() else { return };
    let doc = t.doc.clone();
    let name = stem(&t.name).to_string();
    let before = if doc.is_changed() || doc.file().as_ref().is_empty() { weigh(&doc) } else { doc.file().as_ref().len() };
    if simple {
        let got: Got = Arc::default();
        let prog = work(app, doc.clone(), LEVELS.iter().map(|l| Level::new(l.0, l.1)).collect(), Options::lossless(), got.clone());
        app.show_dialog(Reduce { doc, name, before, got, prog, at: 1, chosen: false, open: false, look: None });
    } else {
        let parts = optimize::audit(&doc);
        let set = platform::read_setting("optimizer.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        app.show_dialog(Optimizer { doc, name, before, parts, set });
    }
}

/// Dots per inch, quality, name, what it is good for.
const LEVELS: [(f64, u8, &str, &str); 3] = [
    (220., 85, "Best quality", "Looks the same, also in print"),
    (150., 75, "Good for most things", "Sharp on the screen, fine on a printer at home"),
    (96., 55, "Smallest", "For sending by email; pictures lose some detail"),
];

struct Done {
    small: Small,
    sizes: Vec<usize>,
}
type Got = Arc<Mutex<Option<Done>>>;

struct Count(usize);
impl std::io::Write for Count {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0 += b.len();
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn anew() -> SaveOptions {
    SaveOptions { rewrite: true, security: Security::Keep, loose: false }
}
/// The size a document will have as a file.
fn weigh(d: &Doc) -> usize {
    let mut c = Count(0);
    let _ = d.save(&mut c, &anew());
    c.0
}

fn work(app: &mut App, doc: Doc, levels: Vec<Level>, o: Options, got: Got) -> Arc<Progress> {
    app.s.service.task("Trying smaller sizes", optimize::steps(&doc), move |_, prog| {
        let step = || {
            prog.step();
            !prog.stopped()
        };
        if let Some(small) = optimize::shrink(&doc, &levels, &o, &step) {
            let sizes = (0..levels.len()).map(|i| weigh(&small.at(i))).collect();
            if let Ok(mut g) = got.lock() {
                *g = Some(Done { small, sizes });
            }
        }
        nothing()
    })
}

struct Look {
    key: (usize, Id),
    before: egui::TextureHandle,
    after: egui::TextureHandle,
}

struct Reduce {
    doc: Doc,
    name: String,
    before: usize,
    got: Got,
    prog: Arc<Progress>,
    at: usize,
    chosen: bool,
    open: bool,
    look: Option<Look>,
}

/// A part of a page around a picture, twice as large as life.
fn crop(p: &mut Painter, d: &Doc, page: Id, pic: Id, size: egui::Vec2, ppp: f64) -> egui::ColorImage {
    let s = p.scene(d, page, true, &Default::default());
    let m = d.page_matrix(page);
    let b = s.items.iter().filter(|i| matches!(i.kind, papermoth_core::content::ItemKind::Image { id: Some(x), .. } if x == pic)).map(|i| m.transform_rect_bbox(i.bbox)).next();
    let b = b.unwrap_or_else(|| {
        let (w, h) = d.page_size(page);
        kurbo::Rect::new(0., 0., w, h)
    });
    let k = 2. * ppp;
    let (w, h) = (size.x as f64 * ppp, size.y as f64 * ppp);
    let c = b.center();
    let at = Affine::translate((w / 2., h / 2.)) * Affine::scale(k) * Affine::translate((-c.x, -c.y));
    crate::service::image(p.draw(d, page, at, w as u16, h as u16, &Paint { notes: false, ..Paint::default() }), false)
}

impl Dialog for Reduce {
    fn title(&self) -> String {
        "Reduce File Size".into()
    }
    fn width(&self) -> f32 {
        560.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let got = self.got.clone();
        let g = got.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(d) = &*g
            && !self.chosen
        {
            // The middle one, unless a finer one is just as small.
            self.chosen = true;
            if d.sizes[0] as f64 <= d.sizes[1] as f64 * 1.05 {
                self.at = 0;
            }
        }
        ui.label(format!("This document is {} now. Choose how much smaller it should be.", size_text(self.before)));
        ui.add_space(8.);
        let look = app.s.look.clone();
        for (i, l) in LEVELS.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::click());
            kit::told(&resp, egui::Role::RadioButton, l.2, self.at == i);
            let on = self.at == i;
            let p = ui.painter();
            let fill = if on { look.pick } else if resp.hovered() { look.hot.0 } else { look.field };
            p.rect(r, 0., fill, Stroke::new(1., if on { look.accent } else { look.edge }), StrokeKind::Inside);
            p.text(r.min + vec2(12., 6.), egui::Align2::LEFT_TOP, l.2, kit::strong(13.5), look.text);
            p.text(r.min + vec2(12., 24.), egui::Align2::LEFT_TOP, l.3, kit::font(12.), look.weak);
            if let Some(d) = &*g {
                let n = d.sizes[i];
                p.text(pos2(r.max.x - 12., r.min.y + 6.), egui::Align2::RIGHT_TOP, size_text(n), kit::strong(13.5), look.text);
                let less = 100. - n as f64 / self.before.max(1) as f64 * 100.;
                let t = if less >= 1. { format!("{less:.0}% smaller") } else { "not smaller".into() };
                p.text(pos2(r.max.x - 12., r.min.y + 24.), egui::Align2::RIGHT_TOP, t, kit::font(12.), look.weak);
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, l.2));
            if resp.clicked() {
                self.at = i;
            }
            ui.add_space(4.);
        }
        ui.add_space(6.);
        let mut worth = false;
        match &*g {
            None => {
                let (n, all) = (self.prog.done.load(Relaxed), self.prog.total.load(Relaxed).max(1));
                ui.add(egui::ProgressBar::new((n as f32 / all as f32).min(1.)).desired_height(14.));
                ui.weak("Working out the size and the look of each…");
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
            }
            Some(d) => {
                worth = d.sizes[self.at] < self.before;
                if let Some((page, pic)) = d.small.show {
                    let key = (self.at, pic);
                    let z = vec2((ui.available_width() - 8.) / 2., 190.);
                    if self.look.as_ref().is_none_or(|l| l.key != key) {
                        let ppp = ui.ctx().pixels_per_point() as f64;
                        let painter = &mut app.s.service.painter;
                        let a = crop(painter, &self.doc, page, pic, z, ppp);
                        let b = crop(painter, &d.small.at(self.at), page, pic, z, ppp);
                        let o = egui::TextureOptions::LINEAR;
                        self.look = Some(Look { key, before: ui.ctx().load_texture("before", a, o), after: ui.ctx().load_texture("after", b, o) });
                    }
                    if let Some(l) = &self.look {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.;
                            for (t, n) in [(&l.before, "Now"), (&l.after, "Afterwards")] {
                                let (r, _) = ui.allocate_exact_size(z, Sense::hover());
                                let p = ui.painter();
                                p.image(t.id(), r, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
                                p.rect_stroke(r, 0., Stroke::new(1., look.edge), StrokeKind::Inside);
                                let g = p.layout_no_wrap(n.into(), kit::strong(12.), look.text);
                                let b = Rect::from_min_size(r.min, g.size() + vec2(12., 6.));
                                p.rect_filled(b, 0., look.panel);
                                p.galley(b.min + vec2(6., 3.), g, look.text);
                            }
                        });
                        ui.weak("The picture that changes most, at twice its size.");
                    }
                } else if worth {
                    ui.weak("The pictures stay exactly as they are. Only the way things are stored changes.");
                } else {
                    ui.label("This document is stored well already. It cannot be made smaller without harm.");
                }
            }
        }
        if !cfg!(target_arch = "wasm32") {
            ui.add_space(4.);
            ui.checkbox(&mut self.open, "Open the smaller document afterwards");
        }
        match buttons(ui, &["Save As…", "Cancel"], worth) {
            Some(0) => {
                if let Some(d) = &*g {
                    save(app, d.small.at(self.at), &self.name, self.before, self.open);
                }
                true
            }
            Some(_) => true,
            None => false,
        }
    }
    fn closed(self: Box<Self>, _: &mut App) {
        self.prog.stop.store(true, Relaxed);
    }
}

fn save(app: &mut App, d: Doc, name: &str, before: usize, open: bool) {
    let a = Ask::new("Save the Smaller Document", &[platform::PDF]).named(&format!("{name} small.pdf")).within(&app.s.prefs.last_folder.clone());
    platform::ask_save(app, a, move |app, p| {
        app.s.service.task("Saving", 0, move |_, _| {
            let r = write_doc(&d, &p, &anew());
            let size = std::fs::metadata(&p).map(|m| m.len() as usize).unwrap_or_else(|_| weigh(&d));
            let p = p.clone();
            Some(Box::new(move |app: &mut App| {
                let n = platform::file_name(&p);
                match r {
                    Ok(_) => {
                        app.say(&format!("Saved {n}: {} instead of {}.", size_text(size), size_text(before)), false);
                        if open {
                            app.open_path(&p);
                        }
                    }
                    Err(e) => app.say(&plain_error(&e, &n), true),
                }
            }) as After)
        });
    });
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Set {
    pictures: bool,
    dpi: f64,
    quality: u8,
    gray: bool,
    cmyk: bool,
    pack: bool,
    merge: bool,
    extras: bool,
    unused: bool,
    tags: bool,
    open: bool,
}
impl Default for Set {
    fn default() -> Self {
        Self { pictures: true, dpi: 150., quality: 75, gray: false, cmyk: true, pack: true, merge: true, extras: true, unused: true, tags: false, open: false }
    }
}

struct Optimizer {
    doc: Doc,
    name: String,
    before: usize,
    parts: Vec<(Part, usize, usize)>,
    set: Set,
}
impl Dialog for Optimizer {
    fn title(&self) -> String {
        "PDF Optimizer".into()
    }
    fn width(&self) -> f32 {
        520.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        kit::heading(ui, &app.s, &format!("What takes up the space ({})", size_text(self.before)));
        let all: usize = self.parts.iter().map(|p| p.1).sum::<usize>().max(1);
        let look = app.s.look.clone();
        for (k, n, c) in self.parts.iter().filter(|p| p.1 * 500 > all) {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 19.), Sense::hover());
            let p = ui.painter();
            p.text(pos2(r.min.x, r.center().y), egui::Align2::LEFT_CENTER, k.title(), kit::font(12.5), look.text);
            let x = r.min.x + 190.;
            let w = r.max.x - x - 130.;
            p.rect_filled(Rect::from_min_size(pos2(x, r.min.y + 4.), vec2(w * *n as f32 / all as f32, 11.)), 0., look.accent);
            p.text(pos2(r.max.x - 48., r.center().y), egui::Align2::RIGHT_CENTER, size_text(*n), kit::font(12.5), look.text);
            p.text(pos2(r.max.x, r.center().y), egui::Align2::RIGHT_CENTER, format!("{:.0}%", *n as f64 / all as f64 * 100.), kit::font(12.5), look.weak);
            resp.on_hover_text(format!("{c} parts"));
        }
        kit::heading(ui, &app.s, "Pictures");
        let s = &mut self.set;
        ui.checkbox(&mut s.pictures, "Make pictures smaller");
        ui.add_enabled_ui(s.pictures, |ui| {
            kit::row(ui, 130., "At most", |ui| {
                ui.add(egui::DragValue::new(&mut s.dpi).range(36.0..=1200.0).max_decimals(0).suffix(" dots per inch"));
            });
            kit::row(ui, 130., "Quality of photos", |ui| {
                kit::slider(ui, egui::Slider::new(&mut s.quality, 10..=100));
            });
            ui.checkbox(&mut s.gray, "Turn colors into shades of gray");
            ui.checkbox(&mut s.cmyk, "Leave pictures in printing colors (CMYK) as they are");
        });
        kit::heading(ui, &app.s, "Without any loss");
        ui.checkbox(&mut s.pack, "Pack everything as tightly as possible");
        ui.checkbox(&mut s.merge, "Keep only one of things that are there several times");
        ui.checkbox(&mut s.unused, "Take out fonts and pictures that no page shows");
        ui.checkbox(&mut s.extras, "Take out small page pictures and private notes of other programs");
        kit::heading(ui, &app.s, "Other");
        ui.checkbox(&mut s.tags, "Take out the tags that screen readers use");
        ui.checkbox(&mut s.open, "Open the smaller document afterwards");
        problem(ui, "");
        match buttons(ui, &["Save As…", "Cancel"], true) {
            Some(0) => {
                if let Ok(b) = serde_json::to_vec(&*s) {
                    platform::write_setting("optimizer.json", &b);
                }
                let o = Options {
                    level: s.pictures.then(|| Level { dpi: s.dpi, quality: s.quality, gray: s.gray, keep_cmyk: s.cmyk }),
                    pack: s.pack,
                    merge: s.merge,
                    extras: s.extras,
                    unused: s.unused,
                    tags: s.tags,
                };
                let (doc, name, before, open) = (self.doc.clone(), self.name.clone(), self.before, s.open);
                app.s.service.task("Making it smaller", optimize::steps(&doc), move |_, prog| {
                    let step = || {
                        prog.step();
                        !prog.stopped()
                    };
                    let levels: Vec<Level> = o.level.iter().cloned().collect();
                    let Some(small) = optimize::shrink(&doc, &levels, &o, &step) else { return nothing() };
                    let d = small.at(0);
                    let size = weigh(&d);
                    let name = name.clone();
                    Some(Box::new(move |app: &mut App| {
                        if size >= before {
                            app.say("This document is stored well already. It cannot be made smaller this way.", false);
                        } else {
                            save(app, d, &name, before, open);
                        }
                    }) as After)
                });
                true
            }
            Some(_) => true,
            None => false,
        }
    }
}
