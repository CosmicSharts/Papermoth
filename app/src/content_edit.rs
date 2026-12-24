//! Changing the words, pictures and shapes of the page itself.

use crate::act::{Act, Sel, box_handles, draw_handles, pulled};
use crate::app::{App, Clip, Shared};
use crate::command::{Cmd, Tool};
use crate::edit_box::{self, Edit, What};
use crate::kit;
use crate::platform::{self, Ask};
use crate::tab::{Ghost, Tab};
use crate::theme::ants;
use crate::view::PageAt;
use crate::words::{Lines, Out, Rules, hold_keys, writing_at};
use egui::{Color32, CursorIcon, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use kurbo::{Affine, Point};
use papermoth_core::blocks::Block;
use papermoth_core::content::{ItemKind, Scene};
use papermoth_core::edit::{Editor, items_at, take_items};
use papermoth_core::fonts::Align;
use papermoth_core::render::Paint;
use papermoth_core::text::PageText;
use papermoth_core::{Doc, Id};
use std::ops::Range;

// ---- Words -------------------------------------------------------------------------------

/// A paragraph of the page that is being changed.
pub struct TextEditing {
    pub block: Block,
    /// The document it was opened from.
    doc: Doc,
    /// Counts changes, so that the picture is only drawn when needed.
    turn: u64,
    tex: Option<(u64, egui::TextureHandle, Rect)>,
    /// Looks were changed, not only words.
    pub styled: bool,
}

impl Lines for Block {
    fn caret(&self, _: &str, at: usize) -> (f64, usize) {
        Block::caret(self, at)
    }
    fn hit_row(&self, _: &str, x: f64, row: usize) -> usize {
        self.hit_in(x, row)
    }
    fn count(&self) -> usize {
        self.rows.len()
    }
    fn row(&self, row: usize) -> Option<(Range<usize>, bool)> {
        self.row_text(row)
    }
}

/// The paragraph at a place: the smallest box that holds it.
fn block_at(t: &PageText, q: Point, near: f64) -> Option<usize> {
    (0..t.blocks.len())
        .filter(|i| t.blocks[*i].bbox.inflate(near, near).contains(q))
        .min_by(|a, b| t.blocks[*a].bbox.area().total_cmp(&t.blocks[*b].bbox.area()))
}

fn open_text(tab: &mut Tab, s: &mut Shared, at: &PageAt, h: Pos2, n: u8) {
    let q = at.back(h);
    let (t, scene) = tab.text_now(&mut s.service, at.id);
    tab.sel = Sel::None;
    let Some(which) = block_at(&t, q, 4. / at.scale) else {
        if t.is_empty() {
            s.say("This page has no words that can be changed. If it is a scan, use Recognize Text first.", true);
        }
        return;
    };
    let Some(block) = Block::open(&tab.doc, &mut s.service.painter, at.id, &t, &scene, which) else {
        s.say("These words cannot be changed here.", true);
        return;
    };
    let to = (at.m * block.m).inverse() * Point::new(h.x as f64, h.y as f64);
    let caret = block.hit(to.x, to.y);
    let mut e = Edit::new(at.index, at.id, What::Text(Box::new(TextEditing { block, doc: tab.doc.clone(), turn: 1, tex: None, styled: false })), "");
    if let What::Text(te) = &e.what {
        let (t, m) = (te.block.text.clone(), te.block.m);
        e.w = crate::words::Writing::new(&t);
        e.was = t;
        e.m = m;
    }
    e.w.caret = caret;
    e.w.anchor = caret;
    match n {
        2 => e.w.choose_word(caret),
        3.. => e.w.select_all(),
        _ => {}
    }
    // The page is shown without the paragraph while it is changed.
    let mut d = tab.doc.clone();
    if let What::Text(te) = &e.what {
        te.block.lift(&mut d);
    }
    tab.lift(at.id, d);
    tab.act = Act::Edit(Box::new(e));
}

/// Show the paragraph, take keys and clicks.
pub fn show_text(ui: &mut Ui, s: &mut Shared, e: &mut Edit, at: &PageAt, p: &egui::Painter) -> Out {
    let id = edit_box::id(e.page);
    let now = ui.input(|i| i.time);
    let What::Text(te) = &mut e.what else { return Out::Done };
    if e.fresh {
        ui.memory_mut(|m| m.request_focus(id));
        e.w.since = now;
    }
    let box_ = te.block.area().inflate(3., 3.);
    let quad = |r: kurbo::Rect, m: Affine| -> Vec<Pos2> {
        [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)]
            .iter()
            .map(|c| {
                let q = m * Point::new(c.0, c.1);
                pos2(q.x as f32, q.y as f32)
            })
            .collect()
    };
    let to = at.m * te.block.m;
    let area = Rect::from_points(&quad(box_, to));
    let r = ui.interact(area.expand(3.), id, egui::Sense::click_and_drag()).on_hover_cursor(CursorIcon::Text);
    let mut out = Out::Nothing;
    if r.has_focus() || e.fresh {
        hold_keys(ui, id);
        // Undo takes back the box, too, once the words are those it was changed with.
        if e.before.last().is_some_and(|b| b.words == e.w.text)
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z))
            && let Some(b) = e.before.pop()
            && let Some(k) = b.block
        {
            te.block = *k;
            te.turn += 1;
        }
        out = e.w.keys(ui, &te.block, Rules { multi: true, max: None });
        if e.w.text != te.block.text {
            let t = std::mem::take(&mut e.w.text);
            te.block.retext(&t);
            e.w.text = t;
            te.turn += 1;
        }
        // Tab writes a gap here; it does not lead to another box.
        if matches!(out, Out::Next | Out::Back) {
            out = Out::Nothing;
        }
    } else {
        out = edit_box::focus_elsewhere(ui, s, id, out);
    }
    e.fresh = false;
    e.m = te.block.m;
    let b = te.block.area();
    (e.width, e.height) = (b.x1, b.y1);
    let seen = kurbo::Rect::new(0., 0., b.x1, b.y1).inflate(3., 3.);
    let least = (te.block.least_width(), te.block.words_height());
    let held = edit_box::frame(ui, e.page, at, &mut e.hold, (e.m, e.width, e.height), seen, least, true);
    if let Some(n) = held {
        let What::Text(te) = &mut e.what else { return Out::Done };
        if n.begins {
            e.before.push(edit_box::Before { words: e.w.text.clone(), m: e.m, width: e.width, height: e.height, block: Some(Box::new(te.block.clone())) });
        }
        te.block.set_box(n.m, n.width, n.height);
        te.turn += 1;
        te.styled = true;
        e.m = te.block.m;
        let b = te.block.area();
        (e.width, e.height) = (b.x1, b.y1);
    }
    let What::Text(te) = &mut e.what else { return Out::Done };
    let to = at.m * te.block.m;
    let box_ = te.block.area().inflate(3., 3.);

    if let Some(m) = r.interact_pointer_pos().filter(|_| e.hold.is_none()) {
        let q = to.inverse() * Point::new(m.x as f64, m.y as f64);
        let i = te.block.hit(q.x, q.y);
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

    p.add(Shape::closed_line(quad(box_, to), Stroke::new(1., Color32::from_rgb(70, 120, 190))));
    let sel = e.w.chosen();
    for q in te.block.marks(sel.clone()) {
        p.add(Shape::convex_polygon(quad(q, to), Color32::from_rgba_unmultiplied(60, 130, 230, 80), Stroke::NONE));
    }
    picture(s, te, at, p);
    let (cx, row) = te.block.caret(e.w.caret);
    let (y0, y1) = te.block.band(row);
    let spot = |x: f64, y: f64| {
        let q = to * Point::new(x, y);
        pos2(q.x as f32, q.y as f32)
    };
    if e.w.blink(ui.ctx()) && sel.is_empty() {
        p.line_segment([spot(cx, y0), spot(cx, y1)], Stroke::new(1.3, Color32::from_rgb(20, 20, 20)));
    }
    writing_at(ui, area, Rect::from_two_pos(spot(cx, y0), spot(cx, y1)));
    edit_box::draw_frame(p, at, e.m, e.hold.as_ref(), kurbo::Rect::new(0., 0., e.width, e.height).inflate(3., 3.), true);
    out
}

/// Draw the paragraph as it stands now.
fn picture(s: &mut Shared, te: &mut TextEditing, at: &PageAt, p: &egui::Painter) {
    use std::hash::{Hash, Hasher};
    let ppp = p.pixels_per_point();
    let b = (at.m * te.block.m).transform_rect_bbox(te.block.area().inflate(12., 12.));
    let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)).intersect(p.clip_rect().expand(20.));
    if !r.is_positive() {
        return;
    }
    let min = pos2((r.min.x * ppp).floor() / ppp, (r.min.y * ppp).floor() / ppp);
    let (w, h) = (((r.max.x - min.x) * ppp).ceil().clamp(1., 8000.), ((r.max.y - min.y) * ppp).ceil().clamp(1., 8000.));
    let mut k = rustc_hash::FxHasher::default();
    te.turn.hash(&mut k);
    for v in at.m.as_coeffs() {
        v.to_bits().hash(&mut k);
    }
    (min.x.to_bits(), min.y.to_bits(), w as u32, h as u32).hash(&mut k);
    let k = k.finish();
    if te.tex.as_ref().is_none_or(|t| t.0 != k) {
        let d = te.doc.clone();
        let m = Affine::scale(ppp as f64) * Affine::translate((-min.x as f64, -min.y as f64)) * at.m * d.page_matrix(te.block.page).inverse();
        let t = te.block.picture(&d, &mut s.service.painter, m, w as u16, h as u16);
        let img = crate::service::image(t, s.prefs.dark_pages);
        let t = s.ctx.load_texture("paragraph", img, egui::TextureOptions::LINEAR);
        te.tex = Some((k, t, Rect::from_min_size(min, vec2(w, h) / ppp)));
    }
    if let Some((_, t, r)) = &te.tex {
        p.image(t.id(), *r, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
    }
}

/// Put the paragraph into the document, if anything about it changed.
pub fn commit_text(tab: &mut Tab, _: &mut Shared, e: &mut Edit, at: &PageAt) {
    let What::Text(te) = &mut e.what else { return };
    tab.unlift();
    if (e.w.text == e.was && !te.styled) || !te.block.is_changed() {
        return;
    }
    tab.change("Edit Text", at.id, |d| te.block.apply(d));
    if let Some((_, t, r)) = &te.tex {
        tab.ghosts.push(Ghost { page: at.id, rev: tab.rev(at.id), tex: t.clone(), rect: at.back_rect(*r), back: vec![], seen: at.m });
    }
}

/// The same in the panel of the modern look. False when no words are being changed.
pub fn format_words(ui: &mut Ui, s: &mut Shared, tab: &mut Tab) -> bool {
    let Act::Edit(e) = &mut tab.act else { return false };
    if !matches!(e.what, What::Text(_)) {
        return false;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.y = 8.;
        text_options(ui, s, e, true);
    });
    true
}

/// Font, size, color and alignment for the words that are chosen, or for all of them.
pub fn text_options(ui: &mut Ui, s: &mut Shared, e: &mut Edit, tall: bool) {
    let sel = e.w.chosen();
    let What::Text(te) = &mut e.what else { return };
    if !tall {
        ui.label(egui::RichText::new("Edit Text").font(kit::strong(12.5)));
        ui.add_space(6.);
    }
    let l = te.block.look_at(if sel.is_empty() { e.w.caret } else { sel.start + 1 }).clone();
    let base = l.like();
    let mut family = l.shown_name();
    let was = family.clone();
    let mut change: Option<Box<dyn Fn(&mut papermoth_core::blocks::Look)>> = None;
    if crate::options::font_picker(ui, s, &mut family, if tall { 158. } else { 150. }) && family != was {
        let (b, i) = (l.bold, l.italic);
        change = Some(Box::new(move |l| l.set_font(&family, b, i)));
    }
    let mut size = l.size;
    if ui.add(egui::DragValue::new(&mut size).range(1.0..=600.).speed(0.25).max_decimals(1).suffix(" pt")).changed() {
        change = Some(Box::new(move |l| l.set_size(size)));
    }
    for (n, on, tip) in [("B", l.bold, "Bold"), ("I", l.italic, "Italic")] {
        let t = egui::RichText::new(n).font(if n == "B" { kit::strong(13.) } else { kit::font(13.) });
        let t = if n == "I" { t.italics() } else { t };
        if ui.add(egui::Button::new(t).selected(on).min_size(vec2(22., 20.))).on_hover_text(tip).clicked() {
            let (b, i) = if n == "B" { (!l.bold, l.italic) } else { (l.bold, !l.italic) };
            let f = base.clone();
            change = Some(Box::new(move |l| l.set_font(&f, b, i)));
        }
    }
    let mut c = Some(l.color);
    if kit::color_button(ui, s, &mut c, false, "Color of the words")
        && let Some(c) = c
    {
        change = Some(Box::new(move |l| l.set_color(c)));
    }
    if let Some(f) = change {
        te.block.restyle(sel, &*f);
        te.styled = true;
        te.turn += 1;
    }
    if tall { ui.end_row() } else { kit::sep(ui, s, 20.) }
    for (a, icon, tip) in [
        (Align::Left, "alignl", "Left"),
        (Align::Center, "alignc", "Centered"),
        (Align::Right, "alignr", "Right"),
        (Align::Justify, "alignj", "Both sides"),
    ] {
        if kit::icon_button(ui, s, icon, vec2(24., 22.), te.block.align == a, true).on_hover_text(tip).clicked() && te.block.align != a {
            te.block.set_align(a);
            te.styled = true;
            te.turn += 1;
        }
    }
    if tall {
        return;
    }
    kit::sep(ui, s, 20.);
    let w = ui.available_width() - 8.;
    if w > 60. {
        let g = kit::cut(ui.painter(), "Click beside the words or press Esc when you are done.", kit::font(12.), w, s.look.weak);
        let (r, _) = ui.allocate_exact_size(vec2(g.size().x, 20.), egui::Sense::hover());
        ui.painter().galley(pos2(r.min.x, r.center().y - g.size().y / 2.), g, s.look.weak);
    }
}

/// Frames around what can be changed, while one of the two tools is chosen.
pub fn under(tab: &mut Tab, s: &mut Shared, at: &PageAt, p: &egui::Painter, hover: Option<Pos2>) {
    let q = hover.map(|h| at.back(h));
    let all = s.edit_all && matches!(s.tool, Tool::EditText | Tool::EditObject);
    if all && matches!(tab.act, Act::Idle) {
        let scene = tab.items_now(&mut s.service, at.id);
        let words = tab.has_text(at.id).is_some_and(|t| q.is_some_and(|q| block_at(&t.1, q, 4. / at.scale).is_some()));
        let on = q.filter(|_| !words).and_then(|q| part_at(&scene, at, q));
        for (i, it) in scene.items.iter().enumerate() {
            let r = at.out_rect(it.bbox).expand(1.);
            if on == Some(i) {
                p.rect_stroke(r, 0., Stroke::new(1., Color32::from_rgb(40, 100, 200)), StrokeKind::Outside);
                s.ctx.set_cursor_icon(CursorIcon::Move);
            } else if s.prefs.boxes && matches!(it.kind, ItemKind::Image { .. }) && small(at, it.bbox) {
                p.rect_stroke(r, 0., Stroke::new(1., Color32::from_rgba_unmultiplied(110, 130, 155, 110)), StrokeKind::Outside);
            }
        }
    }
    match if all { Tool::EditText } else { s.tool } {
        Tool::EditText => {
            let Some(t) = tab.has_text(at.id).map(|t| t.1.clone()) else { return };
            let on = q.and_then(|q| block_at(&t, q, 4. / at.scale));
            let editing = tab.act.editing();
            for (i, b) in t.blocks.iter().enumerate() {
                let r = at.out_rect(b.bbox).expand(3.);
                if !r.intersects(p.clip_rect()) || editing || !s.prefs.boxes && on != Some(i) {
                    continue;
                }
                let c = if on == Some(i) { Color32::from_rgb(40, 100, 200) } else { Color32::from_rgba_unmultiplied(110, 130, 155, 110) };
                p.rect_stroke(r, 0., Stroke::new(1., c), StrokeKind::Inside);
            }
            if on.is_some() && !editing {
                s.ctx.set_cursor_icon(CursorIcon::Text);
            }
        }
        Tool::EditObject => {
            if !matches!(tab.act, Act::Idle) {
                return;
            }
            let scene = tab.items_now(&mut s.service, at.id);
            for i in scene.items.iter().filter(|i| matches!(i.kind, ItemKind::Image { .. })) {
                p.rect_stroke(at.out_rect(i.bbox), 0., Stroke::new(1., Color32::from_rgba_unmultiplied(110, 130, 155, 150)), StrokeKind::Outside);
            }
            if let Some(i) = q.and_then(|q| items_at(&scene, q, 2. / at.scale).first().copied()) {
                p.rect_stroke(at.out_rect(scene.items[i].bbox).expand(1.), 0., Stroke::new(1., Color32::from_rgb(40, 100, 200)), StrokeKind::Outside);
            }
        }
        _ => {}
    }
}

// ---- Pictures and shapes -----------------------------------------------------------------

/// Pictures and shapes that were copied.
#[derive(Clone)]
pub struct Taken {
    doc: Doc,
    rect: kurbo::Rect,
    page: Id,
    times: u32,
}

/// Something on the page is being pulled.
pub struct Grab {
    pub page: usize,
    ids: Vec<usize>,
    /// A corner or side (0 to 7), turning (99), or all of it.
    handle: Option<usize>,
    from: Point,
    start: Pos2,
    around: kurbo::Rect,
    by: Affine,
    float: Option<(egui::TextureHandle, kurbo::Rect)>,
    going: bool,
}

/// Not the ground of the whole page, which nobody means when Edit is on.
fn small(at: &PageAt, b: kurbo::Rect) -> bool {
    at.out_rect(b).area() < at.rect.area() * 0.6
}
fn part_at(scene: &Scene, at: &PageAt, q: Point) -> Option<usize> {
    items_at(scene, q, 2. / at.scale).into_iter().find(|i| small(at, scene.items[*i].bbox))
}

fn around(scene: &Scene, ids: &[usize]) -> Option<kurbo::Rect> {
    ids.iter().filter_map(|i| scene.items.get(*i)).map(|i| i.bbox).reduce(|a, b| a.union(b))
}
fn spots(r: Rect) -> Vec<(usize, Pos2)> {
    let mut v = box_handles(r);
    if r.width() < 26. || r.height() < 26. {
        v.retain(|h| h.0 % 2 == 0);
    }
    v.push((99, pos2(r.center().x, r.min.y - 18.)));
    v
}

pub fn press(tab: &mut Tab, s: &mut Shared, at: &PageAt, h: Pos2, n: u8, mods: egui::Modifiers) {
    if !crate::state::allowed(tab).change {
        s.say("The author of this document does not allow changes.", true);
        return;
    }
    let q = at.back(h);
    if s.tool == Tool::EditText && !s.edit_all {
        return open_text(tab, s, at, h, n);
    }
    let scene = tab.items_now(&mut s.service, at.id);
    let chosen = match &tab.sel {
        Sel::Items { page, ids } if *page == at.id => ids.clone(),
        _ => vec![],
    };
    if s.edit_all {
        // Words first, then what is drawn there. The handles of what is chosen already go before both.
        let held = around(&scene, &chosen).is_some_and(|b| spots(at.out_rect(b).expand(3.)).into_iter().any(|x| (x.1 - h).length() < 8.));
        let words = block_at(&tab.text_now(&mut s.service, at.id).0, q, 4. / at.scale).is_some();
        let adds = (mods.shift || mods.command) && !chosen.is_empty();
        if !held && !adds && (words || part_at(&scene, at, q).is_none()) {
            s.tool = Tool::EditText;
            return open_text(tab, s, at, h, n);
        }
        s.tool = Tool::EditObject;
    }
    let grab = |ids: Vec<usize>, handle, around| {
        Act::Grab(Box::new(Grab { page: at.index, ids, handle, from: q, start: h, around, by: Affine::IDENTITY, float: None, going: false }))
    };
    if let Some(b) = around(&scene, &chosen) {
        let hit = spots(at.out_rect(b).expand(3.)).into_iter().find(|x| (x.1 - h).length() < 8.);
        if let Some((i, _)) = hit {
            tab.act = grab(chosen, Some(i), b);
            return;
        }
    }
    let mut there = items_at(&scene, q, 2. / at.scale);
    if s.edit_all {
        there.retain(|i| small(at, scene.items[*i].bbox));
    }
    let Some(top) = there.first().copied() else {
        if !mods.shift {
            tab.sel = Sel::None;
        }
        tab.act = Act::Band { tool: Tool::EditObject, page: at.index, from: q, to: q };
        return;
    };
    let mut ids = chosen;
    let had = there.iter().find(|i| ids.contains(i)).copied();
    if mods.shift || mods.command {
        match had {
            Some(i) => ids.retain(|x| *x != i),
            None => ids.push(top),
        }
    } else if mods.alt {
        // The next thing below.
        let k = had.and_then(|i| there.iter().position(|x| *x == i)).map_or(0, |k| (k + 1) % there.len());
        ids = vec![there[k]];
    } else if had.is_none() {
        ids = vec![top];
    }
    if ids.is_empty() {
        tab.sel = Sel::None;
        return;
    }
    let b = around(&scene, &ids).unwrap_or_default();
    tab.sel = Sel::Items { page: at.id, ids: ids.clone() };
    tab.act = grab(ids, None, b);
}

/// Choose what lies in a box.
pub fn band(tab: &mut Tab, s: &mut Shared, at: &PageAt, r: kurbo::Rect) {
    let scene = tab.items_now(&mut s.service, at.id);
    let ids: Vec<usize> = (0..scene.items.len())
        .filter(|i| {
            let it = &scene.items[*i];
            !matches!(it.kind, ItemKind::Form { .. }) && r.union(it.bbox) == r
        })
        .collect();
    tab.sel = if ids.is_empty() { Sel::None } else { Sel::Items { page: at.id, ids } };
}

/// Go on pulling. Gives the grab back until the button is released.
#[allow(clippy::too_many_arguments)]
pub fn pull(ui: &Ui, tab: &mut Tab, s: &mut Shared, at: &PageAt, mut g: Box<Grab>, h: Pos2, down: bool, mods: egui::Modifiers, p: &egui::Painter) -> Option<Box<Grab>> {
    if !g.going {
        if !down {
            return None;
        }
        if (h - g.start).length() < 3.5 {
            return Some(g);
        }
        g.going = true;
        let scene = tab.items_now(&mut s.service, at.id);
        g.float = floating(tab, s, at, &scene, &g.ids);
        let mut d = tab.doc.clone();
        let mut ed = Editor::new(&mut d, at.id, &scene);
        for i in &g.ids {
            ed.drop_item(*i);
        }
        ed.finish();
        tab.lift(at.id, d);
    }
    let q = at.back(h);
    let c = g.around.center();
    g.by = match g.handle {
        None => {
            let q = if mods.shift { crate::act::straight(g.from, q) } else { q };
            Affine::translate(q - g.from)
        }
        Some(99) => {
            let mut a = (q - c).atan2() - (g.from - c).atan2();
            let step = if mods.shift { std::f64::consts::PI / 12. } else { std::f64::consts::FRAC_PI_2 };
            let near = (a / step).round() * step;
            if mods.shift || (a - near).abs() < 0.03 {
                a = near;
            }
            Affine::rotate_about(a, c)
        }
        Some(i) => {
            let r = pulled(g.around, at, i, q, !mods.shift);
            let (sx, sy) = (r.width() / g.around.width().max(0.01), r.height() / g.around.height().max(0.01));
            Affine::new([sx, 0., 0., sy, r.x0 - g.around.x0 * sx, r.y0 - g.around.y0 * sy])
        }
    };
    let m = at.m * g.by;
    if let Some((t, r)) = &g.float {
        // As seen, the picture's top is the page's larger y, whichever way the page is turned.
        let corner = |x: f32, y: f32| {
            let seen = at.out_rect(*r);
            let on = at.back(pos2(seen.min.x + seen.width() * x, seen.min.y + seen.height() * y));
            let q = m * on;
            pos2(q.x as f32, q.y as f32)
        };
        let mut mesh = egui::Mesh::with_texture(t.id());
        for (x, y) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
            mesh.vertices.push(egui::epaint::Vertex { pos: corner(x, y), uv: pos2(x, y), color: Color32::WHITE });
        }
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        p.add(Shape::mesh(mesh));
    }
    let b = g.around;
    let mut v: Vec<Pos2> = [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1), (b.x0, b.y0)]
        .iter()
        .map(|c| {
            let q = m * Point::new(c.0, c.1);
            pos2(q.x as f32, q.y as f32)
        })
        .collect();
    ants(p, &v, Color32::WHITE, s.look.accent);
    v.clear();
    ui.ctx().set_cursor_icon(if g.handle == Some(99) { CursorIcon::Grabbing } else { CursorIcon::Move });
    ui.ctx().request_repaint();
    if down {
        return Some(g);
    }
    tab.unlift();
    let name = match g.handle {
        None => "Move",
        Some(99) => "Turn",
        _ => "Change Size",
    };
    turn(tab, s, at.id, &g.ids, g.by, name);
    if let Some((tex, rect)) = g.float.filter(|_| g.handle.is_none()) {
        let c = g.by.as_coeffs();
        let rect = rect + kurbo::Vec2::new(c[4], c[5]);
        tab.ghosts.push(Ghost { page: at.id, rev: tab.rev(at.id), tex, rect, back: vec![], seen: at.m });
    }
    None
}

/// A picture of some things of the page alone, as large as on the screen.
fn floating(tab: &Tab, s: &mut Shared, at: &PageAt, scene: &Scene, ids: &[usize]) -> Option<(egui::TextureHandle, kurbo::Rect)> {
    let (d, area) = take_items(&tab.doc, at.id, scene, ids)?;
    let ppp = s.ctx.pixels_per_point();
    let r = at.out_rect(area).intersect(at.rect.expand(500.));
    if !r.is_positive() {
        return None;
    }
    let min = pos2((r.min.x * ppp).floor() / ppp, (r.min.y * ppp).floor() / ppp);
    let (w, h) = (((r.max.x - min.x) * ppp).ceil().clamp(1., 6000.), ((r.max.y - min.y) * ppp).ceil().clamp(1., 6000.));
    let page = d.page_ids()[0];
    let m = Affine::scale(ppp as f64) * Affine::translate((-min.x as f64, -min.y as f64)) * at.m * d.page_matrix(page).inverse();
    let t = s.service.painter.draw(&d, page, m, w as u16, h as u16, &Paint { paper: false, notes: false, ..Paint::default() });
    let tex = s.ctx.load_texture("things", crate::service::image(t, false), egui::TextureOptions::LINEAR);
    Some((tex, at.back_rect(Rect::from_min_size(min, vec2(w, h) / ppp))))
}

fn turn(tab: &mut Tab, s: &mut Shared, page: Id, ids: &[usize], by: Affine, name: &str) {
    edit(tab, s, page, name, |e| {
        for i in ids {
            e.turn_item(*i, by);
        }
    });
}
/// One change to the things of a page, as a step.
fn edit(tab: &mut Tab, s: &mut Shared, page: Id, name: &str, f: impl FnOnce(&mut Editor)) {
    let scene = tab.items_now(&mut s.service, page);
    tab.change(name, page, |d| {
        let mut e = Editor::new(d, page, &scene);
        f(&mut e);
        e.finish();
    });
}

pub fn outline(_: &Ui, tab: &mut Tab, s: &mut Shared, pages: &[PageAt], p: &egui::Painter) {
    let Sel::Items { page, ids } = tab.sel.clone() else { return };
    if matches!(&tab.act, Act::Grab(g) if g.going) {
        return;
    }
    let Some(at) = pages.iter().find(|a| a.id == page) else { return };
    let scene = tab.items_now(&mut s.service, page);
    let Some(b) = around(&scene, &ids) else { return };
    if ids.len() > 1 {
        for i in ids.iter().filter_map(|i| scene.items.get(*i)) {
            p.rect_stroke(at.out_rect(i.bbox), 0., Stroke::new(1., Color32::from_rgba_unmultiplied(40, 100, 200, 140)), StrokeKind::Outside);
        }
    }
    let r = at.out_rect(b).expand(3.);
    ants(p, &[r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()], Color32::WHITE, s.look.accent);
    draw_handles(p, &spots(r), s.look.accent);
}

/// Move by the arrow keys; `by` is as seen on the page.
pub fn nudge(tab: &mut Tab, s: &mut Shared, page: Id, ids: &[usize], by: kurbo::Vec2) {
    turn(tab, s, page, ids, Affine::translate(by), "Move");
}

pub fn options(ui: &mut Ui, s: &mut Shared, tab: &mut Tab) {
    let Sel::Items { page, ids } = tab.sel.clone() else { return };
    let scene = tab.items_now(&mut s.service, page);
    let v: Vec<_> = ids.iter().filter_map(|i| scene.items.get(*i)).collect();
    let (Some(first), Some(b)) = (v.first(), around(&scene, &ids)) else { return };
    let image = matches!(first.kind, ItemKind::Image { .. });
    let title = match (v.len(), &first.kind) {
        (1, ItemKind::Image { w, h, .. }) => {
            let dpi = (*w as f64 / (first.ctm.as_coeffs()[0].hypot(first.ctm.as_coeffs()[1]) / 72.).max(0.01)).round();
            format!("Picture, {w} × {h}, {dpi} dpi")
        }
        (1, ItemKind::Path { .. }) => "Shape".into(),
        (1, _) => "Shading".into(),
        (n, _) => format!("{n} things"),
    };
    ui.label(egui::RichText::new(title).font(kit::strong(12.5)));
    ui.add_space(6.);
    let c = b.center();
    // As seen: a turned page turns what "left" means.
    let across = tab.doc.rotation(page) % 180 != 0;
    let flip = |x: bool| {
        let x = x != across;
        Affine::translate(c.to_vec2()) * Affine::scale_non_uniform(if x { -1. } else { 1. }, if x { 1. } else { -1. }) * Affine::translate(-c.to_vec2())
    };
    let quarter = std::f64::consts::FRAC_PI_2;
    for (icon, tip, by) in [
        ("rotl", "Turn left", Affine::rotate_about(quarter, c)),
        ("rotr", "Turn right", Affine::rotate_about(-quarter, c)),
        ("fliph", "Flip left and right", flip(true)),
        ("flipv", "Flip top and bottom", flip(false)),
    ] {
        if kit::icon_button(ui, s, icon, vec2(24., 22.), false, true).on_hover_text(tip).clicked() {
            turn(tab, s, page, &ids, by, tip);
        }
    }
    for (icon, tip, under) in [("front", "Bring to front", false), ("behind", "Send to back", true)] {
        if kit::icon_button(ui, s, icon, vec2(24., 22.), false, true).on_hover_text(tip).clicked() {
            let mut order = ids.clone();
            order.sort_unstable();
            if under {
                order.reverse();
            }
            edit(tab, s, page, tip, |e| order.iter().for_each(|i| e.lift_item(*i, Affine::IDENTITY, under)));
            tab.sel = Sel::None;
        }
    }
    kit::sep(ui, s, 20.);
    let paths: Vec<usize> = ids.iter().copied().filter(|i| matches!(scene.items[*i].kind, ItemKind::Path { .. })).collect();
    if let Some(ItemKind::Path { fill, stroke }) = paths.first().map(|i| &scene.items[*i].kind) {
        let it = &scene.items[paths[0]];
        let rgb = |c: [u8; 3]| c.map(|c| c as f32 / 255.);
        if *fill {
            ui.label("Fill");
            let mut c = Some(rgb(it.fill));
            if kit::color_button(ui, s, &mut c, false, "Fill color") {
                edit(tab, s, page, "Change Color", |e| paths.iter().for_each(|i| e.dye_item(*i, c, None, None, None)));
            }
        }
        if *stroke {
            ui.label("Line");
            let mut c = Some(rgb(it.line));
            if kit::color_button(ui, s, &mut c, false, "Line color") {
                edit(tab, s, page, "Change Color", |e| paths.iter().for_each(|i| e.dye_item(*i, None, c, None, None)));
            }
            let mut w = it.line_width;
            let r = ui.add(egui::DragValue::new(&mut w).range(0.0..=100.).speed(0.05).max_decimals(2).suffix(" pt"));
            if r.changed() && !r.dragged() || r.drag_stopped() {
                edit(tab, s, page, "Line Width", |e| paths.iter().for_each(|i| e.dye_item(*i, None, None, Some(w), None)));
            }
        }
    }
    kit::combo("see through").selected_text("Opacity").width(76.).show_ui(ui, |ui| {
        for o in [100, 75, 50, 25, 10] {
            if ui.selectable_label(false, format!("{o}%")).clicked() {
                edit(tab, s, page, "Opacity", |e| ids.iter().for_each(|i| e.dye_item(*i, None, None, None, Some(o as f32 / 100.))));
            }
        }
    }).response.accessible_name("Opacity");
    if image && v.len() == 1 {
        if ui.button("Replace…").clicked() {
            s.things = Some((page, ids[0], true));
        }
        if ui.button("Save Picture…").clicked() {
            s.things = Some((page, ids[0], false));
        }
    }
    if ui.button("Delete").clicked() {
        s.cmds.push(Cmd::Delete);
    }
}

/// Replace a picture, or save it: things that need a file dialog.
pub fn with_file(app: &mut App, page: Id, item: usize, replace: bool) {
    let Some((t, s)) = app.both() else { return };
    let scene = t.items_now(&mut s.service, page);
    let Some(it) = scene.items.get(item) else { return };
    let ItemKind::Image { id, .. } = &it.kind else { return };
    if replace {
        platform::ask_open(app, Ask::new("Replace Picture", &[platform::PICTURES]), false, move |app, v| {
            let Some(b) = v.into_iter().next().and_then(|p| crate::create::known(p).read().ok()) else { return };
            let Some((t, s)) = app.both() else { return };
            let scene = t.items_now(&mut s.service, page);
            let mut bad = None;
            t.change("Replace Picture", page, |d| match d.add_picture(&b) {
                Ok(p) => {
                    let mut e = Editor::new(d, page, &scene);
                    e.swap_image(item, p.id, p.w as f64, p.h as f64);
                    e.finish();
                }
                Err(e) => bad = Some(e),
            });
            if let Some(e) = bad {
                app.say(&e, true);
            }
        });
        return;
    }
    // Photos are saved as they are; everything else as PNG.
    let raw = id.and_then(|i| {
        let o = t.doc.get(i);
        let st = o.as_stream()?;
        let plain = matches!(&*t.doc.key(&st.dict, "Filter"), papermoth_core::Obj::Name(n) if n == "DCTDecode") && !st.dict.has("SMask");
        plain.then(|| t.doc.stream_raw(i))?
    });
    let (bytes, ext) = match raw {
        Some(b) => (b, "jpg"),
        None => {
            let p = match id {
                Some(i) => s.service.painter.image(&t.doc, *i),
                None => take_items(&t.doc, page, &scene, &[item]).map(|(d, r)| {
                    let k = 300. / 72.;
                    let g = s.service.painter.whole(&d, d.page_ids()[0], k, &Paint::default());
                    let _ = r;
                    papermoth_core::images::Pixels { w: g.w as u32, h: g.h as u32, n: 4, data: g.rgba }
                }),
            };
            let Some(p) = p else { return app.say("This picture cannot be read.", true) };
            (papermoth_core::images::to_png(&p), "png")
        }
    };
    let name = format!("{} picture.{ext}", crate::files::stem(&t.name));
    crate::panels::save_bytes(app, &name, bytes);
}

pub fn ask_image(app: &mut App, page: Id, r: Option<kurbo::Rect>, at: Point) {
    platform::ask_open(app, Ask::new("Add Picture", &[platform::PICTURES]), false, move |app, v| {
        let Some(f) = v.into_iter().next() else { return };
        match crate::create::known(f).read() {
            Ok(b) => put_picture(app, page, r, at, &b),
            Err(e) => app.say(&e.to_string(), true),
        }
    });
}
/// Put a picture onto the page itself.
pub fn put_picture(app: &mut App, page: Id, r: Option<kurbo::Rect>, at: Point, b: &[u8]) {
    let Some((t, s)) = app.both() else { return };
    let box_ = t.doc.crop_box(page);
    let turned = t.doc.rotation(page).rem_euclid(360) as f64;
    let mut bad = None;
    t.change("Add Picture", page, |d| match d.add_picture(b) {
        Ok(p) => {
            let (w, h) = p.points();
            let (w, h) = if w * h <= 0. { (100., 100.) } else { (w, h) };
            // Into the box that was drawn, or as large as it is if that fits on the page.
            let (sw, sh) = if turned % 180. != 0. { (h, w) } else { (w, h) };
            let k = match r {
                Some(r) => (r.width() / sw).min(r.height() / sh),
                None => (box_.width() * 0.8 / sw).min(box_.height() * 0.8 / sh).min(1.),
            };
            let c = match r {
                Some(r) => r.center(),
                None => {
                    let (hw, hh) = (sw * k / 2., sh * k / 2.);
                    Point::new(at.x.clamp(box_.x0 + hw, (box_.x1 - hw).max(box_.x0 + hw)), at.y.clamp(box_.y0 + hh, (box_.y1 - hh).max(box_.y0 + hh)))
                }
            };
            let m = Affine::translate(c.to_vec2()) * Affine::rotate(turned.to_radians()) * Affine::scale(k) * Affine::translate((-w / 2., -h / 2.)) * Affine::scale_non_uniform(w, h) * p.m;
            d.stamp_page(page, p.id, m, false, None);
        }
        Err(e) => bad = Some(e),
    });
    if let Some(e) = bad {
        return app.say(&e, true);
    }
    let scene = t.items_now(&mut s.service, page);
    if let Some(i) = scene.items.iter().rposition(|i| matches!(i.kind, ItemKind::Image { .. })) {
        s.tool = Tool::EditObject;
        t.sel = Sel::Items { page, ids: vec![i] };
    }
}

pub fn copy(tab: &mut Tab, s: &mut Shared) -> bool {
    let Sel::Items { page, ids } = tab.sel.clone() else { return false };
    let scene = tab.items_now(&mut s.service, page);
    let Some((doc, rect)) = take_items(&tab.doc, page, &scene, &ids) else { return false };
    // Other programs get a picture.
    let k = (2400. / rect.width().max(rect.height()).max(1.)).min(4.);
    let g = s.service.painter.whole(&doc, doc.page_ids()[0], k, &Paint { paper: false, ..Paint::default() });
    let mut rgba = g.rgba;
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 {
            for c in &mut p[..3] {
                *c = (*c as u32 * 255 / a).min(255) as u8;
            }
        }
    }
    platform::copy_picture(g.w, g.h, rgba);
    s.clip = Some(Clip::Items(Taken { doc, rect, page, times: 0 }));
    s.clip_words.clear();
    s.say("Copied.", false);
    true
}

pub fn paste(app: &mut App, mut x: Taken) {
    let Some((t, s)) = app.both() else { return };
    let i = t.page();
    let page = t.page_id(i);
    x.times += 1;
    // On the same page a little beside the first; on another in the same place, if it is on the page.
    let mut by = kurbo::Vec2::ZERO;
    if page == x.page {
        by = kurbo::Vec2::new(12., -12.) * x.times as f64;
    }
    let b = t.doc.crop_box(page);
    if !b.contains((x.rect + by).center()) {
        by = b.center() - x.rect.center();
    }
    s.clip = Some(Clip::Items(x.clone()));
    t.change("Paste", page, |d| {
        let f = d.import_page_form(&x.doc, x.doc.page_ids()[0]);
        d.stamp_page(page, f, Affine::translate(x.rect.origin().to_vec2() + by), false, None);
    });
    let scene = t.items_now(&mut s.service, page);
    // The new group is the last on the page; what it holds comes right after it.
    if let Some(g) = scene.items.iter().rposition(|i| i.stream == 0 && matches!(i.kind, ItemKind::Form { .. })) {
        let ids: Vec<usize> = (g + 1..scene.items.len()).filter(|i| !matches!(scene.items[*i].kind, ItemKind::Form { .. })).collect();
        if !ids.is_empty() {
            s.tool = Tool::EditObject;
            t.sel = Sel::Items { page, ids };
        }
    }
}

pub fn delete(tab: &mut Tab, s: &mut Shared) {
    let Sel::Items { page, ids } = tab.sel.clone() else { return };
    edit(tab, s, page, "Delete", |e| ids.iter().for_each(|i| e.drop_item(*i)));
    tab.sel = Sel::None;
}

pub fn select_all(tab: &mut Tab, s: &mut Shared) {
    let page = tab.page_id(tab.page());
    let scene = tab.items_now(&mut s.service, page);
    let whole = tab.doc.crop_box(page);
    // A sheet of color behind everything is not what people mean.
    let ids: Vec<usize> = (0..scene.items.len())
        .filter(|i| {
            let it = &scene.items[*i];
            !matches!(it.kind, ItemKind::Form { .. }) && !(matches!(it.kind, ItemKind::Path { .. }) && it.bbox.area() > whole.area() * 0.95)
        })
        .collect();
    tab.sel = if ids.is_empty() { Sel::None } else { Sel::Items { page, ids } };
}
