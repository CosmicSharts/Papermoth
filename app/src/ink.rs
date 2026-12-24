//! The user's own handwriting: drawn with the mouse or a pen, typed in a flowing script, or taken from a photo.

use crate::app::App;
use crate::command::Cmd;
use crate::dialogs::{self, Choose, Dialog, buttons, problem};
use crate::kit;
use crate::platform;
use crate::prefs::MySign;
use egui::{Color32, Event, PointerButton, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use kurbo::{BezPath, Point, Shape};
use papermoth_core::Doc;
use papermoth_core::draw::{Pen, thin_out};
use papermoth_core::fonts::{Align, Font, Laid};
use papermoth_core::images::Pixels;
use papermoth_core::render::Paint;
use std::hash::{Hash, Hasher};

/// The signatures that are kept, to place one or to make another.
pub fn ask(app: &mut App) {
    if app.s.prefs.signs.is_empty() {
        return make(app, false);
    }
    app.show_dialog(Mine { at: 0, tex: vec![] });
}
pub fn make(app: &mut App, initials: bool) {
    let name = app.s.prefs.author.clone();
    app.show_dialog(Make {
        card: 0,
        initials,
        strokes: vec![],
        down: false,
        width: 2.2,
        ink: 0,
        name: if initials { name.split_whitespace().filter_map(|w| w.chars().next()).collect() } else { name },
        fonts: None,
        font: 0,
        photo: None,
        clean: 0.5,
        tex: None,
        focus: false,
        why: String::new(),
    });
}

const INKS: [([f32; 3], &str); 3] = [([0.05, 0.05, 0.08], "Black"), ([0.06, 0.16, 0.52], "Blue"), ([0.55, 0.05, 0.08], "Red")];

/// The picture of a one-page file, for the screen.
fn picture(app: &mut App, d: &Doc, fit: egui::Vec2) -> Option<(egui::TextureHandle, egui::Vec2)> {
    let p = *d.page_ids().first()?;
    let (w, h) = d.page_size(p);
    let k = (fit.x as f64 / w.max(1.)).min(fit.y as f64 / h.max(1.));
    let t = app.s.service.painter.whole(d, p, k * app.s.ctx.pixels_per_point() as f64, &Paint { paper: false, ..Default::default() });
    let t = app.s.ctx.load_texture("handwriting", crate::service::image(t, false), egui::TextureOptions::LINEAR);
    Some((t, vec2((w * k) as f32, (h * k) as f32)))
}
fn show(ui: &Ui, area: Rect, t: &(egui::TextureHandle, egui::Vec2)) {
    ui.painter().image(t.0.id(), Rect::from_center_size(area.center(), t.1), Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
}

// ---- The list ----------------------------------------------------------------------------

struct Mine {
    at: usize,
    tex: Vec<Option<(egui::TextureHandle, egui::Vec2)>>,
}
impl Dialog for Mine {
    fn title(&self) -> String {
        "My Signatures".into()
    }
    fn width(&self) -> f32 {
        430.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        const H: f32 = 74.;
        let v = app.s.prefs.signs.clone();
        if self.tex.len() != v.len() {
            self.at = v.len().saturating_sub(1).min(if self.tex.is_empty() { self.at } else { usize::MAX });
            self.tex = v.iter().map(|m| app.s.stamp_file(&m.file).and_then(|d| picture(app, &d, vec2(250., H - 16.)))).collect();
        }
        if v.is_empty() {
            ui.label("You have no signature yet.");
        }
        let mut place = false;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), H * 3.5), Sense::hover());
        ui.painter().rect(area, 0., Color32::WHITE, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
        ScrollArea::vertical().auto_shrink([false, false]).show(&mut inner, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            for (i, m) in v.iter().enumerate() {
                let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::click());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == self.at, &m.name));
                if i == self.at {
                    ui.painter().rect_filled(q, 0., Color32::from_rgb(214, 230, 250));
                }
                crate::theme::hline(ui.painter(), q.x_range(), q.max.y, Color32::from_gray(225));
                if let Some(t) = &self.tex[i] {
                    show(ui, Rect::from_min_max(q.min, pos2(q.max.x - 110., q.max.y)), t);
                }
                app.s.piece(ui.painter(), &m.name, false, 11.5, 100., Color32::from_gray(90)).middle(ui.painter(), q.max.x - 106., q.center().y);
                if r.clicked() {
                    self.at = i;
                }
                place |= r.double_clicked();
            }
        });
        ui.add_space(6.);
        ui.horizontal(|ui| {
            if ui.button("New Signature…").clicked() {
                make(app, false);
            }
            if ui.button("New Initials…").clicked() {
                make(app, true);
            }
            if ui.add_enabled(self.at < v.len(), egui::Button::new("Delete")).clicked() {
                let (file, name) = (v[self.at].file.clone(), v[self.at].name.clone());
                app.show_dialog(Choose::new("Delete Signature", &format!("Delete “{name}” from your signatures? Documents that have it already keep it."), &["Delete", "Cancel"], move |app, k| {
                    if k == 0 {
                        app.s.prefs.signs.retain(|s| s.file != file);
                        app.s.stamp_files.remove(&file);
                    }
                }));
            }
        });
        let ready = self.at < v.len() && app.tabs.get(app.now).is_some();
        match buttons(ui, &["Place on Page", "Close"], ready) {
            Some(0) => place = true,
            Some(_) => return true,
            None => {}
        }
        if place && ready {
            app.s.cmds.push(Cmd::MySign(self.at as u8));
            app.say("Click where the signature should go. You can move and resize it afterwards.", false);
        }
        place && ready
    }
}

// ---- Making one --------------------------------------------------------------------------

/// Fonts that look written by hand, the best first.
const SCRIPTS: [&str; 34] = [
    "Snell Roundhand", "Savoye LET", "SignPainter", "Brush Script MT", "Apple Chancery", "Bradley Hand", "Noteworthy", "Zapfino", "Segoe Script",
    "Lucida Handwriting", "Edwardian Script ITC", "French Script MT", "Freestyle Script", "Kunstler Script", "Mistral", "Vivaldi", "Vladimir Script",
    "Rage Italic", "Ink Free", "Gabriola", "Segoe Print", "Z003", "URW Chancery L", "Dancing Script", "Great Vibes", "Allura", "Pacifico", "Sacramento",
    "Diwan Thuluth", "Farah", "Aldhabi", "Arabic Typesetting", "KufiStandardGK", "Trattatello",
];

/// A point of the pen, with how thick the line is there.
type Dot = (Pos2, f32);

struct Make {
    card: usize,
    initials: bool,
    strokes: Vec<Vec<Dot>>,
    down: bool,
    width: f32,
    ink: usize,
    name: String,
    fonts: Option<Vec<String>>,
    font: usize,
    photo: Option<Pixels>,
    clean: f32,
    tex: Option<(u64, Option<(egui::TextureHandle, egui::Vec2)>)>,
    focus: bool,
    why: String,
}

/// The outline of a pen line: discs along the way and what lies between them, all turned the same way round.
fn body(v: &[Dot], k: f64) -> BezPath {
    let mut out = BezPath::new();
    // Even steps along a smooth line through the points.
    let p: Vec<Point> = v.iter().map(|d| Point::new(d.0.x as f64, d.0.y as f64)).collect();
    let mut at: Vec<(Point, f64)> = vec![];
    let n = p.len();
    if n == 0 {
        return out;
    }
    at.push((p[0], v[0].1 as f64));
    for i in 0..n - 1 {
        let (a, b, c, d) = (p[i.saturating_sub(1)], p[i], p[i + 1], p[(i + 2).min(n - 1)]);
        let steps = ((c - b).length() / 1.6).ceil().clamp(1., 60.) as usize;
        let curve = kurbo::CubicBez::new(b, b + (c - a) / 6., c - (d - b) / 6., c);
        for s in 1..=steps {
            let t = s as f64 / steps as f64;
            at.push((kurbo::ParamCurve::eval(&curve, t), v[i].1 as f64 * (1. - t) + v[i + 1].1 as f64 * t));
        }
    }
    for (i, (q, w)) in at.iter().enumerate() {
        let r = w * k / 2.;
        out.extend(kurbo::Circle::new(*q, r.max(0.1)).path_elements(0.02));
        if let Some((o, u)) = at.get(i + 1) {
            let d = *o - *q;
            let l = d.length();
            if l < 1e-3 {
                continue;
            }
            let side = kurbo::Vec2::new(-d.y, d.x) / l;
            let (a, b) = (side * r, side * (u * k / 2.));
            let mut quad = BezPath::new();
            // The same way round as the discs.
            quad.move_to(*q + a);
            quad.line_to(*q - a);
            quad.line_to(*o - b);
            quad.line_to(*o + b);
            quad.close_path();
            out.extend(if quad.area() < 0. { quad.reverse_subpaths() } else { quad });
        }
    }
    out
}

/// A page just as large as what is on it.
fn page(shape: &BezPath, color: [f32; 3]) -> Doc {
    let b = shape.bounding_box().inflate(2., 2.);
    let mut d = Doc::blank();
    let p = d.insert_blank(0, b.width().max(4.), b.height().max(4.));
    let mut pen = Pen::new();
    // Drawn from the top down, stored from the bottom up.
    pen.save().turn(kurbo::Affine::new([1., 0., 0., -1., -b.x0, b.y1])).fill(color).shape(shape).paint(true, false).restore();
    let form = pen.form(kurbo::Rect::new(0., 0., b.width(), b.height()));
    let form = d.add(form);
    d.stamp_page(p, form, kurbo::Affine::IDENTITY, false, None);
    d
}

fn typed(name: &str, family: &str, color: [f32; 3]) -> Doc {
    let font = Font::pick(family, false, family.is_empty());
    let l = Laid::new(name, &font, 40., f64::INFINITY, Align::Left, 1.);
    // Long strokes of such fonts reach out of their line.
    let (w, h, pad) = (l.widest(), l.size * (font.ascent() - font.descent()), 14.);
    let mut d = Doc::blank();
    let p = d.insert_blank(0, w + 2. * pad, h + 2. * pad);
    let mut pen = Pen::new();
    pen.fill(color).text(&mut d, &l, name, pad, pad - font.descent() * l.size);
    let form = pen.form(kurbo::Rect::new(0., 0., w + 2. * pad, h + 2. * pad));
    let form = d.add(form);
    d.stamp_page(p, form, kurbo::Affine::IDENTITY, false, None);
    d
}

/// Take the paper away from a photo of handwriting: only the ink stays.
pub fn lift_ink(p: &Pixels, clean: f32, color: Option<[f32; 3]>) -> Option<Pixels> {
    let (w, h) = (p.w as usize, p.h as usize);
    if w < 4 || h < 4 {
        return None;
    }
    let gray: Vec<f32> = p.data.chunks_exact(p.n).map(|c| match p.n {
        1 => c[0] as f32,
        n => {
            let l = 0.3 * c[0] as f32 + 0.59 * c[1] as f32 + 0.11 * c[2] as f32;
            // Clear parts count as paper.
            if n == 4 { l * c[3] as f32 / 255. + 255. - c[3] as f32 } else { l }
        }
    }).collect();
    // How bright the paper is around each place: the brightest part of each cell, evened out.
    let cell = (w.max(h) / 24).max(8);
    let (cw, ch) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut paper = vec![0f32; cw * ch];
    for cy in 0..ch {
        for cx in 0..cw {
            let mut v: Vec<f32> = vec![];
            for y in (cy * cell..((cy + 1) * cell).min(h)).step_by(2) {
                for x in (cx * cell..((cx + 1) * cell).min(w)).step_by(2) {
                    v.push(gray[y * w + x]);
                }
            }
            v.sort_by(f32::total_cmp);
            paper[cy * cw + cx] = v.get(v.len() * 85 / 100).copied().unwrap_or(255.);
        }
    }
    for _ in 0..2 {
        let old = paper.clone();
        for cy in 0..ch {
            for cx in 0..cw {
                let mut m = 0f32;
                let mut n = 0.;
                for y in cy.saturating_sub(1)..(cy + 2).min(ch) {
                    for x in cx.saturating_sub(1)..(cx + 2).min(cw) {
                        m += old[y * cw + x];
                        n += 1.;
                    }
                }
                paper[cy * cw + cx] = (m / n).max(old[cy * cw + cx] * 0.9);
            }
        }
    }
    let bright = |x: usize, y: usize| {
        let (fx, fy) = ((x as f32 / cell as f32 - 0.5).max(0.), (y as f32 / cell as f32 - 0.5).max(0.));
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(cw - 1), (y0 + 1).min(ch - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let g = |x: usize, y: usize| paper[y.min(ch - 1) * cw + x.min(cw - 1)];
        (g(x0, y0) * (1. - tx) + g(x1, y0) * tx) * (1. - ty) + (g(x0, y1) * (1. - tx) + g(x1, y1) * tx) * ty
    };
    // Ink is so much darker than its paper.
    let (lo, hi) = (0.06 + clean * 0.24, 0.22 + clean * 0.4);
    let mut alpha = vec![0u8; w * h];
    let (mut rows, mut cols) = (vec![0u32; h], vec![0u32; w]);
    for y in 0..h {
        for x in 0..w {
            let b = bright(x, y).max(40.);
            let dark = 1. - gray[y * w + x] / b;
            let t = ((dark - lo) / (hi - lo)).clamp(0., 1.);
            let a = t * t * (3. - 2. * t);
            alpha[y * w + x] = (a * 255.) as u8;
            if a > 0.5 {
                rows[y] += 1;
                cols[x] += 1;
            }
        }
    }
    // Cut to where the writing is; single specks do not count.
    let few = |n: usize| (n / 400).max(1) as u32;
    let span = |v: &[u32], n: u32| Some((v.iter().position(|x| *x > n)?, v.iter().rposition(|x| *x > n)?));
    let ((x0, x1), (y0, y1)) = (span(&cols, few(h))?, span(&rows, few(w))?);
    let m = 4;
    let (x0, y0, x1, y1) = (x0.saturating_sub(m), y0.saturating_sub(m), (x1 + m).min(w - 1), (y1 + m).min(h - 1));
    let (nw, nh) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut data = Vec::with_capacity(nw * nh * 4);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let i = y * w + x;
            let c: [u8; 3] = match color {
                Some(c) => c.map(|v| (v * 255.) as u8),
                None if p.n == 1 => [p.data[i] / 2; 3],
                None => {
                    // Edges mix ink with paper; darker is nearer to the ink itself.
                    let q = &p.data[i * p.n..];
                    std::array::from_fn(|k| (q[k] as f32 * 0.8) as u8)
                }
            };
            data.extend(c);
            data.push(alpha[i]);
        }
    }
    Some(Pixels { w: nw as u32, h: nh as u32, n: 4, data })
}

fn photo_page(p: &Pixels) -> Doc {
    let mut d = Doc::blank();
    let k = 200. / p.w.max(1) as f64;
    let (w, h) = (200., p.h as f64 * k);
    let page = d.insert_blank(0, w, h);
    let id = d.add_pixels(p);
    let mut pen = Pen::new();
    pen.save().turn(kurbo::Affine::new([w, 0., 0., h, 0., 0.])).object(id).restore();
    let form = pen.form(kurbo::Rect::new(0., 0., w, h));
    let form = d.add(form);
    d.stamp_page(page, form, kurbo::Affine::IDENTITY, false, None);
    d
}

impl Make {
    /// What is made so far, as a page of its own.
    fn result(&self) -> Option<Doc> {
        let ink = INKS.get(self.ink).map(|i| i.0);
        match self.card {
            0 => {
                let mut b = BezPath::new();
                for s in &self.strokes {
                    b.extend(body(s, self.width as f64));
                }
                (!b.elements().is_empty()).then(|| page(&b, ink.unwrap_or(INKS[0].0)))
            }
            1 => {
                let n = self.name.trim();
                let f = self.fonts.as_ref().and_then(|f| f.get(self.font)).map_or("", String::as_str);
                (!n.is_empty()).then(|| typed(n, f, ink.unwrap_or(INKS[0].0)))
            }
            _ => Some(photo_page(&lift_ink(self.photo.as_ref()?, self.clean, ink)?)),
        }
    }

    fn draw(&mut self, ui: &mut Ui, app: &mut App) {
        ui.label(if self.initials { "Write your initials here with the mouse, a pen or a finger." } else { "Write your name here with the mouse, a pen or a finger." });
        ui.add_space(4.);
        let (area, r) = ui.allocate_exact_size(vec2(ui.available_width(), 190.), Sense::click_and_drag());
        let p = ui.painter_at(area);
        p.rect(area, 0., Color32::WHITE, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
        let y = area.max.y - 48.;
        p.line_segment([pos2(area.min.x + 24., y), pos2(area.max.x - 24., y)], Stroke::new(1., Color32::from_gray(205)));
        for d in [-4f32, 4.] {
            p.line_segment([pos2(area.min.x + 24., y - 14. - d), pos2(area.min.x + 32., y - 14. + d)], Stroke::new(1., Color32::from_gray(190)));
        }
        let r = r.on_hover_cursor(egui::CursorIcon::Crosshair);
        // Every single move counts, also when several come between two pictures.
        let (events, dt, force) = ui.input(|i| (i.events.clone(), i.stable_dt.max(0.001), i.raw.events.iter().rev().find_map(|e| if let Event::Touch { force, .. } = e { *force } else { None })));
        let moves = events.iter().filter(|e| matches!(e, Event::PointerMoved(_))).count().max(1) as f32;
        for e in events {
            match e {
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if area.contains(pos) && r.contains_pointer() => {
                    self.down = true;
                    self.strokes.push(vec![(pos - area.min.to_vec2(), 0.75)]);
                }
                Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } => self.down = false,
                Event::PointerMoved(q) if self.down => {
                    let q = area.clamp(q) - area.min.to_vec2();
                    if let Some(s) = self.strokes.last_mut()
                        && let Some(l) = s.last().copied()
                        && l.0.distance(q) > 0.7
                    {
                        // Quick strokes are thin, slow ones thick, as with a real pen.
                        let speed = l.0.distance(q) * moves / dt;
                        let want = match force {
                            Some(f) => 0.35 + f * 1.1,
                            None => (1.3 - speed / 1600.).clamp(0.4, 1.25),
                        };
                        s.push((q, l.1 + (want - l.1) * 0.28));
                    }
                }
                _ => {}
            }
        }
        let color = kit::color32(INKS.get(self.ink).unwrap_or(&INKS[0]).0);
        for s in &self.strokes {
            for w in s.windows(2) {
                let t = (w[0].1 + w[1].1) / 2. * self.width;
                p.line_segment([w[0].0 + area.min.to_vec2(), w[1].0 + area.min.to_vec2()], Stroke::new(t, color));
                p.circle_filled(w[1].0 + area.min.to_vec2(), t / 2., color);
            }
            if let [d] = s[..] {
                p.circle_filled(d.0 + area.min.to_vec2(), self.width * 0.6, color);
            }
        }
        ui.add_space(6.);
        ui.horizontal(|ui| {
            if kit::push_if(ui, !self.strokes.is_empty(), "Undo Stroke").clicked() {
                self.strokes.pop();
            }
            if kit::push_if(ui, !self.strokes.is_empty(), "Clear").clicked() {
                self.strokes.clear();
            }
            ui.add_space(10.);
            ui.label("Pen");
            kit::slider(ui, egui::Slider::new(&mut self.width, 0.8..=6.).show_value(false)).accessible_name("Pen");
        });
    }

    fn words(&mut self, ui: &mut Ui, app: &mut App) {
        let r = kit::entry(ui, 50., "Name", &mut self.name);
        dialogs::first(ui, &r, &mut self.focus);
        ui.add_space(6.);
        let fonts = self.fonts.get_or_insert_with(|| {
            let have = papermoth_core::fonts::library().families();
            let mut v: Vec<String> = SCRIPTS.iter().filter(|s| have.iter().any(|h| h == *s)).map(|s| s.to_string()).collect();
            if v.is_empty() {
                v.push(String::new());
            }
            v
        }).clone();
        self.font = self.font.min(fonts.len() - 1);
        const H: f32 = 62.;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 200.), Sense::hover());
        ui.painter().rect(area, 0., Color32::WHITE, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
        let (name, ink) = (self.name.trim().to_string(), INKS.get(self.ink).unwrap_or(&INKS[0]).0);
        crate::kit::rows(&mut inner, ScrollArea::vertical().auto_shrink([false, false]), H, fonts.len(), |ui, rows| {
            ui.spacing_mut().item_spacing.y = 0.;
            for i in rows {
                let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::click());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == self.font, &fonts[i]));
                if i == self.font {
                    ui.painter().rect_filled(q, 0., Color32::from_rgb(214, 230, 250));
                }
                if !name.is_empty() {
                    let mut h = rustc_hash::FxHasher::default();
                    (&name, self.ink).hash(&mut h);
                    let (id, key) = (ui.scope_id().with(("script", i)), h.finish());
                    type Shot = (u64, egui::TextureHandle, egui::Vec2);
                    let have = ui.data(|d| d.get_temp::<Shot>(id)).filter(|s| s.0 == key);
                    let shot = have.or_else(|| {
                        let t = picture(app, &typed(&name, &fonts[i], ink), vec2(q.width() - 20., H - 6.))?;
                        let s = (key, t.0, t.1);
                        ui.data_mut(|d| d.insert_temp::<Shot>(id, s.clone()));
                        Some(s)
                    });
                    if let Some(s) = shot {
                        show(ui, q, &(s.1, s.2));
                    }
                }
                if r.clicked() {
                    self.font = i;
                }
            }
        });
    }

    fn photo(&mut self, ui: &mut Ui, app: &mut App) {
        if let Some((_, d)) = app.s.picked_doc.take()
            && let Some(p) = d.page_ids().first().copied()
        {
            // Scans and photos can be huge; this much is plenty.
            let (w, h) = d.page_size(p);
            let k = 1500. / w.max(h).max(1.);
            let t = app.s.service.painter.whole(&d, p, k, &Paint::default());
            let data = t.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
            self.photo = Some(Pixels { w: t.w as u32, h: t.h as u32, n: 3, data });
            self.tex = None;
        }
        ui.label("Sign on white paper with a dark pen, and take a photo or scan it. Papermoth takes the paper away.");
        ui.add_space(4.);
        let (area, r) = ui.allocate_exact_size(vec2(ui.available_width(), 180.), Sense::click());
        ui.painter().rect(area, 0., Color32::WHITE, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
        let mut h = rustc_hash::FxHasher::default();
        (self.clean.to_bits(), self.ink, self.photo.as_ref().map(|p| p.data.len())).hash(&mut h);
        let key = h.finish();
        if self.tex.as_ref().is_none_or(|t| t.0 != key) {
            let t = self.result().and_then(|d| picture(app, &d, area.size() - vec2(30., 24.)));
            self.tex = Some((key, t));
        }
        match &self.tex {
            Some((_, Some(t))) => show(ui, area, t),
            _ => {
                let t = if self.photo.is_some() { "No writing was found in this picture. Try the slider, or another picture." } else { "Click to choose a picture" };
                ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, t, kit::font(13.), Color32::from_gray(120));
            }
        }
        if r.clicked() {
            choose(app);
        }
        ui.add_space(6.);
        ui.horizontal(|ui| {
            if ui.button("Choose a Picture…").clicked() {
                choose(app);
            }
            ui.add_space(10.);
            ui.label("Clean up");
            ui.add_enabled_ui(self.photo.is_some(), |ui| kit::slider(ui, egui::Slider::new(&mut self.clean, 0. ..=1.).show_value(false)).accessible_name("Clean up"));
        });
    }
}

fn choose(app: &mut App) {
    crate::marks::pick(app);
}

impl Dialog for Make {
    fn title(&self) -> String {
        if self.initials { "New Initials".into() } else { "New Signature".into() }
    }
    fn width(&self) -> f32 {
        540.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if app.s.picked_doc.is_some() {
            self.card = 2;
        }
        if kit::cards(ui, &app.s, &mut self.card, &["Draw", "Type", "Picture"]) {
            self.focus = false;
            self.tex = None;
        }
        // The same height on every card, so that nothing jumps.
        let top = ui.cursor().min.y;
        match self.card {
            0 => self.draw(ui, app),
            1 => self.words(ui, app),
            _ => self.photo(ui, app),
        }
        let used = ui.cursor().min.y - top;
        ui.add_space((252. - used).max(0.));
        ui.horizontal(|ui| {
            ui.label("Ink");
            for (i, k) in INKS.iter().enumerate() {
                ui.radio_value(&mut self.ink, i, k.1);
            }
            if self.card == 2 {
                ui.radio_value(&mut self.ink, INKS.len(), "As in the picture");
            } else {
                self.ink = self.ink.min(INKS.len() - 1);
            }
        });
        problem(ui, &self.why);
        let ready = match self.card {
            0 => !self.strokes.is_empty(),
            1 => !self.name.trim().is_empty(),
            _ => matches!(&self.tex, Some((_, Some(_)))),
        };
        match buttons(ui, &["Save", "Cancel"], ready) {
            Some(0) => {
                // Fewer points draw the same line.
                for s in &mut self.strokes {
                    let p: Vec<Point> = s.iter().map(|d| Point::new(d.0.x as f64, d.0.y as f64)).collect();
                    let keep = thin_out(&p, 0.12);
                    let mut k = 0;
                    s.retain(|d| {
                        let same = keep.get(k).is_some_and(|q| (q.x - d.0.x as f64).abs() < 1e-6 && (q.y - d.0.y as f64).abs() < 1e-6);
                        k += same as usize;
                        same
                    });
                }
                let Some(d) = self.result() else {
                    self.why = "There is nothing to save yet.".into();
                    return false;
                };
                let file = format!("signature-{:016x}.pdf", u64::from_le_bytes(papermoth_core::crypt::random::<8>()));
                platform::write_setting(&file, &d.to_bytes(&Default::default()));
                let what = if self.initials { "Initials" } else { "Signature" };
                let n = app.s.prefs.signs.iter().filter(|s| s.initials == self.initials).count();
                let name = if n == 0 { what.to_string() } else { format!("{what} {}", n + 1) };
                app.s.prefs.signs.push(MySign { name, file, initials: self.initials });
                // At hand at once, unless another window asked for it.
                if app.under.is_empty() && app.tab().is_some() {
                    app.s.cmds.push(Cmd::MySign(app.s.prefs.signs.len() as u8 - 1));
                    app.say("Click where the signature should go. You can move and resize it afterwards.", false);
                }
                true
            }
            Some(_) => true,
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_goes_and_ink_stays() {
        // Uneven light, a dark line, and a speck of dust.
        let (w, h) = (240usize, 120usize);
        let mut data = vec![];
        for y in 0..h {
            for x in 0..w {
                let paper = 235. - x as f32 * 0.35 - y as f32 * 0.2;
                let ink = (40..200).contains(&x) && (58..63).contains(&y);
                let dust = x == 230 && y == 5;
                let v = if ink { [30u8, 40, 120] } else if dust { [90; 3] } else { [paper as u8; 3] };
                data.extend(v);
            }
        }
        let p = Pixels { w: w as u32, h: h as u32, n: 3, data };
        let q = lift_ink(&p, 0.5, None).unwrap();
        assert!((160..=172).contains(&q.w) && (5..=14).contains(&q.h), "{} x {}", q.w, q.h);
        let mid = &q.data[(q.h as usize / 2 * q.w as usize + q.w as usize / 2) * 4..][..4];
        assert!(mid[3] > 240 && mid[2] > mid[0], "{mid:?}");
        assert!(q.data[3] < 20, "the paper must be clear");
        // Nothing written, nothing found.
        assert!(lift_ink(&Pixels { w: 60, h: 60, n: 1, data: vec![240; 3600] }, 0.5, None).is_none());
    }

    #[test]
    fn drawn_line_has_a_body() {
        let v: Vec<Dot> = (0..20).map(|i| (pos2(10. + i as f32 * 5., 40. + (i as f32 * 0.7).sin() * 12.), 1.)).collect();
        let b = body(&v, 3.);
        let r = b.bounding_box();
        assert!(r.width() > 95. && r.width() < 100. && r.height() < 30., "{r:?}");
        // Inside the line the winding is never zero.
        for (p, _) in &v {
            assert_ne!(b.winding(Point::new(p.x as f64, p.y as f64)), 0);
        }
        let d = page(&b, [0., 0., 0.]);
        assert_eq!(d.page_count(), 1);
        let e = Doc::open(d.to_bytes(&Default::default()), "").unwrap();
        assert_eq!(e.page_count(), 1);
    }
}
