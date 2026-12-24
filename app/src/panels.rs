//! The panels at the left: pages, bookmarks, attachments, layers, fields, search, history;
//! and the list of comments at the bottom.

use crate::act::Sel;
use crate::app::{App, Clip, Shared};
use crate::command::{Cmd, M, Panel};
use crate::kit;
use crate::platform::{self, Ask};
use crate::popup::{self, when};
use crate::tab::Tab;
use crate::theme::{hline, shade};
use egui::{Align, Align2, Color32, Id as Eid, Key, Layout, Rangef, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};
use papermoth_core::Id;
use papermoth_core::annots::{Annot, Kind};
use papermoth_core::outline::{Dest, Outline, Target, View as At};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

const HEAD: f32 = 26.;

pub fn show(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    let look = app.s.look.clone();
    let p = ui.painter().clone();
    p.rect_filled(r, 0., look.panel);
    crate::theme::vline(&p, r.max.x - 1., r.y_range(), look.edge);
    let Some(which) = app.tabs[app.now].panel else { return };
    let head = Rect::from_min_size(r.min, vec2(r.width() - 1., HEAD));
    shade(&p, head, look.bar);
    hline(&p, head.x_range(), head.max.y - 1., look.edge.gamma_multiply(0.8));
    p.text(head.min + vec2(9., 13.), Align2::LEFT_CENTER, which.title(), kit::strong(12.5), look.text);
    let x = Rect::from_center_size(pos2(head.max.x - 13., head.center().y), vec2(17., 17.));
    let c = ui.interact(x, ui.scope_id().with("close panel"), Sense::click());
    kit::told(&c, egui::Role::Button, "Close Panel", false);
    if c.hovered() {
        p.rect(x, 1., look.hot.1, Stroke::new(1., look.hot_edge), StrokeKind::Inside);
    }
    for v in [vec2(3., 3.), vec2(3., -3.)] {
        p.line_segment([x.center() - v, x.center() + v], Stroke::new(1.4, look.weak));
    }
    if c.clicked() {
        app.tabs[app.now].panel = None;
    }
    // Buttons of the panel stand in its title.
    let tools = Rect::from_min_max(pos2(head.min.x + 74., head.min.y), pos2(x.min.x - 3., head.max.y));
    let body = Rect::from_min_max(pos2(r.min.x, head.max.y), pos2(r.max.x - 1., r.max.y));
    ui.scope_builder(UiBuilder::new().id_salt("panel tools").max_rect(tools).layout(Layout::right_to_left(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 1.;
        head_tools(ui, app, which);
    });
    ui.scope_builder(UiBuilder::new().id_salt("panel body").max_rect(body), |ui| {
        ui.set_clip_rect(body.intersect(ui.clip_rect()));
        match which {
            Panel::Pages => pages(ui, app),
            Panel::Bookmarks => bookmarks(ui, app),
            Panel::Attachments => attachments(ui, app),
            Panel::Layers => layers(ui, app),
            Panel::Fields => fields(ui, app),
            Panel::Search => search(ui, app),
            Panel::History => history(ui, app),
            Panel::Signatures => crate::signing::panel(ui, app),
            Panel::Comments => {}
        }
    });
}

fn head_tools(ui: &mut Ui, app: &mut App, which: Panel) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let b = |ui: &mut Ui, s: &mut Shared, c: Cmd| {
        let ok = crate::state::can(Some(t), s, c);
        let r = kit::icon_button(ui, s, c.icon(), vec2(22., 21.), false, ok);
        if kit::hint(r, s, c).clicked() {
            s.cmds.push(c);
        }
    };
    match which {
        Panel::Pages => {
            for c in [Cmd::DeletePages, Cmd::RotateRight, Cmd::RotateLeft, Cmd::ExtractPages, Cmd::InsertPages] {
                b(ui, s, c);
            }
        }
        Panel::Bookmarks => b(ui, s, Cmd::AddBookmark),
        Panel::Attachments => b(ui, s, Cmd::AttachToFile),
        _ => {}
    }
}

/// Words in the middle of an empty panel.
pub fn empty(ui: &mut Ui, s: &Shared, t: &str) {
    ui.add_space(16.);
    ui.vertical_centered(|ui| {
        ui.set_max_width(ui.available_width() - 24.);
        ui.label(egui::RichText::new(t).size(12.).color(s.look.weak));
    });
}

// ---- Pages -------------------------------------------------------------------------------

/// Where files dropped at a point would go in between the pages.
pub fn drop_place(ctx: &egui::Context, p: egui::Pos2) -> Option<usize> {
    let (area, cells) = ctx.data(|d| d.get_temp::<(Rect, Vec<(usize, Rect)>)>(Eid::unique("page cells")))?;
    area.contains(p).then(|| place_in(&cells, p))
}
/// The gap between cells that is nearest to a point.
fn place_in(cells: &[(usize, Rect)], p: egui::Pos2) -> usize {
    let one = cells.len() < 2 || cells[0].1.min.y != cells[1].1.min.y;
    let mut best = (f32::MAX, 0);
    for (i, r) in cells {
        let (a, b) = if one {
            ((p.y - r.min.y).abs(), (p.y - r.max.y).abs())
        } else {
            let dy = (p.y - r.center().y).abs() * 3.;
            ((p.x - r.min.x).abs() + dy, (p.x - r.max.x).abs() + dy)
        };
        if a < best.0 {
            best = (a, *i);
        }
        if b < best.0 {
            best = (b, *i + 1);
        }
    }
    best.1
}

fn pages(ui: &mut Ui, app: &mut App) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let area = ui.max_rect();
    let sizes = t.sizes();
    let n = sizes.len();
    let big = s.prefs.thumb;
    let (cw, gap) = (big + 18., 6.);
    let cols = (((area.width() - 16.) / cw).floor() as usize).clamp(1, 60);
    // Rows are as high as their tallest page.
    let turn = t.views[t.focus].turn;
    let shown = |i: usize| {
        let (w, h) = sizes[i];
        let (w, h) = if turn % 2 == 1 { (h, w) } else { (w, h) };
        let k = (big / w).min(big * 1.42 / h);
        vec2(w * k, h * k)
    };
    let rows = n.div_ceil(cols);
    let id = Eid::unique(("thumb rows", t.id));
    let key = (t.shape, cols, big.to_bits(), turn);
    type Rows = ((u64, usize, u32, u8), std::sync::Arc<Vec<f32>>);
    let tops = match ui.data(|d| d.get_temp::<Rows>(id)).filter(|c| c.0 == key) {
        Some(c) => c.1,
        None => {
            let mut v = vec![0f32];
            for r in 0..rows {
                let h = (r * cols..((r + 1) * cols).min(n)).map(|i| shown(i).y).fold(0., f32::max);
                v.push(v[r] + h + 24. + gap);
            }
            let v = std::sync::Arc::new(v);
            ui.data_mut(|d| d.insert_temp::<Rows>(id, (key, v.clone())));
            v
        }
    };
    let now_page = t.page();
    let mut todo: Option<(BTreeSet<usize>, usize, bool)> = None;
    let scroll = egui::ScrollArea::vertical().id_salt(("thumbs", t.id)).auto_shrink(false);
    let left = ((area.width() - 12. - cols as f32 * cw) / 2.).max(0.);
    let out = scroll.show_viewport(ui, |ui, seen| {
        ui.set_height(tops[rows] + 6.);
        ui.set_width(area.width() - 12.);
        let o = ui.min_rect().min + vec2(left, 6.);
        let first = tops.partition_point(|y| *y < seen.min.y).saturating_sub(1);
        let mut cells = vec![];
        for r in first..rows {
            if tops[r] > seen.max.y {
                break;
            }
            for i in r * cols..((r + 1) * cols).min(n) {
                let c = Rect::from_min_size(o + vec2((i % cols) as f32 * cw, tops[r]), vec2(cw, tops[r + 1] - tops[r]));
                cells.push((i, c));
                let resp = ui.interact(c, ui.scope_id().with(("thumb", i)), Sense::click_and_drag());
                kit::told(&resp, egui::Role::Button, &format!("Page {}", t.page_name(i)), t.picked.contains(&i));
                let z = shown(i);
                let pic = Rect::from_min_size(pos2((c.center().x - z.x / 2.).floor(), c.max.y - 24. - gap - z.y), z);
                let on = t.picked.contains(&i);
                let p = ui.painter().clone();
                if on {
                    shade(&p, c.shrink2(vec2(2., 0.)), s.look.on);
                    p.rect_stroke(c.shrink2(vec2(2., 0.)), 1., Stroke::new(1., s.look.on_edge), StrokeKind::Inside);
                } else if resp.hovered() {
                    p.rect_filled(c.shrink2(vec2(2., 0.)), 1., s.look.pick.gamma_multiply(0.5));
                }
                crate::view::draw_small(t, s, &p, i, pic, 900 - (r as i32 - first as i32) * 10);
                if i == now_page {
                    p.rect_stroke(pic.expand(2.), 0., Stroke::new(2., s.look.accent), StrokeKind::Outside);
                }
                let name = t.page_name(i);
                let g = kit::cut(&p, &name, if i == now_page { kit::strong(11.5) } else { kit::font(11.5) }, cw - 8., s.look.text);
                p.galley(pos2(c.center().x - g.size().x / 2., pic.max.y + 5.), g, s.look.text);
                let m = ui.input(|i| i.modifiers);
                if resp.clicked() {
                    if m.shift {
                        let (a, b) = (t.pick_from.min(i), t.pick_from.max(i));
                        t.picked = (a..=b).collect();
                    } else if m.command {
                        if !t.picked.remove(&i) {
                            t.picked.insert(i);
                        }
                        t.pick_from = i;
                    } else {
                        t.picked = [i].into();
                        t.pick_from = i;
                        t.view().go_page(i, true);
                    }
                }
                if resp.secondary_clicked() && !on {
                    t.picked = [i].into();
                    t.pick_from = i;
                }
                if resp.drag_started() {
                    if !on {
                        t.picked = [i].into();
                        t.pick_from = i;
                    }
                    s.drag_pages = Some((t.id, t.picked.iter().copied().collect()));
                }
                resp.context_menu(|ui| {
                    use Cmd::*;
                    let v: Vec<M> = [
                        Some(InsertPages), Some(InsertBlank), Some(ExtractPages), Some(ReplacePages), Some(DeletePages), Some(DuplicatePages), None,
                        Some(Cut), Some(Copy), Some(Paste), None, Some(RotateLeft), Some(RotateRight), Some(CropPages), Some(NumberPages), None, Some(Print),
                    ]
                    .into_iter()
                    .map(|c| c.map_or(M::Sep, M::C))
                    .collect();
                    kit::menu(ui, s, Some(t), &v);
                });
            }
        }
        ui.data_mut(|d| d.insert_temp(Eid::unique("page cells"), (area, cells.clone())));
        // Dragged pages, from here or from another document, or files from outside.
        let files = ui.input(|i| !i.raw.hovered_files.is_empty());
        let m = ui.input(|i| i.pointer.hover_pos().or(i.pointer.latest_pos()));
        if let Some(m) = m.filter(|m| (s.drag_pages.is_some() || files) && area.contains(*m)) {
            let to = place_in(&cells, m);
            // A bar where they would go.
            let at = cells.iter().find(|c| c.0 == to).map(|c| (c.1, false)).or(cells.last().map(|c| (c.1, true)));
            if let Some((c, after)) = at {
                let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, Eid::unique("drop bar")));
                if cols == 1 {
                    let y = if after { c.max.y - 2. } else { c.min.y - 3. };
                    p.rect_filled(Rect::from_min_max(pos2(c.min.x, y - 1.5), pos2(c.max.x, y + 1.5)), 0., s.look.accent);
                } else {
                    let x = if after { c.max.x } else { c.min.x };
                    p.rect_filled(Rect::from_min_max(pos2(x - 1.5, c.min.y), pos2(x + 1.5, c.max.y - 8.)), 0., s.look.accent);
                }
            }
            // Go on when the pointer is near the end of the list.
            let d = if m.y < area.min.y + 24. { 9. } else if m.y > area.max.y - 24. { -9. } else { 0. };
            if d != 0. {
                ui.scroll_with_delta(vec2(0., d));
                ui.ctx().request_repaint();
            }
            if let Some((from, v)) = s.drag_pages.clone()
                && ui.input(|i| i.pointer.any_released())
            {
                let copy = ui.input(|i| i.modifiers.alt) || from != t.id;
                if from == t.id {
                    todo = Some((v.into_iter().collect(), to, copy));
                } else {
                    s.dropped = Some((t.id, from, v, to));
                }
            }
        }
        if let Some(i) = t.thumb_goto.take() {
            let r = Rect::from_min_size(o + vec2(0., tops[i / cols]), vec2(cw, tops[i / cols + 1] - tops[i / cols]));
            ui.scroll_to_rect(r, None);
        }
    });
    let _ = out;
    // Follow the reader.
    let fid = Eid::unique(("thumb follows", t.id));
    let last = ui.data(|d| d.get_temp::<usize>(fid));
    if last != Some(now_page) {
        ui.data_mut(|d| d.insert_temp(fid, now_page));
        t.thumb_goto = Some(now_page);
        ui.ctx().request_repaint();
    }
    // Bigger and smaller pictures with the wheel and the command key, or a slider.
    if area.contains(ui.input(|i| i.pointer.hover_pos().unwrap_or_default())) {
        let z = ui.input(|i| i.zoom_delta());
        if z != 1. {
            s.prefs.thumb = (s.prefs.thumb * z).clamp(48., 420.);
        }
    }
    if let Some((v, to, copy)) = todo {
        let ids = t.doc.page_ids();
        let pick: Vec<Id> = v.iter().filter_map(|i| ids.get(*i).copied()).collect();
        let k = pick.len();
        if copy {
            let first = t.change("Copy Pages", crate::tab::Touch::Order, |d| {
                let from = d.clone();
                d.import_pages(&from, &pick, to);
                to
            });
            t.picked = (first..first + k).collect();
        } else {
            let before = v.iter().filter(|i| **i < to).count();
            t.change("Move Pages", crate::tab::Touch::Order, |d| d.move_pages(&pick, to));
            let first = to - before;
            t.picked = (first..first + k).collect();
        }
        t.pick_from = *t.picked.first().unwrap_or(&0);
    }
}

/// The picture that hangs on the pointer while pages are dragged.
pub fn dragging(ui: &Ui, s: &mut Shared) {
    let Some((_, v)) = &s.drag_pages else { return };
    let Some(m) = ui.input(|i| i.pointer.latest_pos()) else { return };
    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Eid::unique("dragged pages")));
    let r = Rect::from_min_size(m + vec2(10., 8.), vec2(34., 44.));
    for k in (0..v.len().min(3)).rev() {
        let q = r.translate(vec2(k as f32 * 3., k as f32 * 3.));
        p.rect(q, 0., Color32::WHITE, Stroke::new(1., Color32::from_gray(110)), StrokeKind::Inside);
    }
    p.text(r.center(), Align2::CENTER_CENTER, v.len().to_string(), kit::strong(15.), Color32::from_rgb(30, 70, 150));
    if ui.input(|i| !i.pointer.any_down()) {
        s.drag_pages = None;
    }
    ui.ctx().request_repaint();
}

// ---- Bookmarks ---------------------------------------------------------------------------

/// The state of the tree while it is used.
#[derive(Clone, Default)]
struct Tree {
    pick: Vec<usize>,
    rename: Option<(Vec<usize>, String, bool)>,
    drag: Option<Vec<usize>>,
}

enum Do {
    Go(Target),
    Open(Vec<usize>),
    Name(Vec<usize>, String),
    Remove(Vec<usize>),
    /// Move the first before (0), into (1) or after (2) the second.
    Move(Vec<usize>, Vec<usize>, u8),
    Here(Vec<usize>),
    Bold(Vec<usize>),
    All(bool),
}

/// The bookmarks as lines, without those inside closed ones, and the page each leads to.
#[derive(Default)]
pub struct MarkLines {
    of: Option<Arc<Vec<Outline>>>,
    lines: Arc<Vec<(Vec<usize>, Outline, Option<usize>)>>,
}

fn bookmarks(ui: &mut Ui, app: &mut App) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let v = t.outline().clone();
    if v.is_empty() {
        empty(ui, s, "This document has no bookmarks. The button above marks the place you are at.");
        return;
    }
    let id = Eid::unique(("tree", t.id));
    let mut tree = ui.data(|d| d.get_temp::<Tree>(id)).unwrap_or_default();
    // The last bookmark at or before this page is the one you are in.
    let here = t.page();
    fn look(v: &[Outline], path: &mut Vec<usize>, f: &mut dyn FnMut(&Outline, &[usize])) {
        for (i, o) in v.iter().enumerate() {
            path.push(i);
            f(o, path);
            if o.open {
                look(&o.kids, path, f);
            }
            path.pop();
        }
    }
    if !t.mark_lines.of.as_ref().is_some_and(|o| Arc::ptr_eq(o, &v)) {
        let places = t.places();
        let mut lines = vec![];
        look(&v, &mut vec![], &mut |o, p| {
            let page = if let Some(Target::Page(d)) = &o.target { places.get(&d.page).copied() } else { None };
            // Only the line itself is needed, not what is inside.
            let kids = if o.kids.is_empty() { vec![] } else { vec![Outline::default()] };
            let o = Outline { kids, title: o.title.clone(), target: o.target.clone(), open: o.open, bold: o.bold, italic: o.italic, color: o.color, id: o.id };
            lines.push((p.to_vec(), o, page));
        });
        t.mark_lines = MarkLines { of: Some(v.clone()), lines: Arc::new(lines) };
    }
    let lines = t.mark_lines.lines.clone();
    let mut current: Option<(usize, usize)> = None;
    for (k, l) in lines.iter().enumerate() {
        if let Some(i) = l.2.filter(|i| *i <= here && current.is_none_or(|c| *i >= c.0)) {
            current = Some((i, k));
        }
    }
    let current = current.map_or(usize::MAX, |c| c.1);
    let mut todo = None;
    let ok = crate::state::allowed(t).change;
    crate::kit::rows(ui, egui::ScrollArea::vertical().id_salt(("marks", t.id)).auto_shrink(false), 21., lines.len(), |ui, rows| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for k in rows {
            let (path, o, _) = &lines[k];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 21.), Sense::click_and_drag());
            kit::told(&resp, egui::Role::TreeItem, &o.title, tree.pick == *path);
            let p = ui.painter().clone();
            let x = r.min.x + 6. + (path.len() - 1) as f32 * 14.;
            if tree.pick == *path {
                shade(&p, r, s.look.on);
            } else if resp.hovered() {
                p.rect_filled(r, 0., s.look.pick.gamma_multiply(0.6));
            }
            if !o.kids.is_empty() {
                let b = Rect::from_center_size(pos2(x + 5., r.center().y), vec2(9., 9.));
                let c = ui.interact(b.expand(4.), ui.scope_id().with(("open", k)), Sense::click());
                kit::told(&c, egui::Role::Button, if o.open { "Close Bookmark" } else { "Open Bookmark" }, o.open);
                p.rect(b, 0., s.look.field, Stroke::new(1., if c.hovered() { s.look.accent } else { s.look.weak }), StrokeKind::Inside);
                let m = b.center();
                p.line_segment([m - vec2(2.5, 0.), m + vec2(2.5, 0.)], Stroke::new(1.2, s.look.text));
                if !o.open {
                    p.line_segment([m - vec2(0., 2.5), m + vec2(0., 2.5)], Stroke::new(1.2, s.look.text));
                }
                if c.clicked() {
                    todo = Some(if ui.input(|i| i.modifiers.alt) { Do::All(!o.open) } else { Do::Open(path.clone()) });
                }
            }
            let w = r.max.x - x - 20.;
            if let Some((rp, text, fresh)) = tree.rename.as_mut().filter(|n| n.0 == *path) {
                let q = Rect::from_min_max(pos2(x + 13., r.min.y + 1.), r.max - vec2(3., 1.));
                let e = ui.put(q, egui::TextEdit::singleline(text).id(id.with("name")).margin(vec2(2., 1.))).accessible_name("Name");
                if *fresh {
                    *fresh = false;
                    e.request_focus();
                    crate::bars::select_all(ui, e.id, text.chars().count());
                }
                if e.lost_focus() {
                    if !ui.input(|i| i.key_pressed(Key::Escape)) {
                        todo = Some(Do::Name(rp.clone(), text.clone()));
                    }
                    tree.rename = None;
                }
            } else {
                let c = match o.color {
                    None | Some([0., 0., 0.]) => s.look.text,
                    Some(c) => kit::color32(c),
                };
                let bold = o.bold || k == current;
                s.say_at(&p, pos2(x + 15., r.min.y + 3.), &o.title, bold, 12.5, w, c);
            }
            if resp.clicked() {
                tree.pick = path.clone();
                todo = o.target.clone().map(Do::Go);
            }
            if resp.double_clicked() && ok {
                tree.rename = Some((path.clone(), o.title.clone(), true));
            }
            if resp.drag_started() && ok {
                tree.drag = Some(path.clone());
                tree.pick = path.clone();
            }
            // Above, onto, or below another one.
            if let Some(from) = tree.drag.clone()
                && let Some(m) = ui.input(|i| i.pointer.latest_pos())
                && r.contains(m)
                && !path.starts_with(&from)
            {
                let f = (m.y - r.min.y) / r.height();
                let how = if f < 0.3 { 0 } else if f > 0.7 { 2 } else { 1 };
                match how {
                    1 => {
                        p.rect_stroke(r, 0., Stroke::new(2., s.look.accent), StrokeKind::Inside);
                    }
                    h => hline(&p, Rangef::new(x, r.max.x), if h == 0 { r.min.y } else { r.max.y - 1. }, s.look.accent),
                }
                if ui.input(|i| i.pointer.any_released()) {
                    todo = Some(Do::Move(from, path.clone(), how));
                }
            }
            resp.context_menu(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let l = |ui: &mut Ui, t: &str, on: bool| {
                    let c = kit::menu_line(ui, s, &kit::Line { icon: "", title: t, key: "", on: false, enabled: on, sub: false }).clicked();
                    if c {
                        ui.close();
                    }
                    c
                };
                if l(ui, "Rename", ok) {
                    tree.rename = Some((path.clone(), o.title.clone(), true));
                }
                if l(ui, "Point to This Place", ok) {
                    todo = Some(Do::Here(path.clone()));
                }
                if l(ui, if o.bold { "Not Bold" } else { "Bold" }, ok) {
                    todo = Some(Do::Bold(path.clone()));
                }
                if l(ui, "Delete", ok) {
                    todo = Some(Do::Remove(path.clone()));
                }
                kit::menu_sep(ui, s);
                let l = |ui: &mut Ui, t: &str| {
                    let c = kit::menu_line(ui, s, &kit::Line { icon: "", title: t, key: "", on: false, enabled: true, sub: false }).clicked();
                    if c {
                        ui.close();
                    }
                    c
                };
                if l(ui, "Open All") {
                    todo = Some(Do::All(true));
                }
                if l(ui, "Close All") {
                    todo = Some(Do::All(false));
                }
            });
            kit::tip(resp, s, &o.title);
        }
    });
    if ui.input(|i| !i.pointer.any_down()) && tree.drag.is_some() && !matches!(todo, Some(Do::Move(..))) {
        tree.drag = None;
    }
    if let Some(d) = todo {
        tree_do(t, s, &mut tree, v.to_vec(), d);
    }
    ui.data_mut(|d| d.insert_temp(id, tree));
}

fn tree_do(t: &mut Tab, s: &mut Shared, tree: &mut Tree, mut v: Vec<Outline>, d: Do) {
    use papermoth_core::outline::{at_mut, write};
    let title = match &d {
        Do::Go(x) => {
            s.follow = Some(x.clone());
            return;
        }
        Do::Open(p) => {
            // Opening a branch is not a change of the document.
            if let Some(o) = at_mut(&mut v, p) {
                o.open ^= true;
            }
            t.put_outline(v);
            return;
        }
        Do::All(on) => {
            fn all(v: &mut [Outline], on: bool) {
                for o in v {
                    o.open = on;
                    all(&mut o.kids, on);
                }
            }
            all(&mut v, *on);
            t.put_outline(v);
            return;
        }
        Do::Name(..) => "Rename Bookmark",
        Do::Remove(_) => "Delete Bookmark",
        Do::Move(..) => "Move Bookmark",
        Do::Here(_) => "Set Bookmark",
        Do::Bold(_) => "Change Bookmark",
    };
    match d {
        Do::Name(p, n) => {
            let n = n.trim();
            match at_mut(&mut v, &p) {
                Some(o) if o.title != n && !n.is_empty() => o.title = n.into(),
                _ => return,
            }
        }
        Do::Remove(p) => {
            take(&mut v, &p);
            tree.pick.clear();
        }
        Do::Move(from, to, how) => {
            tree.drag = None;
            let Some(o) = take(&mut v, &from) else { return };
            // Taking it out may have moved the goal up by one.
            let mut to = to;
            let l = from.len() - 1;
            if to.len() > l && to[..l] == from[..l] && to[l] > from[l] {
                to[l] -= 1;
            }
            if how == 1 {
                if let Some(x) = at_mut(&mut v, &to) {
                    x.kids.push(o);
                    x.open = true;
                }
            } else {
                let (last, up) = to.split_last().unwrap();
                let list = if up.is_empty() { &mut v } else { &mut at_mut(&mut v, up).unwrap().kids };
                let i = (*last + (how == 2) as usize).min(list.len());
                list.insert(i, o);
            }
            tree.pick.clear();
        }
        Do::Here(p) => {
            let target = here(t);
            if let Some(o) = at_mut(&mut v, &p) {
                o.target = Some(target);
            }
        }
        Do::Bold(p) => {
            if let Some(o) = at_mut(&mut v, &p) {
                o.bold ^= true;
            }
        }
        _ => {}
    }
    let w = v.clone();
    t.change(title, crate::tab::Touch::None, |d| write(d, &w));
    t.put_outline(v);
}
fn take(v: &mut Vec<Outline>, p: &[usize]) -> Option<Outline> {
    let (last, up) = p.split_last()?;
    let list = if up.is_empty() { v } else { &mut papermoth_core::outline::at_mut(v, up)?.kids };
    (*last < list.len()).then(|| list.remove(*last))
}

/// The place the reader is at, as a target.
pub fn here(t: &mut Tab) -> Target {
    let sp = t.view().spot();
    let page = t.page_id(sp.page);
    let m = t.doc.page_matrix(page).inverse();
    let p = m * kurbo::Point::new(sp.off.0.max(0.), sp.off.1.max(0.));
    Target::Page(Dest { page, view: At::At(Some(p.x), Some(p.y), None) })
}

/// Mark this place; the chosen words become the title.
pub fn add_bookmark(app: &mut App) {
    let words = {
        let Some((t, s)) = app.both() else { return };
        let w = crate::act::chosen_words(t, s, true);
        w.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let Some(t) = app.tab() else { return };
    let title = if words.is_empty() { format!("Page {}", t.page_name(t.page())) } else { words.chars().take(120).collect() };
    let target = here(t);
    let id = Eid::unique(("tree", t.id));
    let mut v = t.outline().to_vec();
    let ctx = app.s.ctx.clone();
    let t = &mut app.tabs[app.now];
    let mut tree = ctx.data(|d| d.get_temp::<Tree>(id)).unwrap_or_default();
    let o = Outline { title: title.clone(), target: Some(target), ..Default::default() };
    // After the chosen one, or at the end.
    let path = match tree.pick.split_last() {
        Some((l, up)) => {
            let list = if up.is_empty() { Some(&mut v) } else { papermoth_core::outline::at_mut(&mut v, up).map(|o| &mut o.kids) };
            match list {
                Some(list) => {
                    let i = (l + 1).min(list.len());
                    list.insert(i, o);
                    up.iter().copied().chain([i]).collect()
                }
                None => vec![],
            }
        }
        None => {
            v.push(o);
            vec![v.len() - 1]
        }
    };
    let w = v.clone();
    t.change("New Bookmark", crate::tab::Touch::None, |d| papermoth_core::outline::write(d, &w));
    t.put_outline(v);
    t.panel = Some(Panel::Bookmarks);
    tree.pick = path.clone();
    tree.rename = Some((path, title, true));
    ctx.data_mut(|d| d.insert_temp(id, tree));
}

// ---- Attachments -------------------------------------------------------------------------

fn attachments(ui: &mut Ui, app: &mut App) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let id = Eid::unique(("files inside", t.id));
    type Files = (u64, std::sync::Arc<Vec<papermoth_core::info::Attachment>>);
    let rev = t.doc.rev();
    let v = match ui.data(|d| d.get_temp::<Files>(id)).filter(|c| c.0 == rev) {
        Some(c) => c.1,
        None => {
            let v = std::sync::Arc::new(t.doc.attachments());
            ui.data_mut(|d| d.insert_temp::<Files>(id, (rev, v.clone())));
            v
        }
    };
    if v.is_empty() {
        empty(ui, s, "No files are attached to this document.");
        return;
    }
    let mut remove = None;
    let mut save = None;
    let mut open = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for (i, a) in v.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::click());
            kit::told(&resp, egui::Role::Button, &a.name, false);
            if resp.hovered() {
                ui.painter().rect_filled(r, 0., s.look.pick);
            }
            let p = ui.painter().clone();
            s.icons.paint(&p, "clip", Rect::from_center_size(pos2(r.min.x + 16., r.center().y), vec2(20., 20.)), 1.);
            let c = s.look.text;
            s.say_at(&p, r.min + vec2(32., 4.), &a.name, false, 12.5, r.width() - 40., c);
            let line = [size_text(a.size), a.note.clone()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ·  ");
            let w = s.look.weak;
            s.say_at(&p, r.min + vec2(32., 20.), &line, false, 11., r.width() - 40., w);
            if resp.double_clicked() {
                open = Some(i);
            }
            resp.on_hover_text("Double-click to open").context_menu(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let l = |ui: &mut Ui, t: &str| {
                    let c = kit::menu_line(ui, s, &kit::Line { icon: "", title: t, key: "", on: false, enabled: true, sub: false }).clicked();
                    if c {
                        ui.close();
                    }
                    c
                };
                if l(ui, "Open") {
                    open = Some(i);
                }
                if l(ui, "Save…") {
                    save = Some(i);
                }
                if l(ui, "Delete") {
                    remove = Some(i);
                }
            });
        }
    });
    if let Some(i) = remove {
        let k = v[i].key.clone();
        t.change("Delete Attachment", crate::tab::Touch::None, |d| d.detach(&k));
    }
    let bytes = |i: usize| t.doc.data(v[i].data);
    if let Some(i) = save
        && let Some(b) = bytes(i)
    {
        save_bytes(app, &v[i].name, b);
    } else if let Some(i) = open
        && let Some(b) = bytes(i)
    {
        open_inside(app, &v[i].name, b);
    }
}

pub fn size_text(n: usize) -> String {
    match n {
        0 => String::new(),
        n if n < 1000 => format!("{n} bytes"),
        n if n < 1_000_000 => format!("{:.0} KB", n as f64 / 1000.),
        n if n < 1_000_000_000 => format!("{:.1} MB", n as f64 / 1e6),
        n => format!("{:.2} GB", n as f64 / 1e9),
    }
}

pub fn save_bytes(app: &mut App, name: &str, b: Vec<u8>) {
    let a = Ask::new("Save", &[]).named(name).within(&app.s.prefs.last_folder.clone());
    platform::ask_save(app, a, move |app, p| match platform::write_file(&p, &b) {
        Ok(()) => app.say(&format!("Saved {}.", platform::file_name(&p)), false),
        Err(e) => app.say(&crate::files::plain_error(&e, &platform::file_name(&p)), true),
    });
}

/// Open a file that lies inside a document. Only kinds that cannot run anything are opened.
pub fn open_inside(app: &mut App, name: &str, b: Vec<u8>) {
    let ext = name.rsplit_once('.').map_or(String::new(), |e| e.1.to_lowercase());
    if ext == "pdf" || platform::PICTURES.1.contains(&ext.as_str()) {
        app.open_bytes(name, b);
        return;
    }
    let n = name.to_string();
    app.show_dialog(crate::dialogs::Choose::new(
        "Attached File",
        &format!("“{name}” is not a PDF or a picture. Papermoth does not run files from inside a document, but you can save it. Only open it if you trust who sent it."),
        &["Save…", "Cancel"],
        move |app, k| {
            if k == 0 {
                save_bytes(app, &n, b);
            }
        },
    ));
}

// ---- Layers ------------------------------------------------------------------------------

fn layers(ui: &mut Ui, app: &mut App) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let v = t.layer_list.1.clone();
    if v.is_empty() {
        empty(ui, s, "This document has no layers.");
        return;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.add_space(4.);
        for l in v.iter() {
            ui.horizontal(|ui| {
                ui.add_space(8. + l.depth as f32 * 14.);
                let Some(id) = l.id else {
                    ui.label(egui::RichText::new(&l.name).font(kit::strong(12.5)));
                    return;
                };
                let mut on = !t.off.contains(&id);
                let r = ui.add_enabled(!l.locked, egui::Checkbox::new(&mut on, &l.name));
                if r.changed() {
                    t.set_layer(id, on);
                }
            });
        }
        ui.add_space(8.);
        ui.horizontal(|ui| {
            ui.add_space(8.);
            if ui.button("Keep as Shown").on_hover_text("The document will open with these layers from now on").clicked() {
                let m = t.layers.clone();
                t.change("Set Layers", crate::tab::Touch::None, |d| d.keep_layers(&m));
            }
        });
    });
}

// ---- Fields ------------------------------------------------------------------------------

fn fields(ui: &mut Ui, app: &mut App) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let form = t.form();
    if form.fields.is_empty() {
        empty(ui, s, "This document has no form fields. Forms > Find Fields on This Form can make them from the lines and boxes of the page.");
        return;
    }
    let places = t.places();
    crate::kit::rows(ui, egui::ScrollArea::vertical().auto_shrink(false), 34., form.fields.len(), |ui, rows| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for i in rows {
            let f = &form.fields[i];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::click());
            let on = matches!(&t.sel, Sel::Fields { ids, .. } if f.widgets.iter().any(|w| ids.contains(&w.id)));
            kit::told(&resp, egui::Role::Button, &f.name, on);
            if on || resp.hovered() {
                ui.painter().rect_filled(r, 0., if on { s.look.on.1 } else { s.look.pick });
            }
            let p = ui.painter().clone();
            let icon = crate::fields::icon(f.kind);
            s.icons.paint(&p, icon, Rect::from_center_size(pos2(r.min.x + 15., r.center().y), vec2(18., 18.)), 1.);
            let (c, w) = (s.look.text, s.look.weak);
            s.say_at(&p, r.min + vec2(30., 2.), &f.name, false, 12.5, r.width() - 36., c);
            let v = f.shown();
            let v = if v.is_empty() { "empty".to_string() } else { v.replace('\n', " ") };
            s.say_at(&p, r.min + vec2(30., 18.), &v, false, 11., r.width() - 36., w);
            if resp.clicked()
                && let Some(w) = f.widgets.first()
                && let Some(page) = places.get(&w.page).copied()
            {
                let m = t.doc.page_matrix(w.page);
                t.view().reveal(page, m.transform_rect_bbox(w.rect));
                t.sel = Sel::Fields { page: w.page, ids: vec![w.id] };
            }
        }
    });
}

// ---- Search ------------------------------------------------------------------------------

/// Searching all open documents or the files of a folder.
#[derive(Default)]
pub struct SearchAll {
    pub scope: u8,
    pub folder: Option<std::path::PathBuf>,
    pub files: Vec<Found>,
    pub job: Option<std::sync::Arc<crate::service::Progress>>,
    pub words: String,
}
pub struct Found {
    pub path: std::path::PathBuf,
    pub hits: Vec<(usize, String, String, String)>,
    pub more: usize,
}

fn search(ui: &mut Ui, app: &mut App) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let id = Eid::unique("search words");
    ui.add_space(6.);
    let mut go = false;
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 0)).show(ui, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut t.find.words).id(id).hint_text("Words to find").desired_width(f32::INFINITY));
        if std::mem::take(&mut t.find.panel_focus) {
            r.request_focus();
            crate::bars::select_all(ui, id, t.find.words.chars().count());
        }
        go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut t.find.whole, "Whole words");
            ui.checkbox(&mut t.find.case, "Match case");
        });
        kit::combo("scope")
            .width(ui.available_width())
            .selected_text(["In this document", "In all open documents", "In a folder"][s.search.scope.min(2) as usize])
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut s.search.scope, 0, "In this document");
                ui.selectable_value(&mut s.search.scope, 1, "In all open documents");
                if !cfg!(target_arch = "wasm32") {
                    ui.selectable_value(&mut s.search.scope, 2, "In a folder");
                }
            }).response.accessible_name("Where to search");
    });
    ui.add_space(4.);
    let q = t.find.query();
    if s.search.scope == 2 {
        folder_search(ui, app, q, go);
        return;
    }
    if q.words.trim().is_empty() {
        empty(ui, s, "Capitals and accents make no difference unless you ask for it.");
        return;
    }
    let all = s.search.scope == 1;
    // For each page with hits: its first line in the list, the document, the page, and how many lines it has. The
    // name of a document is a line too.
    let mut parts: Vec<(usize, usize, usize, usize)> = vec![];
    let (mut n, mut total, mut waiting) = (0, 0, false);
    for (i, t) in tabs.iter_mut().enumerate() {
        if i != *now {
            if !all {
                continue;
            }
            if t.find.query() != q {
                (t.find.words, t.find.whole, t.find.case) = (q.words.clone(), q.whole, q.case);
                (t.find.at, t.find.seek) = (None, None);
            }
            t.index = true;
        }
        t.index_jobs(&mut s.jobs, 64);
        waiting |= !t.count_hits() || t.find.ready < t.doc.page_count();
        if all {
            parts.push((n, i, 0, 0));
            n += 1;
        }
        for (p, k) in &t.find.hits {
            let k = (*k).min(crate::tab::LISTED);
            // Nobody reads that many, and the bar at the side could not reach them.
            if n > 200_000 {
                break;
            }
            parts.push((n, i, *p, k));
            n += k;
        }
        total += t.find.total;
    }
    ui.horizontal(|ui| {
        ui.add_space(9.);
        let t = if waiting { format!("{total} so far…") } else if total == 1 { "1 place".into() } else { format!("{total} places") };
        ui.label(egui::RichText::new(t).size(11.5).color(s.look.weak));
    });
    if waiting {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    let mut goto = None;
    crate::kit::rows(ui, egui::ScrollArea::vertical().auto_shrink(false), 36., n, |ui, rows| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for i in rows {
            let (first, tab, page, hits) = parts[parts.partition_point(|x| x.0 <= i) - 1];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::click());
            let p = ui.painter().clone();
            if hits == 0 {
                let c = s.look.text;
                s.say_at(&p, r.min + vec2(8., 14.), &tabs[tab].name.clone(), true, 12.5, r.width() - 14., c);
                hline(&p, r.x_range(), r.max.y - 1., s.look.edge.gamma_multiply(0.6));
                continue;
            }
            let around = tabs[tab].around(page);
            let Some(h) = around.get(i - first) else { continue };
            if resp.hovered() {
                p.rect_filled(r, 0., s.look.pick);
            }
            let name = tabs[tab].page_name(page);
            kit::told(&resp, egui::Role::Button, &format!("Page {name}: {}{}{}", h.0, h.1, h.2), false);
            p.text(r.min + vec2(8., 3.), Align2::LEFT_TOP, format!("Page {name}"), kit::font(10.5), s.look.weak);
            snippet(&p, s, r.min + vec2(8., 17.), h, r.width() - 14.);
            if resp.clicked() {
                goto = Some((tab, page, i - first));
            }
        }
    });
    if go && let Some(l) = parts.iter().find(|l| l.3 > 0) {
        goto = Some((l.1, l.2, 0));
    }
    if let Some((i, page, nth)) = goto {
        let f = (app.tabs[app.now].find.words.clone(), app.tabs[app.now].find.whole, app.tabs[app.now].find.case);
        if i != app.now {
            app.go_tab(i);
            let t = &mut app.tabs[i];
            (t.find.words, t.find.whole, t.find.case) = f;
            t.panel = Some(Panel::Search);
        }
        crate::run::go_hit(app, page, nth);
    }
}

/// Words around a hit with the hit in bold.
fn snippet(p: &egui::Painter, s: &mut Shared, at: egui::Pos2, h: &(String, String, String), w: f32) {
    let line = format!("{}{}{}", h.0, h.1, h.2).replace('\n', " ");
    let c = s.look.text;
    if crate::words::needs_us(&line) {
        s.say_at(p, at, &line, false, 12., w, c);
        return;
    }
    let mut j = egui::text::LayoutJob::default();
    let f = |font, color| egui::TextFormat { font_id: font, color, ..Default::default() };
    j.append(&h.0.replace('\n', " "), 0., f(kit::font(12.), c));
    j.append(&h.1.replace('\n', " "), 0., f(kit::strong(12.), s.look.accent));
    j.append(&h.2.replace('\n', " "), 0., f(kit::font(12.), c));
    j.wrap = egui::text::TextWrapping { max_width: w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let g = p.layout_job(j);
    p.galley(at, g, c);
}

fn folder_search(ui: &mut Ui, app: &mut App, q: papermoth_core::search::Query, go: bool) {
    let mut start = go;
    ui.horizontal(|ui| {
        ui.add_space(8.);
        let n = app.s.search.folder.as_ref().map_or("Choose a folder…".into(), |f| platform::file_name(f));
        if ui.button(n).clicked() {
            let a = Ask::new("Search in", &[]).within(&app.s.prefs.last_folder.clone());
            platform::ask_folder(app, a, |app, p| app.s.search.folder = Some(p));
        }
        let ready = app.s.search.folder.is_some() && !q.words.trim().is_empty();
        start |= ui.add_enabled(ready, egui::Button::new("Search")).clicked();
        start &= ready;
    });
    if start {
        if let Some(j) = &app.s.search.job {
            j.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        app.s.search.files.clear();
        app.s.search.words = q.words.clone();
        let folder = app.s.search.folder.clone().unwrap();
        let send = app.s.service.sender();
        let q2 = q.clone();
        let job = app.s.service.task("Searching", 0, move |painter, prog| {
            let mut files = vec![];
            let mut dirs = vec![folder.clone()];
            while let Some(d) = dirs.pop() {
                if prog.stopped() {
                    return crate::service::nothing();
                }
                for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                    let p = e.path();
                    let hidden = platform::file_name(&p).starts_with('.');
                    match e.file_type() {
                        Ok(t) if t.is_dir() && !hidden => dirs.push(p),
                        Ok(t) if t.is_file() && !hidden && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) => files.push(p),
                        _ => {}
                    }
                }
            }
            files.sort();
            prog.total.store(files.len() as u32, std::sync::atomic::Ordering::Relaxed);
            for f in files {
                if prog.stopped() {
                    return crate::service::nothing();
                }
                prog.step();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let d = papermoth_core::Doc::open(platform::load(&f).ok()?, "").ok()?;
                    let mut hits = vec![];
                    let mut more = 0;
                    for (i, p) in d.page_ids().iter().enumerate() {
                        if prog.stopped() {
                            return None;
                        }
                        let (t, _) = painter.text(&d, *p, &Default::default());
                        let fo = papermoth_core::search::Folded::new(&t);
                        for h in fo.snippets(&q2, 20) {
                            if hits.len() < 30 { hits.push((i, h.0, h.1, h.2)) } else { more += 1 }
                        }
                    }
                    (!hits.is_empty()).then_some((hits, more))
                }));
                painter.clear();
                if let Ok(Some((hits, more))) = r {
                    let f = f.clone();
                    send(Box::new(move |app: &mut App| app.s.search.files.push(Found { path: f, hits, more })));
                }
            }
            crate::service::nothing()
        });
        app.s.search.job = Some(job);
    }
    let App { s, .. } = app;
    let busy = s.search.job.as_ref().is_some_and(|j| !j.over.load(std::sync::atomic::Ordering::Relaxed));
    let n: usize = s.search.files.iter().map(|f| f.hits.len() + f.more).sum();
    ui.horizontal(|ui| {
        ui.add_space(9.);
        let m = s.search.files.len();
        let t = if s.search.job.is_none() {
            "Searches every PDF in the folder and the folders in it.".to_string()
        } else {
            format!("{n} places in {m} file{}{}", if m == 1 { "" } else { "s" }, if busy { ", still looking" } else { "" })
        };
        ui.label(egui::RichText::new(t).size(11.5).color(s.look.weak));
    });
    let mut open = None;
    let files = std::mem::take(&mut s.search.files);
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for f in &files {
            let name = platform::file_name(&f.path);
            egui::CollapsingHeader::new(egui::RichText::new(format!("{name} ({})", f.hits.len() + f.more)).size(12.5)).id_salt(&f.path).default_open(files.len() < 6).show(ui, |ui| {
                for h in &f.hits {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::click());
                    let p = ui.painter().clone();
                    if resp.hovered() {
                        p.rect_filled(r, 0., s.look.pick);
                    }
                    kit::told(&resp, egui::Role::Button, &format!("Page {}: {}{}{}", h.0 + 1, h.1, h.2, h.3), false);
                    p.text(r.min + vec2(4., 2.), Align2::LEFT_TOP, format!("Page {}", h.0 + 1), kit::font(10.5), s.look.weak);
                    snippet(&p, s, r.min + vec2(4., 16.), &(h.1.clone(), h.2.clone(), h.3.clone()), r.width() - 8.);
                    if resp.clicked() {
                        open = Some((f.path.clone(), h.0));
                    }
                }
                if f.more > 0 {
                    ui.weak(format!("and {} more", f.more));
                }
            });
        }
    });
    s.search.files = files;
    if let Some((p, page)) = open {
        let (w, c, h) = (q.words.clone(), q.case, q.whole);
        crate::run::open_at(app, &p, move |app| {
            if let Some(t) = app.tab() {
                (t.find.words, t.find.case, t.find.whole) = (w, c, h);
                t.panel = Some(Panel::Search);
            }
            crate::run::go_hit(app, page, 0);
        });
    }
}

// ---- History -----------------------------------------------------------------------------

fn history(ui: &mut Ui, app: &mut App) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let n = t.undo.len();
    let names: Vec<(String, i64)> =
        t.undo.iter().map(|u| (u.name.clone(), u.when)).chain(t.redo.iter().rev().map(|u| (u.name.clone(), u.when))).collect();
    if names.is_empty() {
        empty(ui, s, "Everything you change is listed here. Click a line to go back to that moment.");
        return;
    }
    let mut to = None;
    crate::kit::rows(ui, egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true), 22., names.len() + 1, |ui, rows| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for i in rows {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::click());
            let p = ui.painter();
            if i == n {
                shade(p, r, s.look.on);
            } else if resp.hovered() {
                p.rect_filled(r, 0., s.look.pick);
            }
            let c = if i > n { s.look.weak.gamma_multiply(0.7) } else { s.look.text };
            let (t, w) = if i == 0 { ("As opened".to_string(), None) } else { (names[i - 1].0.clone(), Some(names[i - 1].1)) };
            kit::told(&resp, egui::Role::Button, &t, i == n);
            p.text(r.min + vec2(9., 11.), Align2::LEFT_CENTER, t, kit::font(12.5), c);
            if w.is_some() {
                p.text(pos2(r.max.x - 8., r.center().y), Align2::RIGHT_CENTER, when(w).replace("Today, ", ""), kit::font(11.), s.look.weak);
            }
            if resp.clicked() {
                to = Some(i);
            }
        }
    });
    if let Some(k) = to {
        while t.undo.len() > k && t.step_back().is_some() {}
        while t.undo.len() < k && t.step_on().is_some() {}
    }
}

// ---- Comments ----------------------------------------------------------------------------

#[derive(Clone, Default, PartialEq)]
struct List {
    /// 0 page, 1 author, 2 date, 3 kind, 4 status.
    sort: u8,
    down: bool,
    filter: String,
    /// 0 all, 1 not done, 2 done.
    done: u8,
}

/// A line of the list.
struct Row {
    page: usize,
    id: Id,
    state: String,
    done: bool,
    answers: usize,
}
/// The list as it was made last. With thousands of comments it is only made again when the document changes, or
/// the choices above it.
#[derive(Default)]
pub struct Rows {
    rev: Option<u64>,
    all: Arc<Vec<(usize, Id)>>,
    how: List,
    shown: Arc<Vec<Row>>,
}

/// The comments that are asked for, in the order that is asked for.
fn sorted(t: &mut Tab, all: &[(usize, Id)], l: &List) -> Vec<Row> {
    let ids = t.doc.page_ids();
    let low = l.filter.to_lowercase();
    // Words to sort by, a time, and a place.
    let mut rows: Vec<(String, i64, f64, Row)> = vec![];
    // The comments of the page that is being looked at, where each of them stands, and which have answers.
    let mut at = usize::MAX;
    let mut notes = Arc::default();
    let (mut place, mut told): (FxHashMap<Id, usize>, FxHashSet<Id>) = Default::default();
    for (page, id) in all {
        if *page != at {
            at = *page;
            notes = t.notes(ids[at]);
            place = notes.iter().enumerate().map(|(i, a)| (a.id, i)).collect();
            told = notes.iter().filter_map(|a| a.reply_to).collect();
        }
        let Some(a) = place.get(id).map(|i| &notes[*i]) else { continue };
        let told = told.contains(id);
        if !low.is_empty() && !a.contents.to_lowercase().contains(&low) && !a.author.to_lowercase().contains(&low) && !a.kind.title().to_lowercase().contains(&low) {
            continue;
        }
        let st = |marked| if told { Annot::last_state(*id, &notes, marked).and_then(|x| x.state.clone()) } else { None };
        let done = st(true).is_some_and(|x| x == "Marked");
        if l.done == 1 && done || l.done == 2 && !done {
            continue;
        }
        let state = st(false).filter(|x| x != "None").unwrap_or_default();
        let answers = if told { notes.iter().filter(|x| x.reply_to == Some(*id) && x.state.is_none() && !x.grouped).count() } else { 0 };
        let words = match l.sort {
            1 => a.author.to_lowercase(),
            3 => a.kind.title().to_string(),
            4 => state.clone(),
            _ => String::new(),
        };
        rows.push((words, a.modified.unwrap_or(i64::MIN), a.rect.y1, Row { page: *page, id: *id, state, done, answers }));
    }
    match l.sort {
        1 | 3 | 4 => rows.sort_by(|a, b| a.0.cmp(&b.0)),
        2 => rows.sort_by_key(|r| std::cmp::Reverse(r.1)),
        _ => rows.sort_by(|a, b| a.3.page.cmp(&b.3.page).then(b.2.total_cmp(&a.2))),
    }
    if l.down {
        rows.reverse();
    }
    rows.into_iter().map(|r| r.3).collect()
}

/// Every comment of the document.
fn gather(t: &mut Tab) -> Vec<(usize, Id)> {
    let ids = t.doc.page_ids();
    let mut out = vec![];
    for (i, p) in ids.iter().enumerate() {
        if t.doc.annot_ids(*p).is_empty() {
            continue;
        }
        for a in t.notes(*p).iter() {
            if a.kind.is_comment() && a.state.is_none() && a.reply_to.is_none() {
                out.push((i, a.id));
            }
        }
    }
    out
}

pub fn comments(ui: &mut Ui, app: &mut App) {
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let r = ui.max_rect();
    let p = ui.painter().clone();
    p.rect_filled(r, 0., s.look.field);
    let head = Rect::from_min_size(r.min, vec2(r.width(), 27.));
    shade(&p, head, s.look.bar);
    hline(&p, r.x_range(), r.min.y, s.look.edge);
    hline(&p, r.x_range(), head.max.y - 1., s.look.edge.gamma_multiply(0.8));
    let id = Eid::unique(("comments list", t.id));
    let mut l = ui.data(|d| d.get_temp::<List>(id)).unwrap_or_default();
    let rev = Some(t.doc.rev());
    if t.list_rows.rev != rev {
        t.list_rows.all = Arc::new(gather(t));
    }
    let all = t.list_rows.all.clone();
    let ids = t.doc.page_ids();
    ui.scope_builder(UiBuilder::new().max_rect(head).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        ui.add_space(8.);
        ui.label(egui::RichText::new(format!("Comments ({})", all.len())).font(kit::strong(12.5)));
        ui.add_space(8.);
        ui.add(egui::TextEdit::singleline(&mut l.filter).hint_text("Filter").desired_width(130.));
        kit::combo("sort").width(118.).selected_text(["Sort by Page", "Sort by Author", "Sort by Date", "Sort by Kind", "Sort by Status"][l.sort as usize]).show_ui(ui, |ui| {
            for (i, n) in ["Page", "Author", "Date", "Kind", "Status"].iter().enumerate() {
                ui.selectable_value(&mut l.sort, i as u8, *n);
            }
        }).response.accessible_name("Order");
        if kit::icon_button(ui, s, if l.down { "down" } else { "up" }, vec2(20., 20.), false, true).on_hover_text(if l.down { "Last to first" } else { "First to last" }).clicked() {
            l.down = !l.down;
        }
        kit::combo("done").width(84.).selected_text(["Show All", "Not Done", "Done"][l.done as usize]).show_ui(ui, |ui| {
            for (i, n) in ["Show All", "Not Done", "Done"].iter().enumerate() {
                ui.selectable_value(&mut l.done, i as u8, *n);
            }
        }).response.accessible_name("Which comments");
        for c in [Cmd::HideComments, Cmd::SummarizeComments, Cmd::ExportComments, Cmd::ImportComments] {
            if !c.icon().is_empty() {
                kit::command(ui, s, Some(t), c);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.);
            if kit::icon_button(ui, s, "x", vec2(20., 20.), false, true).on_hover_text("Close the list").clicked() {
                s.cmds.push(Cmd::CommentsList);
            }
        });
    });
    if t.list_rows.rev != rev || t.list_rows.how != l {
        let v = sorted(t, &all, &l);
        t.list_rows = Rows { rev, all: all.clone(), how: l.clone(), shown: Arc::new(v) };
    }
    let rows = t.list_rows.shown.clone();
    ui.data_mut(|d| d.insert_temp(id, l.clone()));
    let body = Rect::from_min_max(pos2(r.min.x, head.max.y), r.max);
    let mut todo: Option<(usize, Id, &str)> = None;
    ui.scope_builder(UiBuilder::new().id_salt("rows").max_rect(body), |ui| {
        if rows.is_empty() {
            empty(ui, s, if all.is_empty() { "No comments yet. Choose a tool from Review & Comment and mark something." } else { "Nothing matches." });
            return;
        }
        crate::kit::rows(ui, egui::ScrollArea::vertical().auto_shrink(false), 24., rows.len(), |ui, range: Range<usize>| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for i in range {
                let x = &rows[i];
                let (q, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
                let notes = t.notes(ids[x.page]);
                let Some(a) = notes.iter().find(|a| a.id == x.id) else { continue };
                let on = matches!(&t.sel, Sel::Notes { ids, .. } if ids.contains(&x.id));
                kit::told(&resp, egui::Role::Button, &format!("{}, {}: {}", a.kind.title(), a.author, a.contents), on);
                let p = ui.painter().clone();
                if on {
                    shade(&p, q, s.look.on);
                } else if resp.hovered() {
                    p.rect_filled(q, 0., s.look.pick);
                } else if i % 2 == 1 {
                    p.rect_filled(q, 0., s.look.strip.gamma_multiply(0.25));
                }
                let c = if x.done { s.look.weak } else { s.look.text };
                let w = s.look.weak;
                let cb = Rect::from_center_size(pos2(q.min.x + 16., q.center().y), vec2(13., 13.));
                let tick = ui.interact(cb.expand(4.), ui.scope_id().with(("tick", x.id)), Sense::click());
                kit::told(&tick, egui::Role::CheckBox, "Done", x.done);
                p.rect(cb, 0., s.look.field, Stroke::new(1., if tick.hovered() { s.look.accent } else { s.look.weak }), StrokeKind::Inside);
                if x.done {
                    let m = cb.center();
                    p.add(egui::Shape::line(vec![m + vec2(-3.5, 0.), m + vec2(-1., 3.), m + vec2(4., -4.)], Stroke::new(1.8, s.look.accent)));
                }
                if tick.on_hover_text("Tick it off").clicked() {
                    todo = Some((x.page, x.id, if x.done { "Unmarked" } else { "Marked" }));
                }
                let icon = Cmd::Tool(crate::options::tool_of(a)).icon();
                s.icons.paint(&p, if a.kind == Kind::Stamp { "stamp" } else if a.kind == Kind::File { "clip" } else { icon }, Rect::from_center_size(pos2(q.min.x + 38., q.center().y), vec2(17., 17.)), 1.);
                if let Some(k) = a.color.or(a.fill) {
                    p.rect_filled(Rect::from_min_size(pos2(q.min.x + 50., q.min.y + 5.), vec2(3., 14.)), 0., kit::color32(k));
                }
                // All words of a row stand on one line.
                let y = (q.center().y + 4.5).round();
                s.piece(&p, &t.page_name(x.page), false, 12., 40., w).stand(&p, q.min.x + 62., y);
                s.piece(&p, &a.author, true, 12., 120., c).stand(&p, q.min.x + 104., y);
                s.piece(&p, &when(a.modified), false, 11., 112., w).stand(&p, q.min.x + 232., y);
                let mut right = q.max.x - 10.;
                let replies = if x.answers == 1 { "1 reply".into() } else { format!("{} replies", x.answers) };
                for (on, text, color) in [(!x.state.is_empty(), &x.state, w), (x.answers > 0, &replies, s.look.accent)] {
                    if on {
                        let g = s.piece(&p, text, false, 11., 120., color);
                        right -= g.size.x;
                        g.stand(&p, right, y);
                        right -= 12.;
                    }
                }
                let words = if a.contents.is_empty() { a.kind.title().to_string() } else { a.contents.replace(['\n', '\r'], " ") };
                let cc = if a.contents.is_empty() { w } else { c };
                s.piece(&p, &words, false, 12.5, right - q.min.x - 360., cc).stand(&p, q.min.x + 352., y);
                if resp.clicked() || resp.secondary_clicked() {
                    todo = Some((x.page, x.id, "go"));
                }
                if resp.double_clicked() {
                    todo = Some((x.page, x.id, "open"));
                }
                resp.context_menu(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for (n, v) in popup::STATES {
                        if kit::menu_line(ui, s, &kit::Line { icon: "", title: n, key: "", on: x.state == v, enabled: true, sub: false }).clicked() {
                            todo = Some((x.page, x.id, v));
                            ui.close();
                        }
                    }
                    kit::menu_sep(ui, s);
                    kit::menu_command(ui, s, Some(t), Cmd::Delete);
                });
            }
        });
    });
    if let Some((page, id, what)) = todo {
        let pid = ids[page];
        match what {
            "go" | "open" => go_note(t, page, id, what == "open"),
            w => popup::set_state(t, s, pid, id, w),
        }
    }
}

/// Show a comment on its page and choose it.
pub fn go_note(t: &mut Tab, page: usize, id: Id, open: bool) {
    let pid = t.page_id(page);
    let Some(a) = t.note(pid, id) else { return };
    let m = t.doc.page_matrix(pid);
    t.view().reveal(page, m.transform_rect_bbox(a.rect));
    t.sel = Sel::Notes { page: pid, ids: vec![id] };
    if open {
        t.open_popup(pid, id, false);
    } else {
        t.popup = None;
    }
}

/// What was copied: used when pages come from another document.
pub fn take_pages(t: &Tab, v: &[usize]) -> Clip {
    let ids = t.doc.page_ids();
    Clip::Pages { doc: t.doc.clone(), pages: v.iter().filter_map(|i| ids.get(*i).copied()).collect() }
}
