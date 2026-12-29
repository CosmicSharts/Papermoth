//! Writing on the page itself: text boxes, the typewriter, form fields, and words of the page.

use crate::app::Shared;
use crate::tab::{Ghost, Tab};
use crate::view::PageAt;
use crate::words::{Out, Rules, Writing, hold_keys, writing_at};
use egui::{Color32, Rect, Shape, Stroke, Ui, pos2, vec2};
use kurbo::{Affine, Point};
use papermoth_core::Id;
use papermoth_core::annots::Annot;
use papermoth_core::fonts::{Align, Font, Laid};

pub enum What {
    /// A text box; a new one is not in the document yet.
    Note(Box<Annot>, bool),
    /// A form field by name, and the place it is shown in.
    Field(String, Id),
    /// Words of the page.
    Text(Box<crate::content_edit::TextEditing>),
}

pub struct Edit {
    pub page: usize,
    pub page_id: Id,
    pub what: What,
    pub w: Writing,
    /// The words before, to see whether anything changed.
    pub was: String,
    /// The last words that the field's own rules accept.
    pub was_ok: String,
    pub font: Font,
    pub size: f64,
    pub color: [f32; 3],
    pub align: Align,
    pub spacing: f64,
    /// From the top left of the words, y going down, to the page.
    pub m: Affine,
    pub width: f64,
    pub height: f64,
    pub multi: bool,
    pub max: Option<usize>,
    pub cells: Option<usize>,
    pub secret: bool,
    pub paper: Option<[f32; 3]>,
    /// The paper reaches this far around the words.
    pub pad: f64,
    pub edge: Option<([f32; 3], f64)>,
    /// The box follows the words: in width when it has none of its own, and in height.
    pub free: bool,
    pub fresh: bool,
    pub refuse: Option<(String, f64)>,
    /// The frame is being pulled.
    pub hold: Option<Hold>,
    /// How the box was before each pull, for Undo.
    pub before: Vec<Before>,
    tex: Option<(u64, egui::TextureHandle, Rect)>,
    slide: f64,
}

/// The box as it was, and the words it had then.
pub struct Before {
    pub words: String,
    pub m: Affine,
    pub width: f64,
    pub height: f64,
    pub block: Option<Box<papermoth_core::blocks::Block>>,
}

/// A side, corner or the grip of a box that the mouse holds.
pub struct Hold {
    part: u8,
    from: Point,
    start: egui::Pos2,
    going: bool,
    m: Affine,
    width: f64,
    height: f64,
}

impl Hold {
    /// Pressed, but not pulled so far.
    pub fn still(&self) -> bool {
        !self.going
    }
}

/// What a pull makes of a box.
pub struct Pulled {
    pub m: Affine,
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// The first of this pull.
    pub begins: bool,
}

/// Sides and corners by number, clockwise from the top left; and the grip that moves the box.
const PARTS: [(&str, f64, f64); 8] = [
    ("Top Left Corner", 0., 0.), ("Top Edge", 0.5, 0.), ("Top Right Corner", 1., 0.), ("Right Edge", 1., 0.5),
    ("Bottom Right Corner", 1., 1.), ("Bottom Edge", 0.5, 1.), ("Bottom Left Corner", 0., 1.), ("Left Edge", 0., 0.5),
];
const GRIP: u8 = 8;

/// Where the parts are on the screen.
fn part_spot(to: Affine, r: kurbo::Rect, part: usize) -> egui::Pos2 {
    let (_, x, y) = PARTS[part];
    let q = to * Point::new(r.x0 + r.width() * x, r.y0 + r.height() * y);
    pos2(q.x as f32, q.y as f32)
}
fn grip(p: Rect, to: Affine, r: kurbo::Rect) -> Rect {
    // Above the corner, or inside of the window when there is no room.
    let (a, d) = (part_spot(to, r, 0), part_spot(to, r, 6));
    let up = (a - d).normalized();
    let c = a + up * 15.;
    let c = if p.shrink(9.).contains(c) { c } else { d - up * 15. };
    Rect::from_center_size(c, vec2(18., 18.))
}

/// The box around words can be pulled at its sides and corners, and moved by its grip.
/// `r` is the frame as it is seen, in the measure of the words; `least` the smallest width and height.
#[allow(clippy::too_many_arguments)]
pub fn frame(ui: &Ui, page: usize, at: &PageAt, hold: &mut Option<Hold>, now: (Affine, f64, f64), r: kurbo::Rect, least: (f64, f64), sizes: bool) -> Option<Pulled> {
    let to = at.m * now.0;
    let mut spots: Vec<(u8, Rect)> = vec![];
    if sizes {
        // The whole side can be taken, if it runs straight.
        for (i, a, b) in [(1, 0, 2), (3, 2, 4), (5, 6, 4), (7, 0, 6)] {
            let (a, b) = (part_spot(to, r, a), part_spot(to, r, b));
            let straight = (a.x - b.x).abs() < 1. || (a.y - b.y).abs() < 1.;
            let q = if straight { Rect::from_two_pos(a, b).expand(4.) } else { Rect::from_center_size(a.lerp(b, 0.5), vec2(11., 11.)) };
            spots.push((i, q));
        }
        spots.extend([0, 2, 4, 6].map(|i| (i, Rect::from_center_size(part_spot(to, r, i as usize), vec2(12., 12.)))));
    }
    spots.push((GRIP, grip(ui.clip_rect(), to, r)));
    let mid = part_spot(to, r, 0).lerp(part_spot(to, r, 4), 0.5);
    let mut out = None;
    for (part, q) in spots {
        let resp = ui.interact(q, id(page).with(("frame", part)), egui::Sense::drag());
        let name = if part == GRIP { "Move Text Box".to_string() } else { format!("Text Box: {}", PARTS[part as usize].0) };
        crate::kit::told(&resp, egui::Role::Button, &name, false);
        let held = hold.as_ref().is_some_and(|h| h.part == part);
        if resp.hovered() && hold.is_none() || held {
            ui.ctx().set_cursor_icon(if part == GRIP {
                egui::CursorIcon::Move
            } else {
                let d = if part % 2 == 0 { q.center() - mid } else { part_spot(to, r, part as usize) - part_spot(to, r, (part as usize + 4) % 8) };
                let (x, y) = if part % 2 == 0 { (d.x.signum(), d.y.signum()) } else { (d.x, d.y) };
                if part % 2 == 1 {
                    if x.abs() > y.abs() { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical }
                } else if x * y > 0. {
                    egui::CursorIcon::ResizeNwSe
                } else {
                    egui::CursorIcon::ResizeNeSw
                }
            });
        }
        let Some(h) = resp.interact_pointer_pos() else { continue };
        if hold.is_none() && ui.input(|i| i.pointer.primary_pressed()) {
            let q = to.inverse() * Point::new(h.x as f64, h.y as f64);
            *hold = Some(Hold { part, from: q, start: h, going: false, m: now.0, width: now.1, height: now.2 });
        }
        let Some(k) = hold.as_mut().filter(|k| k.part == part) else { continue };
        let begins = !k.going && (h - k.start).length() > 3.;
        k.going |= begins;
        if !k.going {
            continue;
        }
        let mut d = (at.m * k.m).inverse() * Point::new(h.x as f64, h.y as f64) - k.from;
        if part == GRIP {
            if ui.input(|i| i.modifiers.shift) {
                if d.x.abs() > d.y.abs() { d.y = 0. } else { d.x = 0. }
            }
            out = Some(Pulled { m: k.m * Affine::translate(d), width: None, height: None, begins });
            continue;
        }
        let (mut by, mut width, mut height) = (kurbo::Vec2::ZERO, None, None);
        match part {
            0 | 6 | 7 => {
                by.x = d.x.min(k.width - least.0);
                width = Some(k.width - by.x);
            }
            2..=4 => width = Some((k.width + d.x).max(least.0)),
            _ => {}
        }
        match part {
            0..=2 => {
                by.y = d.y.min(k.height - least.1).max(d.y.min(0.));
                height = Some(k.height - by.y);
            }
            4..=6 => height = Some((k.height + d.y).max(least.1)),
            _ => {}
        }
        out = Some(Pulled { m: k.m * Affine::translate(by), width, height, begins });
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        *hold = None;
    }
    out
}

/// The small squares to pull at, and the grip.
pub fn draw_frame(p: &egui::Painter, at: &PageAt, m: Affine, hold: Option<&Hold>, r: kurbo::Rect, sizes: bool) {
    let to = at.m * m;
    let c = Color32::from_rgb(40, 100, 200);
    let wide = part_spot(to, r, 0).distance(part_spot(to, r, 2));
    let high = part_spot(to, r, 0).distance(part_spot(to, r, 6));
    let v: Vec<(usize, egui::Pos2)> =
        (0..8).filter(|i| sizes && (i % 2 == 0 || if i % 4 == 1 { wide > 40. } else { high > 24. })).map(|i| (i, part_spot(to, r, i))).collect();
    crate::act::draw_handles(p, &v, c);
    let g = grip(p.clip_rect(), to, r);
    let on = hold.is_some_and(|h| h.part == GRIP);
    p.rect(g, 2., if on { c } else { Color32::WHITE }, Stroke::new(1., c), egui::StrokeKind::Inside);
    // Four arrows.
    let k = if on { Color32::WHITE } else { c };
    for d in [vec2(1., 0.), vec2(-1., 0.), vec2(0., 1.), vec2(0., -1.)] {
        let (tip, side) = (g.center() + d * 6.5, d.rot90() * 2.4);
        p.line_segment([g.center(), tip - d], Stroke::new(1.2, k));
        p.add(Shape::convex_polygon(vec![tip, tip - d * 3. + side, tip - d * 3. - side], k, Stroke::NONE));
    }
}

pub fn id(page: usize) -> egui::Id {
    egui::Id::unique(("writing on the page", page))
}

impl Edit {
    pub fn new(page: usize, page_id: Id, what: What, text: &str) -> Self {
        Self {
            page,
            page_id,
            what,
            w: Writing::new(text),
            was: text.into(),
            was_ok: text.into(),
            font: Font::SANS,
            size: 12.,
            color: [0.; 3],
            align: Align::Left,
            spacing: 1.2,
            m: Affine::IDENTITY,
            width: 100.,
            height: 20.,
            multi: true,
            max: None,
            cells: None,
            secret: false,
            paper: None,
            pad: 0.,
            edge: None,
            free: false,
            fresh: true,
            refuse: None,
            hold: None,
            before: vec![],
            tex: None,
            slide: 0.,
        }
    }
    pub fn note(page: usize, a: Annot, new: bool) -> Self {
        let (m, width, height) = a.text_area();
        let plain = a.intent == "FreeTextTypeWriter";
        let mut e = Self::new(page, a.page, What::Note(Box::new(a.clone()), new), &a.contents);
        e.font = a.look.font();
        e.size = a.look.size;
        e.color = a.look.color;
        e.align = a.look.align;
        (e.m, e.width, e.height) = (m, width, height);
        e.paper = a.color.filter(|_| !plain);
        e.pad = if plain { 0. } else { a.width + 2. };
        e.edge = (a.width > 0. && !plain).then(|| (a.fill.unwrap_or(a.look.color), a.width));
        e.free = true;
        e
    }

    /// What is laid out: stars for a secret, else the words themselves.
    fn shown(&self) -> String {
        if self.secret { "*".repeat(self.w.text.chars().count()) } else { self.w.text.clone() }
    }
    fn lay(&self) -> Laid {
        let width = if self.multi && !(self.free && self.plain()) { self.width } else { f64::INFINITY };
        let mut l = Laid::new(&self.shown(), &self.font, self.size, width, self.align, self.spacing);
        if width.is_infinite() && self.align != Align::Left {
            // Lines without a width of their own still stand within the box.
            l.width = self.width;
        } else if width.is_infinite() && l.rows.iter().any(|r| r.rtl) && !self.free {
            l.width = self.width.max(l.widest());
        }
        l
    }
    fn plain(&self) -> bool {
        matches!(&self.what, What::Note(a, _) if a.intent == "FreeTextTypeWriter")
    }
    /// The height the words need now.
    pub fn need(&self) -> (f64, f64) {
        let l = self.lay();
        (l.widest(), l.height())
    }
}

/// Show the words being written, take keys and clicks. Returns what ended it.
pub fn show(ui: &mut Ui, s: &mut Shared, e: &mut Edit, at: &PageAt, p: &egui::Painter) -> Out {
    if matches!(e.what, What::Text(_)) {
        return crate::content_edit::show_text(ui, s, e, at, p);
    }
    let id = id(e.page);
    let now = ui.input(|i| i.time);
    let ppp = ui.ctx().pixels_per_point();
    if e.fresh {
        ui.memory_mut(|m| m.request_focus(id));
        e.w.since = now;
    }
    let mut l = e.lay();
    let mut out = Out::Nothing;
    let area = area_of(e, at);
    let r = ui.interact(area.expand(3.), id, egui::Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Text);
    if r.has_focus() || e.fresh {
        hold_keys(ui, id);
        if e.before.last().is_some_and(|b| b.words == e.w.text)
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z))
            && let Some(b) = e.before.pop()
        {
            (e.m, e.width, e.height) = (b.m, b.width, b.height);
        }
        // Positions in a secret are those of its stars.
        out = e.w.keys(ui, &l, Rules { multi: e.multi, max: e.max });
        if out == Out::Changed {
            e.refuse = None;
        }
    } else {
        out = focus_elsewhere(ui, s, id, out);
    }
    e.fresh = false;
    if e.free {
        let (w, h) = e.need();
        if e.plain() {
            e.width = (w + 1.).max(e.size);
            e.height = h;
        } else {
            e.height = e.height.max(h);
        }
        l = e.lay();
    } else {
        l = e.lay();
    }
    let note = matches!(e.what, What::Note(..));
    let seen = |e: &Edit| kurbo::Rect::new(-e.pad, -e.pad, e.width + e.pad, e.height + e.pad);
    if note {
        // Words without a frame are as wide as they are.
        let sizes = !e.plain();
        let least = (e.size * 1.5, e.need().1);
        let r = seen(e);
        if let Some(n) = frame(ui, e.page, at, &mut e.hold, (e.m, e.width, e.height), r, least, sizes) {
            if n.begins {
                e.before.push(Before { words: e.w.text.clone(), m: e.m, width: e.width, height: e.height, block: None });
            }
            e.m = n.m;
            e.width = n.width.unwrap_or(e.width);
            e.height = n.height.unwrap_or(e.height).max(e.need().1);
            l = e.lay();
        }
    }
    let shown = e.shown();
    let secret = e.secret;
    let pos = |t: &str, i: usize| if secret { t[..i].chars().count() } else { i };
    // The page takes the place of a point in the words.
    let to = at.m * e.m;
    let out_pt = |x: f64, y: f64| {
        let q = to * Point::new(x, y);
        pos2(q.x as f32, q.y as f32)
    };
    let (cx, crow) = match e.cells {
        Some(n) => {
            let k = e.w.text[..e.w.caret].chars().count();
            (e.width / n as f64 * first_cell(e, n) as f64 + e.width / n as f64 * k as f64, 0)
        }
        None => l.caret(&shown, pos(&e.w.text, e.w.caret)),
    };
    e.slide = if e.multi || e.free { 0. } else { (cx - e.width + 1.).max(0.) };
    let slide = e.slide;
    let base = if e.multi || e.free { 0. } else { 0. };

    if let Some(m) = r.interact_pointer_pos().filter(|_| e.hold.is_none()) {
        let q = to.inverse() * Point::new(m.x as f64, m.y as f64);
        let i = match e.cells {
            Some(n) => {
                let k = ((q.x / (e.width / n as f64)).round().max(0.) as usize).saturating_sub(first_cell(e, n));
                e.w.text.char_indices().nth(k).map_or(e.w.text.len(), |c| c.0)
            }
            None => {
                let i = l.hit(&shown, q.x + slide, q.y - base);
                if e.secret { e.w.text.char_indices().nth(i).map_or(e.w.text.len(), |c| c.0) } else { i }
            }
        };
        if ui.input(|i| i.pointer.primary_pressed()) {
            e.w.point(i, ui.input(|i| i.modifiers.shift), now);
        } else if r.dragged() {
            e.w.point(i, true, now);
        }
        if r.double_clicked() {
            e.w.choose_word(i);
        } else if r.triple_clicked() {
            e.w.select_all();
        }
    }

    // Paper and edge.
    let shapes = backdrop(e, at);
    p.extend(shapes);
    let clip = if e.multi || e.free { p.clone() } else { p.with_clip_rect(p.clip_rect().intersect(area)) };
    let quad = |a: f64, b: f64, y0: f64, y1: f64| {
        Shape::convex_polygon(
            vec![out_pt(a - slide, y0), out_pt(b - slide, y0), out_pt(b - slide, y1), out_pt(a - slide, y1)],
            Color32::from_rgba_unmultiplied(60, 130, 230, 80),
            Stroke::NONE,
        )
    };
    let sel = e.w.chosen();
    if !sel.is_empty() && e.cells.is_none() {
        for (a, b, row) in l.spans(&shown, pos(&e.w.text, sel.start)..pos(&e.w.text, sel.end)) {
            clip.add(quad(a, b, row as f64 * l.lead, (row + 1) as f64 * l.lead));
        }
    }
    draw_words(ui, s, e, at, &l, &shown, &clip, ppp);
    if e.w.blink(ui.ctx()) || !sel.is_empty() {
        let (y0, y1) = (crow as f64 * l.lead, crow as f64 * l.lead + e.size * 1.15);
        let k = Stroke::new(1.3, Color32::from_rgb(20, 20, 20));
        if sel.is_empty() {
            clip.line_segment([out_pt(cx - slide, y0), out_pt(cx - slide, y1)], k);
        }
    }
    let c = out_pt(cx - slide, crow as f64 * l.lead);
    writing_at(ui, area, Rect::from_min_size(c, vec2(1., (e.size * at.scale) as f32)));
    if note {
        draw_frame(p, at, e.m, e.hold.as_ref(), seen(e), !e.plain());
    }
    if let Some((why, t)) = &e.refuse {
        if now - t < 4. {
            let g = p.layout(why.clone(), crate::kit::font(12.), Color32::WHITE, 280.);
            let q = Rect::from_min_size(area.left_bottom() + vec2(0., 5.), g.size() + vec2(14., 8.));
            p.rect_filled(q, 2., Color32::from_rgb(170, 40, 40));
            p.galley(q.min + vec2(7., 4.), g, Color32::WHITE);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        } else {
            e.refuse = None;
        }
    }
    out
}

/// The keyboard went somewhere else: to the strip with fonts and colors, which is fine, or away.
pub fn focus_elsewhere(ui: &Ui, s: &Shared, id: egui::Id, out: Out) -> Out {
    let ctx = ui.ctx();
    if egui::Popup::is_any_open(ctx) {
        return out;
    }
    match ui.memory(|m| m.focused()) {
        Some(f) if f == id => out,
        Some(f) if ctx.read_response(f).is_some_and(|r| s.bar_area.contains(r.rect.center())) => out,
        Some(_) => Out::Done,
        None => {
            // After a click on a button the words get the keyboard back.
            if !ui.input(|i| i.pointer.any_down()) {
                ui.memory_mut(|m| m.request_focus(id));
            }
            out
        }
    }
}

fn first_cell(e: &Edit, n: usize) -> usize {
    let c = e.w.text.chars().count().min(n);
    match e.align {
        Align::Center => (n - c) / 2,
        Align::Right => n - c,
        _ => 0,
    }
}

fn area_of(e: &Edit, at: &PageAt) -> Rect {
    at.out_rect(e.m.transform_rect_bbox(kurbo::Rect::new(-e.pad, -e.pad, e.width + e.pad, e.height + e.pad)))
}

fn backdrop(e: &Edit, at: &PageAt) -> Vec<Shape> {
    let to = at.m * e.m;
    let corner = |x: f64, y: f64| {
        let q = to * Point::new(x, y);
        pos2(q.x as f32, q.y as f32)
    };
    let (a, b, c, d) = (-e.pad, -e.pad, e.width + e.pad, e.height + e.pad);
    let v = vec![corner(a, b), corner(c, b), corner(c, d), corner(a, d)];
    let mut out = vec![];
    if let Some(c) = e.paper {
        out.push(Shape::convex_polygon(v.clone(), crate::kit::color32(c), Stroke::NONE));
    }
    if let Some((c, w)) = e.edge {
        out.push(Shape::closed_line(v, Stroke::new((w * at.scale) as f32, crate::kit::color32(c))));
    } else if !matches!(e.what, What::Field(..)) {
        out.push(Shape::closed_line(v, Stroke::new(1., Color32::from_rgba_unmultiplied(70, 120, 190, 130))));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn draw_words(ui: &Ui, s: &mut Shared, e: &mut Edit, at: &PageAt, l: &Laid, shown: &str, p: &egui::Painter, ppp: f32) {
    if shown.is_empty() {
        return;
    }
    use std::hash::{Hash, Hasher};
    let to = at.m * e.m * Affine::translate((-e.slide, 0.));
    // The part of the window that the words cover, with room for tall letters.
    let g = e.size * 0.5;
    let wide = l.widest().max(e.width);
    let bb = to.transform_rect_bbox(kurbo::Rect::new(-g, -g, wide + g, l.height() + g));
    let r = Rect::from_min_max(pos2(bb.x0 as f32, bb.y0 as f32), pos2(bb.x1 as f32, bb.y1 as f32)).intersect(p.clip_rect().expand(20.));
    if !r.is_positive() {
        return;
    }
    let min = pos2((r.min.x * ppp).floor() / ppp, (r.min.y * ppp).floor() / ppp);
    let (w, h) = (((r.max.x - min.x) * ppp).ceil().clamp(1., 6000.), ((r.max.y - min.y) * ppp).ceil().clamp(1., 6000.));
    let mut k = rustc_hash::FxHasher::default();
    shown.hash(&mut k);
    for v in to.as_coeffs().iter().chain([&e.size, &e.width]) {
        v.to_bits().hash(&mut k);
    }
    (min.x.to_bits(), min.y.to_bits(), w as u32, h as u32, e.color.map(f32::to_bits), e.align as u8, e.font.name()).hash(&mut k);
    let k = k.finish();
    if e.tex.as_ref().is_none_or(|t| t.0 != k) {
        let m = Affine::scale(ppp as f64) * Affine::translate((-min.x as f64, -min.y as f64)) * to;
        let up = e.font.ascent().min(1.);
        let img = match e.cells {
            None => crate::service::image(s.words.borrow_mut().picture(l, shown, e.color, up, m, w as u16, h as u16), false),
            Some(n) => {
                // One letter for each box.
                let cell = e.width / n as f64;
                let first = first_cell(e, n);
                let mut all = egui::ColorImage::filled([w as usize, h as usize], Color32::TRANSPARENT);
                for (i, c) in shown.chars().take(n).enumerate() {
                    let c = c.to_string();
                    let one = Laid::new(&c, &e.font, e.size, f64::INFINITY, Align::Left, 1.);
                    let x = cell * ((i + first) as f64 + 0.5) - one.widest() / 2.;
                    let t = s.words.borrow_mut().picture(&one, &c, e.color, up, m * Affine::translate((x, 0.)), w as u16, h as u16);
                    for (d, c) in all.pixels_mut().iter_mut().zip(t.rgba.chunks_exact(4)) {
                        if c[3] > 0 {
                            *d = Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3]);
                        }
                    }
                }
                all
            }
        };
        let t = ui.ctx().load_texture("writing", img, egui::TextureOptions::LINEAR);
        e.tex = Some((k, t, Rect::from_min_size(min, vec2(w, h) / ppp)));
    }
    if let Some((_, t, r)) = &e.tex {
        p.image(t.id(), *r, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
    }
}

/// Keep showing what was written until the page has been drawn with it.
pub fn leave_ghost(tab: &mut Tab, e: &Edit, at: &PageAt) {
    if let Some((_, t, r)) = &e.tex {
        let back = if e.paper.is_some() || e.edge.is_some() { backdrop(e, at) } else { vec![] };
        tab.ghosts.push(Ghost { page: e.page_id, rev: tab.rev(e.page_id), tex: t.clone(), rect: at.back_rect(*r), back, seen: at.m });
    }
}
