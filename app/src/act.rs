//! What the pointer does on the pages: choosing words, moving, drawing, marking, filling in.

use crate::app::Shared;
use crate::command::{Cmd, Tool};
use crate::edit_box::{self, Edit, What};
use crate::prefs::Style;
use crate::service::turned;
use crate::state::allowed;
use crate::tab::{Ghost, Tab, Touch};
use crate::theme::ants;
use crate::view::PageAt;
use crate::words::Out;
use egui::{Color32, CursorIcon, Key, PointerButton, Pos2, Rect, Response, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use kurbo::{Affine, Point, Vec2};
use papermoth_core::annots::{Annot, Kind, TextLook};
use papermoth_core::draw::End;
use papermoth_core::forms::{FieldKind, flag};
use papermoth_core::render::Paint;
use papermoth_core::text::PageText;
use papermoth_core::{Doc, Id};
use rustc_hash::FxHashSet;
use std::ops::Range;
use std::sync::Arc;

/// What is chosen.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Sel {
    #[default]
    None,
    /// From one place between letters to another, by page number and position.
    Words { a: (usize, usize), b: (usize, usize) },
    Notes { page: Id, ids: Vec<Id> },
    Fields { page: Id, ids: Vec<Id> },
    /// Pictures and shapes of the page itself, and its text boxes, both by number.
    Items { page: Id, ids: Vec<usize>, words: Vec<usize> },
    /// A part of a page, in page space.
    Box { page: Id, rect: kurbo::Rect, tool: Tool },
}

impl Sel {
    /// Drop what is no longer there.
    pub fn check(&mut self, doc: &Doc) {
        let pages = doc.page_ids();
        match self {
            Sel::Words { a, b } if a.0.max(b.0) >= pages.len() => *self = Sel::None,
            Sel::Notes { page, ids } | Sel::Fields { page, ids } => {
                let have = doc.annot_ids(*page);
                ids.retain(|i| have.contains(i));
                if ids.is_empty() || !pages.contains(page) {
                    *self = Sel::None;
                }
            }
            Sel::Items { .. } => *self = Sel::None,
            Sel::Box { page, .. } if !pages.contains(page) => *self = Sel::None,
            _ => {}
        }
    }
    pub fn has_options(&self) -> bool {
        matches!(self, Sel::Notes { .. } | Sel::Fields { .. } | Sel::Items { .. } | Sel::Box { .. })
    }
    pub fn one_note(&self) -> Option<(Id, Id)> {
        match self {
            Sel::Notes { page, ids } if ids.len() == 1 => Some((*page, ids[0])),
            _ => None,
        }
    }
    /// The pages with chosen words, in order.
    pub fn words(&self) -> Option<((usize, usize), (usize, usize))> {
        match self {
            Sel::Words { a, b } => Some(if a <= b { (*a, *b) } else { (*b, *a) }),
            _ => None,
        }
    }
    /// The chosen words on one page.
    pub fn on_page(&self, page: usize, len: usize) -> Option<Range<usize>> {
        let (a, b) = self.words()?;
        if page < a.0 || page > b.0 {
            return None;
        }
        let from = if page == a.0 { a.1 } else { 0 };
        let to = if page == b.0 { b.1 } else { len };
        (from < to).then(|| from.min(len)..to.min(len))
    }
}

/// Things that float over the page while they are moved or changed.
pub struct Float {
    pub tex: egui::TextureHandle,
    /// In page space, as drawn at first.
    pub rect: kurbo::Rect,
}

#[derive(Default)]
pub enum Act {
    #[default]
    Idle,
    Pan {
        at: Pos2,
        fast: egui::Vec2,
        time: f64,
    },
    /// Dragging over words; the unit is 1 for letters, 2 words, 3 lines, 4 the page.
    Words {
        tool: Tool,
        unit: u8,
        first: (usize, Range<usize>),
    },
    /// Dragging a box, in page space.
    Band {
        tool: Tool,
        page: usize,
        from: Point,
        to: Point,
    },
    /// Placing points one by one, or a line in one go.
    Points {
        tool: Tool,
        page: usize,
        pts: Vec<Point>,
        /// Still held since the first press.
        drag: bool,
    },
    Ink {
        page: usize,
        pts: Vec<Point>,
    },
    Rub {
        page: usize,
        gone: u32,
    },
    /// Something was pressed that will move if the pointer does.
    Press {
        page: usize,
        ids: Vec<Id>,
        from: Point,
        at: Pos2,
        /// Clicked again although chosen already.
        again: bool,
    },
    Move {
        page: usize,
        ids: Vec<Id>,
        from: Point,
        now: Point,
        float: Vec<Float>,
    },
    /// Pulling a corner or side (0 to 7), a point of a line (100 and up), or turning (99).
    Size {
        page: usize,
        id: Id,
        handle: usize,
        was: Box<Annot>,
        now: Box<Annot>,
        float: Option<Float>,
        rev: u64,
    },
    Edit(Box<Edit>),
    /// Pulling pictures and shapes of the page itself.
    Grab(Box<crate::content_edit::Grab>),
}

impl Act {
    /// What to leave out of the page while it floats above it.
    pub fn hidden(&self, _: &Sel) -> FxHashSet<Id> {
        match self {
            Act::Move { ids, .. } => ids.iter().copied().collect(),
            Act::Size { id, .. } => [*id].into_iter().collect(),
            Act::Edit(e) => match &e.what {
                What::Note(a, false) => [a.id].into_iter().collect(),
                What::Field(_, w) => [*w].into_iter().collect(),
                _ => Default::default(),
            },
            _ => Default::default(),
        }
    }
    pub fn is_idle(&self) -> bool {
        matches!(self, Act::Idle)
    }
    pub fn editing(&self) -> bool {
        matches!(self, Act::Edit(_))
    }
}

/// A new comment as the tool makes it.
pub fn made_by(tool: Tool, s: &Shared) -> Annot {
    let st = s.prefs.style(tool);
    let now = papermoth_core::unix_time();
    let mut a = Annot {
        author: s.prefs.author.clone(),
        created: Some(now),
        modified: Some(now),
        color: Some(st.color),
        fill: st.fill,
        opacity: st.opacity,
        width: st.width,
        dash: dash(st.dash, st.width),
        ends: (End::from_name(&st.start), End::from_name(&st.end)),
        icon: st.icon.clone(),
        ..Default::default()
    };
    let look = TextLook { family: st.family.clone(), bold: st.bold, italic: st.italic, size: st.size, color: st.ink, ..Default::default() };
    match tool {
        Tool::Highlight => a.kind = Kind::Highlight,
        Tool::Underline => a.kind = Kind::Underline,
        Tool::Squiggly => a.kind = Kind::Squiggly,
        Tool::Strike | Tool::Replace => a.kind = Kind::StrikeOut,
        Tool::Insert => a.kind = Kind::Caret,
        Tool::TextBox | Tool::Callout | Tool::Typewriter | Tool::AddText => {
            a.kind = Kind::Text;
            a.look = look;
            // The color of a text box is its paper; the edge has the drawing color.
            a.color = st.fill;
            a.fill = Some(st.color);
            match tool {
                Tool::Callout => a.intent = "FreeTextCallout".into(),
                Tool::Typewriter | Tool::AddText => {
                    a.intent = "FreeTextTypeWriter".into();
                    a.color = None;
                    a.fill = None;
                }
                _ => {}
            }
            if tool == Tool::Callout {
                a.ends = (End::from_name(&st.end), End::None);
            }
        }
        Tool::Line | Tool::Arrow => a.kind = Kind::Line,
        Tool::Distance => {
            a.kind = Kind::Line;
            a.intent = "LineDimension".into();
        }
        Tool::Rect => a.kind = Kind::Square,
        Tool::Oval => a.kind = Kind::Circle,
        Tool::Polygon => a.kind = Kind::Polygon,
        Tool::Cloud => {
            a.kind = Kind::Polygon;
            a.cloud = 2.;
            a.intent = "PolygonCloud".into();
        }
        Tool::PolyLine => a.kind = Kind::PolyLine,
        Tool::Perimeter => {
            a.kind = Kind::PolyLine;
            a.intent = "PolyLineDimension".into();
        }
        Tool::Area => {
            a.kind = Kind::Polygon;
            a.intent = "PolygonDimension".into();
        }
        Tool::Pencil => a.kind = Kind::Ink,
        Tool::Tick | Tool::Cross => a.kind = Kind::Ink,
        Tool::Dot => {
            a.kind = Kind::Circle;
            a.fill = Some(st.color);
        }
        Tool::AttachFile => {
            a.kind = Kind::File;
            a.icon = "Paperclip".into();
        }
        Tool::Stamp => a.kind = Kind::Stamp,
        Tool::Link => {
            a.kind = Kind::Link;
            a.width = 0.;
            a.color = None;
        }
        Tool::Redact => {
            a.kind = Kind::Redact;
            a.color = None;
            a.fill = st.fill;
            a.opacity = 1.;
            a.over = std::mem::take(&mut a.icon);
            a.repeat = st.dash == 1;
            a.look = look;
        }
        _ => {}
    }
    if matches!(tool, Tool::Distance | Tool::Perimeter | Tool::Area) {
        a.scale = Some(scale_of(s));
    }
    a
}

pub fn dash(kind: u8, w: f64) -> Vec<f64> {
    let w = w.max(1.);
    match kind {
        1 => vec![3. * w, 2. * w],
        2 => vec![w, 2. * w],
        3 => vec![5. * w, 2. * w, w, 2. * w],
        _ => vec![],
    }
}

/// Units in one point, and the name of the unit.
fn scale_of(s: &Shared) -> (f64, String) {
    let (k, name) = &s.prefs.measure;
    if name.is_empty() {
        (1. / s.prefs.unit.points(), s.prefs.unit.short().into())
    } else {
        (*k, name.clone())
    }
}

/// The words on a measured line.
pub fn measured(a: &Annot) -> String {
    let Some((k, unit)) = &a.scale else { return a.contents.clone() };
    let len: f64 = a.points.windows(2).map(|w| (w[1] - w[0]).hypot()).sum();
    let show = |v: f64| if v >= 100. { format!("{v:.1}") } else { format!("{v:.2}") };
    if a.kind == Kind::Polygon {
        let n = a.points.len();
        let area: f64 = (0..n).map(|i| a.points[i].to_vec2().cross(a.points[(i + 1) % n].to_vec2())).sum::<f64>().abs() / 2.;
        format!("{} sq {unit}", show(area * k * k))
    } else {
        format!("{} {unit}", show(len * k))
    }
}

/// Whether a point touches an annotation; `t` is how close it must be.
pub fn touches(a: &Annot, p: Point, t: f64) -> bool {
    if a.flags & (2 | 32) != 0 || a.kind == Kind::Popup || a.state.is_some() {
        return false;
    }
    let near = |v: &[Point], w: f64| v.windows(2).any(|l| to_line(p, l[0], l[1]) <= t + w / 2.);
    let r = a.rect.inflate(t, t);
    match a.kind {
        Kind::Highlight | Kind::Underline | Kind::Squiggly | Kind::StrikeOut => a.quads.iter().any(|q| inside(q, p)),
        Kind::Redact if !a.quads.is_empty() => a.quads.iter().any(|q| inside(q, p)),
        Kind::Line => near(&a.points, a.width),
        Kind::PolyLine => near(&a.points, a.width),
        Kind::Polygon => {
            let mut v = a.points.clone();
            v.extend(a.points.first());
            near(&v, a.width) || a.fill.is_some() && inside(&a.points, p)
        }
        Kind::Ink => a.ink.iter().any(|l| near(l, a.width) || l.len() == 1 && (l[0] - p).hypot() < t + a.width),
        Kind::Square | Kind::Circle => {
            if !r.contains(p) {
                return false;
            }
            if a.fill.is_some() || !a.contents.is_empty() {
                return true;
            }
            let g = t + a.width + a.cloud * 4.;
            if a.kind == Kind::Square {
                !a.rect.inset(-g).contains(p) || a.rect.width() < 2. * g || a.rect.height() < 2. * g
            } else {
                let c = a.rect.center();
                let (rx, ry) = (a.rect.width() / 2., a.rect.height() / 2.);
                let d = ((p.x - c.x) / rx.max(0.1)).hypot((p.y - c.y) / ry.max(0.1));
                (d - 1.).abs() * rx.min(ry) <= g || rx.min(ry) < g
            }
        }
        Kind::Text => {
            a.text_box.filter(|_| !a.callout.is_empty()).unwrap_or(a.rect).inflate(t, t).contains(p) || near(&a.callout, a.width)
        }
        _ => r.contains(p),
    }
}
fn to_line(p: Point, a: Point, b: Point) -> f64 {
    let d = b - a;
    let l = d.hypot2();
    let f = if l > 0. { ((p - a).dot(d) / l).clamp(0., 1.) } else { 0. };
    (a + d * f - p).hypot()
}
pub fn inside(v: &[Point], p: Point) -> bool {
    let mut c = false;
    let mut j = v.len().wrapping_sub(1);
    for i in 0..v.len() {
        let (a, b) = (v[i], v[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
        j = i;
    }
    c
}

fn quad_shape(at: &PageAt, q: &[Point; 4], c: Color32) -> Shape {
    Shape::convex_polygon(q.iter().map(|p| at.out(*p)).collect(), c, Stroke::NONE)
}

/// How the mouse was pressed: a click soon after another in the same place counts up.
fn press_count(ui: &Ui, s: &mut Shared, p: Pos2) -> u8 {
    let now = ui.input(|i| i.time);
    let (t, q, n) = s.clicks;
    let n = if now - t < 0.42 && (p - q).length() < 4. { n % 4 + 1 } else { 1 };
    s.clicks = (now, p, n);
    n
}

/// Everything about pages that is not their picture.
pub fn view(ui: &mut Ui, tab: &mut Tab, s: &mut Shared, which: usize, resp: &Response, p: &egui::Painter) {
    let pages = tab.views[which].seen.clone();
    let turn = tab.views[which].turn;
    for at in &pages {
        under(ui, tab, s, at, p);
    }
    if which == tab.focus && matches!(s.tool, Tool::EditText | Tool::EditObject) {
        let h = resp.hover_pos().filter(|_| resp.contains_pointer());
        let h = h.filter(|h| over_at(tab, s, &pages, *h).is_none_or(|o| !laid_on(s, &o.1)));
        for at in &pages {
            crate::content_edit::under(tab, s, at, &p.with_clip_rect(p.clip_rect().intersect(at.rect)), h.filter(|h| at.rect.contains(*h)));
        }
    }
    ghosts(tab, s, &pages, p, turn);
    if which != tab.focus || s.passive {
        chosen(ui, tab, s, &pages, p);
        if resp.contains_pointer() {
            ui.ctx().set_cursor_icon(s.tool.cursor());
        }
        return;
    }
    let hover = resp.hover_pos().filter(|_| resp.contains_pointer());
    let (pressed, down, released, middle, mods, now) = ui.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Primary),
            i.pointer.button_down(PointerButton::Primary),
            i.pointer.button_released(PointerButton::Primary),
            i.pointer.button_down(PointerButton::Middle),
            i.modifiers,
            i.time,
        )
    });
    let pos = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));

    // Writing on the page goes on until it is finished; a click elsewhere finishes it.
    if tab.act.editing() {
        writing(ui, tab, s, &pages, p, pressed && hover.is_some());
        if tab.act.editing() {
            chosen(ui, tab, s, &pages, p);
            return;
        }
    }
    let mut over = None;
    if let Some(h) = hover {
        over = hovering(ui, tab, s, &pages, h, resp);
    }
    if resp.secondary_clicked()
        && let Some(h) = pos
    {
        aim_menu(ui, tab, s, &pages, h);
    }
    // On the full screen a click goes on, as in a talk.
    if s.full_screen && resp.clicked() && is_picker(s.tool) && over.is_none() && matches!(tab.sel, Sel::None) {
        s.cmds.push(Cmd::NextPage);
    }
    if middle && hover.is_some() && tab.act.is_idle() {
        tab.act = Act::Pan { at: pos.unwrap_or_default(), fast: egui::Vec2::ZERO, time: now };
    }
    // The space bar lends the hand.
    let hand = s.space.is_some() && tab.act.is_idle();
    if hand && hover.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    if pressed
        && hover.is_some()
        && resp.is_pointer_button_down_on()
        && let Some(h) = pos
    {
        ui.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });
        if hand {
            tab.act = Act::Pan { at: h, fast: egui::Vec2::ZERO, time: now };
        } else {
            press(ui, tab, s, which, &pages, h, mods, now, over);
        }
    }
    if let Some(h) = pos {
        going_on(ui, tab, s, which, &pages, h, down || middle, released, mods, now, p);
    }
    if tab.act.editing() {
        writing(ui, tab, s, &pages, p, false);
    }
    chosen(ui, tab, s, &pages, p);
    keys(ui, tab, s, which);
    resp.context_menu(|ui| crate::run::menu_here(ui, tab, s));
}

/// Marks that lie under the pointer's work: fields, found words, chosen words.
fn under(ui: &Ui, tab: &mut Tab, s: &mut Shared, at: &PageAt, p: &egui::Painter) {
    let clip = p.clip_rect();
    let p = &p.with_clip_rect(clip.intersect(at.rect));
    let notes = tab.notes(at.id);
    let form_tools = s.tool == Tool::EditForm || s.tool.field().is_some();
    if s.prefs.shade_fields && !tab.hide_notes || form_tools {
        for a in notes.iter().filter(|a| a.kind == Kind::Widget && a.flags & 2 == 0) {
            let r = at.out_rect(a.rect);
            if r.intersects(clip) {
                p.rect_filled(r, 0., Color32::from_rgba_unmultiplied(60, 130, 255, 26));
                if form_tools {
                    p.rect_stroke(r, 0., Stroke::new(1., Color32::from_rgb(70, 110, 170)), StrokeKind::Inside);
                }
            }
        }
        if form_tools {
            let form = tab.form();
            for (id, (f, _)) in &form.of {
                if let Some(a) = notes.iter().find(|a| a.id == *id) {
                    let r = at.out_rect(a.rect);
                    if r.intersects(clip) && r.width() > 24. {
                        let q = p.with_clip_rect(p.clip_rect().intersect(r));
                        q.text(r.min + vec2(3., 1.), egui::Align2::LEFT_TOP, &form.fields[*f].name, crate::kit::font(10.), Color32::from_rgb(30, 60, 120));
                    }
                }
            }
        }
    }
    if s.tool == Tool::Link {
        for a in notes.iter().filter(|a| a.kind == Kind::Link) {
            p.rect_stroke(at.out_rect(a.rect), 0., Stroke::new(1., Color32::from_rgb(40, 90, 200)), StrokeKind::Inside);
        }
    }
    let text = tab.has_text(at.id).map(|t| t.1.clone());
    if let Some(t) = &text {
        // Found words.
        if tab.find.open && !tab.find.words.trim().is_empty() {
            let hits = tab.find.on_page(at.id, tab.rev(at.id), t);
            for r in hits.iter() {
                let on = tab.find.at.as_ref().is_some_and(|a| a.0 == at.index && a.1 == *r);
                let c = if on { Color32::from_rgba_unmultiplied(255, 120, 0, 120) } else { Color32::from_rgba_unmultiplied(255, 220, 0, 90) };
                p.extend(t.quads(r.clone()).iter().map(|q| quad_shape(at, q, c)));
            }
        }
        if let Some(r) = tab.sel.on_page(at.index, t.len()) {
            let c = Color32::from_rgba_unmultiplied(50, 120, 230, 75);
            p.extend(t.quads(r).iter().map(|q| quad_shape(at, q, c)));
        }
        if let Some(r) = tab.reading.as_ref().and_then(|r| r.on_page(at.index)) {
            let c = Color32::from_rgba_unmultiplied(80, 200, 90, 90);
            p.extend(t.quads(r).iter().map(|q| quad_shape(at, q, c)));
        }
    }
    if s.grid {
        let step = s.prefs.unit.points() * if s.prefs.unit == crate::prefs::Unit::Point { 36. } else if s.prefs.unit == crate::prefs::Unit::Inch { 0.25 } else { 10. };
        let gap = (step * at.scale) as f32;
        if gap > 4. {
            let c = Color32::from_rgba_unmultiplied(60, 120, 200, 60);
            let mut x = at.rect.min.x + gap;
            while x < at.rect.max.x {
                crate::theme::vline(p, x, at.rect.y_range(), c);
                x += gap;
            }
            let mut y = at.rect.min.y + gap;
            while y < at.rect.max.y {
                crate::theme::hline(p, at.rect.x_range(), y, c);
                y += gap;
            }
        }
    }
    let _ = ui;
}

fn ghosts(tab: &mut Tab, s: &mut Shared, pages: &[PageAt], p: &egui::Painter, turn: u8) {
    let _ = turn;
    let mut v = std::mem::take(&mut tab.ghosts);
    v.retain(|g| {
        let Some(at) = pages.iter().find(|a| a.id == g.page) else { return false };
        // Gone as soon as the page itself shows it.
        tab.rev(g.page) == g.rev && !s.complete.contains(&g.page) && at.id == g.page
    });
    for g in &v {
        if let Some(at) = pages.iter().find(|a| a.id == g.page) {
            if at.m == g.seen {
                p.extend(g.back.iter().cloned());
            }
            p.image(g.tex.id(), at.out_rect(g.rect), Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
        }
    }
    tab.ghosts = v;
}

/// What lies under the pointer when nothing is going on.
#[derive(Clone, Debug)]
pub enum Over {
    Handle(Id, usize),
    Note(Annot),
    Text,
}

fn is_picker(t: Tool) -> bool {
    matches!(t, Tool::Select | Tool::Hand)
}

fn over_at(tab: &mut Tab, s: &Shared, pages: &[PageAt], h: Pos2) -> Option<(PageAt, Over)> {
    let at = *pages.iter().find(|a| a.rect.expand(6.).contains(h))?;
    let q = at.back(h);
    let t = 4. / at.scale;
    // Handles of what is chosen come first.
    let sel = match &tab.sel {
        Sel::Notes { page, ids } | Sel::Fields { page, ids } if *page == at.id && ids.len() == 1 => Some(ids[0]),
        _ => None,
    };
    let notes = tab.notes(at.id);
    if let Some(id) = sel
        && let Some(a) = notes.iter().find(|a| a.id == id)
    {
        for (i, c) in handles(a, &at).into_iter() {
            if (c - h).length() < 7. {
                return Some((at, Over::Handle(id, i)));
            }
        }
    }
    if !at.rect.contains(h) {
        return None;
    }
    let form_tools = s.tool == Tool::EditForm;
    let hit = notes.iter().rev().find(|a| {
        let ok = match s.tool {
            Tool::EditForm => a.kind == Kind::Widget,
            Tool::Link => a.kind == Kind::Link,
            Tool::Redact => a.kind == Kind::Redact,
            _ => true,
        };
        ok && !(tab.hide_notes && a.kind.is_comment()) && touches(a, q, if a.kind == Kind::Widget { 0. } else { t })
    });
    if let Some(a) = hit {
        return Some((at, Over::Note(a.clone())));
    }
    if form_tools {
        return None;
    }
    let text = tab.has_text(at.id)?.1.clone();
    let near = text.letter_at(q).is_some();
    near.then_some((at, Over::Text))
}

/// A stamp, a picture or a text box that lies on the page and can be taken while the page is edited.
fn laid_on(s: &Shared, over: &Over) -> bool {
    s.edit_all
        && matches!(s.tool, Tool::EditText | Tool::EditObject)
        && match over {
            Over::Handle(..) => true,
            Over::Note(a) => matches!(a.kind, Kind::Stamp | Kind::Text),
            Over::Text => false,
        }
}

/// Cursor and hints. Returns what is under the pointer.
fn hovering(ui: &Ui, tab: &mut Tab, s: &mut Shared, pages: &[PageAt], h: Pos2, resp: &Response) -> Option<(PageAt, Over)> {
    let over = over_at(tab, s, pages, h);
    let ctx = ui.ctx();
    if !tab.act.is_idle() {
        return over;
    }
    let edits = matches!(s.tool, Tool::EditForm | Tool::Link | Tool::Redact);
    let mut c = s.tool.cursor();
    if s.tool == Tool::Zoom && ui.input(|i| i.modifiers.alt) {
        c = CursorIcon::ZoomOut;
    }
    let mut tip = None;
    if is_picker(s.tool) || edits || over.as_ref().is_some_and(|o| laid_on(s, &o.1)) {
        match &over {
            Some((at, Over::Handle(id, i))) => {
                c = match i {
                    99 => CursorIcon::Alias,
                    100.. => CursorIcon::PointingHand,
                    i => size_cursor(at, tab.note(at.id, *id).map_or(kurbo::Rect::ZERO, |a| a.rect), *i),
                }
            }
            Some((_, Over::Note(a))) => match a.kind {
                Kind::Widget if !edits => {
                    let form = tab.form();
                    if let Some((f, _)) = form.of.get(&a.id) {
                        let f = &form.fields[*f];
                        let dead = f.is(flag::READ_ONLY);
                        c = match f.kind {
                            _ if dead => CursorIcon::Default,
                            FieldKind::Text => CursorIcon::Text,
                            _ => CursorIcon::PointingHand,
                        };
                        if !f.tip.is_empty() {
                            tip = Some(f.tip.clone());
                        }
                    }
                }
                Kind::Link if !edits => {
                    c = CursorIcon::PointingHand;
                    tip = a.target.as_ref().and_then(|t| where_to(tab, t));
                }
                _ => {
                    c = CursorIcon::Move;
                    if a.kind.is_comment() && (!a.contents.is_empty() || !a.author.is_empty()) && tab.popup.as_ref().is_none_or(|p| p.id != a.id) {
                        let who = if a.author.is_empty() { a.kind.title().to_string() } else { a.author.clone() };
                        let mut words = a.contents.clone();
                        if words.chars().count() > 400 {
                            words = words.chars().take(400).collect::<String>() + "…";
                        }
                        tip = Some(if words.is_empty() { who } else { format!("{who}\n{words}") });
                    }
                }
            },
            Some((_, Over::Text)) if s.tool == Tool::Select => c = CursorIcon::Text,
            _ => {}
        }
    }
    ctx.set_cursor_icon(c);
    if let Some(t) = tip {
        // Words from right to left need our own drawing.
        let look = s.look.clone();
        let (tex, plain) = if crate::words::needs_us(&t) {
            let (id, size) = s.words.borrow_mut().get(ctx, &t, false, 12., 280., 12, look.text);
            (Some((id, size)), String::new())
        } else {
            (None, t)
        };
        resp.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(300.);
            match tex {
                Some((id, size)) => {
                    ui.image((id, size));
                }
                None => {
                    ui.label(egui::RichText::new(plain).size(12.));
                }
            }
        });
    }
    over
}

/// Where a link leads, in words.
fn where_to(tab: &mut Tab, t: &papermoth_core::outline::Target) -> Option<String> {
    use papermoth_core::outline::Target::*;
    Some(match t {
        Page(d) => {
            let i = *tab.places().get(&d.page)?;
            format!("Page {}", tab.page_name(i))
        }
        Web(u) => u.clone(),
        File(f, _) => f.clone(),
        Named(n) => match n.as_str() {
            "NextPage" => "Next page".into(),
            "PrevPage" => "Previous page".into(),
            "FirstPage" => "First page".into(),
            "LastPage" => "Last page".into(),
            n => n.to_string(),
        },
        _ => return None,
    })
}

/// The places to pull at, by number, on the screen.
pub fn handles(a: &Annot, at: &PageAt) -> Vec<(usize, Pos2)> {
    if a.locked {
        return vec![];
    }
    match a.kind {
        Kind::Line | Kind::Polygon | Kind::PolyLine => a.points.iter().enumerate().map(|(i, p)| (100 + i, at.out(*p))).collect(),
        Kind::Highlight | Kind::Underline | Kind::Squiggly | Kind::StrikeOut | Kind::Note | Kind::Popup => vec![],
        Kind::Redact if !a.quads.is_empty() => vec![],
        _ => {
            let b = a.text_box.filter(|_| !a.callout.is_empty()).unwrap_or(a.rect);
            let r = at.out_rect(b).expand(3.);
            let c = r.center();
            let mut v = vec![
                (0, r.left_top()),
                (1, pos2(c.x, r.min.y)),
                (2, r.right_top()),
                (3, pos2(r.max.x, c.y)),
                (4, r.right_bottom()),
                (5, pos2(c.x, r.max.y)),
                (6, r.left_bottom()),
                (7, pos2(r.min.x, c.y)),
            ];
            if r.width() < 26. || r.height() < 26. {
                v.retain(|h| h.0 % 2 == 0);
            }
            v.extend(a.callout.iter().take(1).map(|p| (100, at.out(*p))));
            if a.kind == Kind::Stamp {
                v.push((99, pos2(c.x, r.min.y - 18.)));
            }
            v
        }
    }
}
fn size_cursor(_: &PageAt, _: kurbo::Rect, i: usize) -> CursorIcon {
    match i {
        0 | 4 => CursorIcon::ResizeNwSe,
        2 | 6 => CursorIcon::ResizeNeSw,
        1 | 5 => CursorIcon::ResizeVertical,
        _ => CursorIcon::ResizeHorizontal,
    }
}

/// Outlines and handles of what is chosen.
fn chosen(ui: &Ui, tab: &mut Tab, s: &mut Shared, pages: &[PageAt], p: &egui::Painter) {
    let blue = s.look.accent;
    match tab.sel.clone() {
        Sel::Notes { page, ids } | Sel::Fields { page, ids } => {
            if matches!(tab.act, Act::Move { .. } | Act::Size { .. } | Act::Edit(_)) {
                return;
            }
            let Some(at) = pages.iter().find(|a| a.id == page) else { return };
            for id in &ids {
                let Some(a) = tab.note(page, *id) else { continue };
                if a.kind.on_text() || a.kind == Kind::Redact && !a.quads.is_empty() {
                    for q in &a.quads {
                        let mut v: Vec<Pos2> = q.iter().map(|c| at.out(*c)).collect();
                        v.push(v[0]);
                        ants(p, &v, Color32::WHITE, blue);
                    }
                } else if !matches!(a.kind, Kind::Line | Kind::Polygon | Kind::PolyLine) {
                    let b = a.text_box.filter(|_| !a.callout.is_empty()).unwrap_or(a.rect);
                    let r = at.out_rect(b).expand(3.);
                    let v = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                    ants(p, &v, Color32::WHITE, blue);
                    // The others are lined up with the last one.
                    if ids.len() > 1 && Some(id) == ids.last() {
                        p.rect_stroke(r.expand(1.), 0., Stroke::new(1.5, blue), egui::StrokeKind::Outside);
                    }
                }
                if ids.len() == 1 {
                    draw_handles(p, &handles(&a, at), blue);
                }
            }
        }
        Sel::Box { page, rect, tool } => {
            let Some(at) = pages.iter().find(|a| a.id == page) else { return };
            let r = at.out_rect(rect);
            if tool == Tool::Crop {
                shade_around(p, at.rect, r);
                draw_handles(p, &box_handles(r), blue);
            }
            let v = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            ants(p, &v, Color32::WHITE, Color32::BLACK);
        }
        Sel::Items { page, .. } => {
            let _ = page;
            crate::content_edit::outline(ui, tab, s, pages, p);
        }
        _ => {}
    }
}
pub fn box_handles(r: Rect) -> Vec<(usize, Pos2)> {
    let c = r.center();
    vec![
        (0, r.left_top()),
        (1, pos2(c.x, r.min.y)),
        (2, r.right_top()),
        (3, pos2(r.max.x, c.y)),
        (4, r.right_bottom()),
        (5, pos2(c.x, r.max.y)),
        (6, r.left_bottom()),
        (7, pos2(r.min.x, c.y)),
    ]
}
fn shade_around(p: &egui::Painter, page: Rect, r: Rect) {
    let c = Color32::from_black_alpha(90);
    for q in [
        Rect::from_min_max(page.min, pos2(page.max.x, r.min.y)),
        Rect::from_min_max(pos2(page.min.x, r.max.y), page.max),
        Rect::from_min_max(pos2(page.min.x, r.min.y), pos2(r.min.x, r.max.y)),
        Rect::from_min_max(pos2(r.max.x, r.min.y), pos2(page.max.x, r.max.y)),
    ] {
        if q.is_positive() {
            p.rect_filled(q, 0., c);
        }
    }
}
pub fn draw_handles(p: &egui::Painter, v: &[(usize, Pos2)], c: Color32) {
    for (i, q) in v {
        if *i == 99 {
            p.line_segment([*q, *q + vec2(0., 18.)], Stroke::new(1., c));
            p.circle(*q, 4.5, Color32::WHITE, Stroke::new(1.3, c));
        } else {
            p.rect(Rect::from_center_size(*q, vec2(7., 7.)), 0., Color32::WHITE, Stroke::new(1.2, c), StrokeKind::Inside);
        }
    }
}

/// The place between letters that a point means, on the page where the drag goes on.
fn word_spot(tab: &mut Tab, s: &mut Shared, pages: &[PageAt], h: Pos2) -> Option<(usize, usize, Arc<PageText>)> {
    let at = pages.iter().min_by(|a, b| a.rect.distance_sq_to_pos(h).total_cmp(&b.rect.distance_sq_to_pos(h)))?;
    let t = tab.text_now(&mut s.service, at.id).0;
    let i = t.hit(at.back(h))?;
    Some((at.index, i, t))
}
fn unit_range(t: &PageText, i: usize, unit: u8, on: Option<usize>) -> Range<usize> {
    let i2 = on.unwrap_or(i).min(t.len().saturating_sub(1));
    match unit {
        2 => t.word_at(i2),
        3 => t.line_at(i2),
        4 => 0..t.len(),
        _ => i..i,
    }
}

#[allow(clippy::too_many_arguments)]
fn press(ui: &Ui, tab: &mut Tab, s: &mut Shared, which: usize, pages: &[PageAt], h: Pos2, mods: egui::Modifiers, now: f64, over: Option<(PageAt, Over)>) {
    let n = press_count(ui, s, h);
    let Some(at) = pages.iter().find(|a| a.rect.contains(h)).copied() else {
        if s.tool == Tool::Hand {
            tab.act = Act::Pan { at: h, fast: egui::Vec2::ZERO, time: now };
        } else if !mods.shift && matches!(tab.act, Act::Idle) && !matches!(over, Some((_, Over::Handle(..)))) {
            tab.sel = Sel::None;
        }
        if let Some((at, Over::Handle(id, i))) = over {
            grab(tab, s, &at, id, i, h);
        }
        return;
    };
    let q = at.back(h);
    let a = allowed(tab);
    // A second click ends a shape made of points.
    if let Act::Points { pts, page, tool, drag } = &mut tab.act {
        if *page == at.index && !*drag {
            if n >= 2 {
                let (t, v) = (*tool, std::mem::take(pts));
                tab.act = Act::Idle;
                finish_points(tab, s, &at, t, v);
            } else {
                let to = if mods.shift { straight(*pts.last().unwrap_or(&q), q) } else { q };
                if let Some(l) = pts.last_mut() {
                    *l = to;
                }
                pts.push(to);
            }
        }
        return;
    }
    match s.tool {
        t if over.as_ref().is_some_and(|o| matches!(t, Tool::Select | Tool::Hand | Tool::EditForm | Tool::Link | Tool::Redact) || laid_on(s, &o.1)) => {
            match over.unwrap().1 {
                Over::Handle(id, i) => return grab(tab, s, &at, id, i, h),
                Over::Note(x) if x.kind == Kind::Widget && s.tool != Tool::EditForm => {
                    if is_picker(s.tool) {
                        return press_field(tab, s, &at, &x, h);
                    }
                }
                Over::Note(x) if x.kind == Kind::Link && s.tool != Tool::Link => {
                    if is_picker(s.tool) {
                        s.pressed_link = Some((at.id, x.id, h));
                        if s.tool == Tool::Hand {
                            tab.act = Act::Pan { at: h, fast: egui::Vec2::ZERO, time: now };
                            return;
                        }
                    }
                }
                Over::Note(x) => {
                    let (page, ids) = match &tab.sel {
                        Sel::Notes { page, ids } | Sel::Fields { page, ids } if *page == at.id => (*page, ids.clone()),
                        _ => (at.id, vec![]),
                    };
                    let had = ids.contains(&x.id);
                    let mut ids = ids;
                    if mods.shift || mods.command {
                        if had {
                            ids.retain(|i| *i != x.id);
                        } else {
                            ids.push(x.id);
                        }
                    } else if !had {
                        ids = vec![x.id];
                    }
                    let widgets = x.kind == Kind::Widget;
                    tab.sel = if ids.is_empty() {
                        Sel::None
                    } else if widgets {
                        Sel::Fields { page, ids: ids.clone() }
                    } else {
                        Sel::Notes { page, ids: ids.clone() }
                    };
                    if n == 2 && !widgets {
                        tab.act = Act::Idle;
                        open_note(tab, s, &at, &x);
                        return;
                    }
                    if n == 2 && widgets {
                        s.cmds.push(Cmd::FieldProperties);
                        return;
                    }
                    let can = (if widgets { a.change } else { a.comment || a.change }) && !x.locked;
                    tab.act = if can && had | !ids.is_empty() {
                        Act::Press { page: at.index, ids, from: q, at: h, again: had }
                    } else {
                        Act::Idle
                    };
                    return;
                }
                Over::Text => {}
            }
        }
        _ => {}
    }
    match s.tool {
        Tool::Hand => {
            tab.sel = Sel::None;
            tab.act = Act::Pan { at: h, fast: egui::Vec2::ZERO, time: now };
        }
        Tool::Select => {
            if tab.popup.is_some() && !matches!(tab.sel, Sel::Words { .. }) {
                tab.popup = None;
            }
            let Some((pg, i, t)) = word_spot(tab, s, pages, h) else {
                // A page without words: drag around comments.
                tab.sel = Sel::None;
                tab.act = Act::Band { tool: Tool::Select, page: at.index, from: q, to: q };
                return;
            };
            if mods.alt {
                tab.sel = Sel::None;
                tab.act = Act::Band { tool: Tool::Select, page: at.index, from: q, to: q };
                return;
            }
            if mods.shift
                && let Sel::Words { b, a } = &mut tab.sel
            {
                *b = (pg, i);
                let a = *a;
                tab.act = Act::Words { tool: Tool::Select, unit: 1, first: (a.0, a.1..a.1) };
                return;
            }
            let r = unit_range(&t, i, n, t.letter_at(at.back(h)));
            tab.sel = if r.is_empty() { Sel::None } else { Sel::Words { a: (pg, r.start), b: (pg, r.end) } };
            tab.act = Act::Words { tool: Tool::Select, unit: n, first: (pg, r) };
        }
        Tool::Highlight | Tool::Underline | Tool::Strike | Tool::Squiggly | Tool::Replace | Tool::Redact => {
            tab.sel = Sel::None;
            let spot = word_spot(tab, s, pages, h);
            // Away from any words, or with Alt, it marks a box.
            let near = spot.as_ref().is_some_and(|(_, i, t)| {
                let close = t.quads(t.line_at((*i).min(t.len().saturating_sub(1))));
                close.iter().any(|c| {
                    let b = c.iter().fold(kurbo::Rect::from_points(c[0], c[0]), |b, p| b.union_pt(*p));
                    b.inflate(30., b.height() * 0.8).contains(q)
                })
            });
            match spot {
                Some((pg, i, t)) if near && !mods.alt => {
                    let r = unit_range(&t, i, n, t.letter_at(at.back(h)));
                    if !r.is_empty() {
                        tab.sel = Sel::Words { a: (pg, r.start), b: (pg, r.end) };
                    }
                    tab.act = Act::Words { tool: s.tool, unit: n, first: (pg, r) };
                }
                _ => tab.act = Act::Band { tool: s.tool, page: at.index, from: q, to: q },
            }
        }
        Tool::Insert => {
            let Some((pg, i, t)) = word_spot(tab, s, pages, h) else {
                s.say("There are no words here to insert something between.", true);
                return;
            };
            if let Some([lo, hi]) = t.caret(i) {
                let ht = (hi - lo).hypot();
                let mut c = made_by(Tool::Insert, s);
                c.rect = kurbo::Rect::new(lo.x - ht * 0.3, lo.y - ht * 0.22, lo.x + ht * 0.3, lo.y + ht * 0.42);
                let pid = tab.page_id(pg);
                let id = tab.change("Insert Text", pid, |d| d.add_annot(pid, &c));
                tab.sel = Sel::Notes { page: pid, ids: vec![id] };
                tab.open_popup(pid, id, true);
                s.tool_used();
            }
        }
        Tool::Note => {
            let mut c = made_by(Tool::Note, s);
            c.rect = kurbo::Rect::new(q.x - 10., q.y - 10., q.x + 10., q.y + 10.);
            let id = tab.change("Add Note", at.id, |d| d.add_annot(at.id, &c));
            tab.sel = Sel::Notes { page: at.id, ids: vec![id] };
            tab.open_popup(at.id, id, true);
            s.tool_used();
        }
        Tool::Typewriter | Tool::AddText => {
            let mut c = made_by(s.tool, s);
            c.page = at.id;
            let turn = tab.doc.rotation(at.id) as f64;
            c.turn = turn.rem_euclid(360.);
            let up = c.look.size;
            // The words start where the click was.
            let base = Affine::translate(q.to_vec2()) * Affine::rotate(c.turn.to_radians());
            c.rect = base.transform_rect_bbox(kurbo::Rect::new(0., -up * 0.7, up, up * 0.5));
            tab.act = Act::Edit(Box::new(Edit::note(at.index, c, true)));
            tab.sel = Sel::None;
        }
        Tool::Tick | Tool::Cross | Tool::Dot => {
            let mut c = made_by(s.tool, s);
            let z = s.prefs.style(s.tool).size;
            let k = Affine::translate(q.to_vec2()) * Affine::rotate((tab.doc.rotation(at.id) as f64).to_radians()) * Affine::scale(z / 12.);
            let line = |v: &[(f64, f64)]| -> Vec<Point> {
                // Points close together keep the corners sharp.
                let mut o = vec![];
                for w in v.windows(2) {
                    for i in 0..8 {
                        let f = i as f64 / 8.;
                        o.push(k * Point::new(w[0].0 + (w[1].0 - w[0].0) * f, w[0].1 + (w[1].1 - w[0].1) * f));
                    }
                }
                o.push(k * Point::new(v[v.len() - 1].0, v[v.len() - 1].1));
                o
            };
            c.width = z * 0.13;
            match s.tool {
                Tool::Tick => c.ink = vec![line(&[(-4., 0.5), (-1.2, -3.6), (4.5, 5.)])],
                Tool::Cross => c.ink = vec![line(&[(-3.6, -3.6), (3.6, 3.6)]), line(&[(-3.6, 3.6), (3.6, -3.6)])],
                _ => {
                    c.rect = kurbo::Rect::from_center_size(q, (z * 0.6, z * 0.6));
                    c.width = 0.;
                }
            }
            c.subject = c.kind.title().into();
            let id = tab.change(s.tool_title(), at.id, |d| d.add_annot(at.id, &c));
            let _ = id;
            s.tool_used();
        }
        Tool::Line | Tool::Arrow | Tool::Distance => {
            tab.act = Act::Points { tool: s.tool, page: at.index, pts: vec![q, q], drag: true };
        }
        Tool::Polygon | Tool::Cloud | Tool::PolyLine | Tool::Perimeter | Tool::Area => {
            tab.act = Act::Points { tool: s.tool, page: at.index, pts: vec![q, q], drag: false };
        }
        Tool::Pencil => tab.act = Act::Ink { page: at.index, pts: vec![q] },
        Tool::Eraser => tab.act = Act::Rub { page: at.index, gone: 0 },
        Tool::Stamp | Tool::AttachFile => {
            tab.act = Act::Band { tool: s.tool, page: at.index, from: q, to: q };
        }
        Tool::Crop => {
            // Pull at the box that is there already, or start a new one.
            if let Sel::Box { page, rect, tool: Tool::Crop } = tab.sel.clone()
                && page == at.id
            {
                let r = at.out_rect(rect);
                if n == 2 && r.contains(h) {
                    s.cmds.push(Cmd::CropPages);
                    return;
                }
                if let Some((i, _)) = box_handles(r).into_iter().find(|b| (b.1 - h).length() < 8.) {
                    s.crop_grab = Some((i, rect));
                    tab.act = Act::Band { tool: Tool::Crop, page: at.index, from: q, to: q };
                    return;
                }
                if r.contains(h) {
                    s.crop_grab = Some((8, rect));
                    tab.act = Act::Band { tool: Tool::Crop, page: at.index, from: q, to: q };
                    return;
                }
            }
            s.crop_grab = None;
            tab.sel = Sel::None;
            tab.act = Act::Band { tool: Tool::Crop, page: at.index, from: q, to: q };
        }
        Tool::EditText | Tool::EditObject => crate::content_edit::press(tab, s, &at, h, n, mods),
        _ => {
            if !mods.shift {
                tab.sel = Sel::None;
            }
            tab.act = Act::Band { tool: s.tool, page: at.index, from: q, to: q };
        }
    }
    let _ = which;
}

/// Start pulling a handle.
fn grab(tab: &mut Tab, s: &mut Shared, at: &PageAt, id: Id, handle: usize, _: Pos2) {
    let Some(a) = tab.note(at.id, id) else { return };
    let a = if a.kind == Kind::Widget { a } else { a };
    let f = float(tab, s, at, id, None);
    let rev = tab.doc.rev();
    tab.act = Act::Size { page: at.index, id, handle, was: Box::new(a.clone()), now: Box::new(a), float: f, rev };
}

/// A picture of one annotation alone, at the size it has on the screen.
fn float(tab: &Tab, s: &mut Shared, at: &PageAt, id: Id, doc: Option<&Doc>) -> Option<Float> {
    let doc = doc.unwrap_or(&tab.doc);
    let a = doc.annot(at.id, id)?;
    let ppp = s.ctx.pixels_per_point();
    let r = at.out_rect(a.rect).expand(2.).intersect(at.rect.expand(400.));
    if !r.is_positive() {
        return None;
    }
    let min = pos2((r.min.x * ppp).floor() / ppp, (r.min.y * ppp).floor() / ppp);
    let (w, h) = (((r.max.x - min.x) * ppp).ceil().clamp(1., 5000.), ((r.max.y - min.y) * ppp).ceil().clamp(1., 5000.));
    // `at.m` leads from the page to the screen; the painter starts from the page as seen.
    let m = Affine::scale(ppp as f64) * Affine::translate((-min.x as f64, -min.y as f64)) * at.m * doc.page_matrix(at.id).inverse();
    let paint = Paint { page: false, notes: true, only: Some(id), paper: false, layers: tab.layers.clone(), ..Default::default() };
    let t = s.service.painter.draw(doc, at.id, m, w as u16, h as u16, &paint);
    let tex = s.ctx.load_texture("float", crate::service::image(t, false), egui::TextureOptions::LINEAR);
    Some(Float { tex, rect: at.back_rect(Rect::from_min_size(min, vec2(w, h) / ppp)) })
}

/// The point that lies straight or at half a right angle from another.
pub fn straight(from: Point, to: Point) -> Point {
    let d = to - from;
    let step = std::f64::consts::FRAC_PI_4 / 2.;
    let a = (d.atan2() / step).round() * step;
    let u = Vec2::from_angle(a);
    from + u * d.dot(u)
}
fn even(from: Point, to: Point) -> Point {
    let d = to - from;
    let m = d.x.abs().max(d.y.abs());
    Point::new(from.x + m * d.x.signum(), from.y + m * d.y.signum())
}
pub fn pulled(r: kurbo::Rect, at: &PageAt, handle: usize, to: Point, keep: bool) -> kurbo::Rect {
    // Work on the screen, where the handles are numbered, then go back to the page.
    let mut q = at.out_rect(r);
    let t = at.out(to);
    let ratio = q.width() / q.height().max(0.1);
    if matches!(handle, 0 | 6 | 7) {
        q.min.x = t.x.min(q.max.x - 4.);
    }
    if matches!(handle, 2..=4) {
        q.max.x = t.x.max(q.min.x + 4.);
    }
    if matches!(handle, 0..=2) {
        q.min.y = t.y.min(q.max.y - 4.);
    }
    if matches!(handle, 4..=6) {
        q.max.y = t.y.max(q.min.y + 4.);
    }
    if keep && handle % 2 == 0 {
        let h = q.width() / ratio;
        if matches!(handle, 0 | 2) { q.min.y = q.max.y - h } else { q.max.y = q.min.y + h }
    }
    at.back_rect(q)
}

#[allow(clippy::too_many_arguments)]
fn going_on(ui: &Ui, tab: &mut Tab, s: &mut Shared, which: usize, pages: &[PageAt], h: Pos2, down: bool, released: bool, mods: egui::Modifiers, now: f64, p: &egui::Painter) {
    // Scroll on when the pointer is dragged out of the window.
    if down && matches!(tab.act, Act::Words { .. } | Act::Band { .. } | Act::Move { .. } | Act::Ink { .. }) {
        let area = tab.views[which].area;
        let d = |v: f32, a: f32, b: f32| if v < a + 12. { a + 12. - v } else if v > b - 12. { b - 12. - v } else { 0. };
        let by = vec2(d(h.x, area.min.x, area.max.x), d(h.y, area.min.y, area.max.y));
        if by != egui::Vec2::ZERO && !matches!(tab.act, Act::Ink { .. }) {
            tab.views[which].scroll(by * 0.35, now);
            ui.ctx().request_repaint();
        }
    }
    let act = std::mem::take(&mut tab.act);
    tab.act = match act {
        Act::Idle => {
            if s.tool == Tool::Stamp && s.stamp_ready() {
                stamp_shadow(tab, s, pages, h, p);
            }
            if released {
                follow_link(tab, s, h);
            }
            Act::Idle
        }
        Act::Pan { at, fast, time } => {
            let d = h - at;
            let dt = (now - time).max(0.001) as f32;
            let v = if d == egui::Vec2::ZERO && dt < 0.05 { fast } else { fast * 0.6 + d / dt * 0.4 };
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            let view = &mut tab.views[which];
            if down {
                view.fling = egui::Vec2::ZERO;
                view.scroll(d, now);
                ui.ctx().request_repaint();
                Act::Pan { at: h, fast: v, time: if d == egui::Vec2::ZERO { time } else { now } }
            } else {
                if v.length() > 120. && now - time < 0.06 {
                    view.fling = v.clamp(vec2(-6000., -6000.), vec2(6000., 6000.));
                }
                follow_link(tab, s, h);
                Act::Idle
            }
        }
        Act::Words { tool, unit, first } => {
            if let Some((pg, i, t)) = word_spot(tab, s, pages, h) {
                let at = pages.iter().find(|a| a.index == pg).copied();
                let r = unit_range(&t, i, unit, at.and_then(|a| t.letter_at(a.back(h))));
                let r = if r.is_empty() { i..i } else { r };
                let (a, b) = ((first.0, first.1.start), (first.0, first.1.end));
                let (c, d) = ((pg, r.start), (pg, r.end));
                // Grow from the first word in either direction.
                let (a, b) = if c < a { (b, c) } else { (a, d.max(b)) };
                tab.sel = if a == b { Sel::None } else { Sel::Words { a, b } };
                ui.ctx().set_cursor_icon(CursorIcon::Text);
            }
            if down {
                Act::Words { tool, unit, first }
            } else {
                if tool == Tool::Select {
                    if tab.sel == Sel::None {
                        follow_link(tab, s, h);
                    }
                    s.pressed_link = None;
                } else {
                    mark_words(tab, s, tool);
                }
                Act::Idle
            }
        }
        Act::Band { tool, page, from, .. } => {
            let Some(at) = pages.iter().find(|a| a.index == page).copied() else { return };
            let mut to = at.back(at.rect.clamp(h));
            if mods.shift && !matches!(tool, Tool::Select | Tool::Zoom) {
                to = even(from, to);
            }
            let r = kurbo::Rect::from_points(from, to);
            if down {
                band(tab, s, &at, tool, from, to, p);
                ui.ctx().request_repaint();
                Act::Band { tool, page, from, to }
            } else {
                finish_band(ui, tab, s, which, &at, tool, from, r, h, mods, now);
                std::mem::take(&mut tab.act)
            }
        }
        Act::Points { tool, page, mut pts, mut drag } => {
            let Some(at) = pages.iter().find(|a| a.index == page).copied() else {
                tab.act = Act::Points { tool, page, pts, drag };
                return;
            };
            let q = at.back(at.rect.clamp(h));
            let n = pts.len();
            let to = if mods.shift && n > 1 { straight(pts[n - 2], q) } else { q };
            pts[n - 1] = to;
            let c = s.prefs.style(tool);
            draw_points(p, &at, tool, &pts, &c, s);
            ui.ctx().request_repaint();
            if drag && released {
                if (at.out(pts[0]) - at.out(pts[1])).length() < 4. {
                    // A click: the end comes with the next click.
                    drag = false;
                } else {
                    finish_points(tab, s, &at, tool, pts);
                    return;
                }
            }
            let line = matches!(tool, Tool::Line | Tool::Arrow | Tool::Distance);
            if line && !drag && pts.len() > 2 {
                pts.truncate(2);
                finish_points(tab, s, &at, tool, pts);
                return;
            }
            Act::Points { tool, page, pts, drag }
        }
        Act::Ink { page, mut pts } => {
            let Some(at) = pages.iter().find(|a| a.index == page).copied() else { return };
            // Every place the pointer passed, not only where it is now.
            let moves: Vec<Pos2> = ui.input(|i| {
                i.events.iter().filter_map(|e| if let egui::Event::PointerMoved(p) = e { Some(*p) } else { None }).collect()
            });
            for m in moves {
                let q = at.back(at.rect.clamp(m));
                if pts.last().is_none_or(|l| (*l - q).hypot() * at.scale > 0.7) {
                    pts.push(q);
                }
            }
            let st = s.prefs.style(Tool::Pencil);
            let v: Vec<Pos2> = pts.iter().map(|q| at.out(*q)).collect();
            let k = Stroke::new((st.width * at.scale) as f32, crate::kit::color32(st.color).gamma_multiply(st.opacity));
            p.add(Shape::line(v, k));
            ui.ctx().request_repaint();
            if down {
                Act::Ink { page, pts }
            } else {
                finish_ink(tab, s, &at, pts, now);
                Act::Idle
            }
        }
        Act::Rub { page, gone } => {
            let Some(at) = pages.iter().find(|a| a.index == page).copied() else { return };
            let r = 7. / at.scale;
            p.circle_stroke(h, 7., Stroke::new(1., Color32::from_gray(60)));
            let n = rub(tab, &at, at.back(h), r, gone > 0);
            ui.ctx().request_repaint();
            if down { Act::Rub { page, gone: gone + n } } else { Act::Idle }
        }
        Act::Press { page, ids, from, at: start, again } => {
            if down && (h - start).length() > 3.5 {
                let Some(at) = pages.iter().find(|a| a.index == page).copied() else { return };
                let notes = tab.notes(at.id);
                let ids: Vec<Id> = ids
                    .into_iter()
                    .filter(|i| notes.iter().any(|a| a.id == *i && !a.kind.on_text() && !a.locked && !(a.kind == Kind::Redact && !a.quads.is_empty())))
                    .collect();
                if ids.is_empty() {
                    return;
                }
                let float = ids.iter().filter_map(|i| float(tab, s, &at, *i, None)).collect();
                Act::Move { page, ids, from, now: from, float }
            } else if down {
                Act::Press { page, ids, from, at: start, again }
            } else {
                // A plain click opens a note, and a second one a text box.
                if let Some(at) = pages.iter().find(|a| a.index == page).copied()
                    && ids.len() == 1
                    && let Some(a) = tab.note(at.id, ids[0])
                {
                    if a.kind == Kind::Note || a.kind.on_text() || a.kind == Kind::Caret {
                        if tab.popup.as_ref().is_none_or(|p| p.id != a.id) {
                            tab.open_popup(at.id, a.id, false);
                        }
                    } else {
                        tab.popup = None;
                        if again && a.kind == Kind::Text && !a.locked {
                            open_note(tab, s, &at, &a);
                            return;
                        }
                    }
                }
                Act::Idle
            }
        }
        Act::Move { page, ids, from, float, .. } => {
            let Some(at) = pages.iter().find(|a| a.index == page).copied() else { return };
            let mut q = at.back(h);
            if mods.shift {
                let d = q - from;
                q = if d.x.abs() > d.y.abs() { Point::new(q.x, from.y) } else { Point::new(from.x, q.y) };
            }
            let d = q - from;
            for f in &float {
                let r = at.out_rect(f.rect + d);
                p.image(f.tex.id(), r, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
            }
            ui.ctx().set_cursor_icon(CursorIcon::Move);
            ui.ctx().request_repaint();
            if down {
                Act::Move { page, ids, from, now: q, float }
            } else {
                let copy = mods.alt;
                let moved = shift(tab, at.id, &ids, d, copy);
                let rev = tab.rev(at.id);
                for f in float {
                    tab.ghosts.push(Ghost { page: at.id, rev, tex: f.tex, rect: f.rect + d, back: vec![], seen: at.m });
                }
                if copy {
                    tab.sel = match &tab.sel {
                        Sel::Fields { page, .. } => Sel::Fields { page: *page, ids: moved },
                        _ => Sel::Notes { page: at.id, ids: moved },
                    };
                }
                Act::Idle
            }
        }
        Act::Size { page, id, handle, was, mut now, mut float, mut rev } => {
            let Some(at) = pages.iter().find(|a| a.index == page).copied() else { return };
            let q = at.back(h);
            reshape(&was, &mut now, &at, handle, q, h, mods.shift);
            // Draw it as it will be, on a copy that is thrown away.
            let mut d = tab.doc.clone();
            put_shape(&mut d, &was, &now);
            if let Some(f) = self::float(tab, s, &at, id, Some(&d)) {
                float = Some(f);
            }
            if let Some(f) = &float {
                p.image(f.tex.id(), at.out_rect(f.rect), Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
            }
            rev = rev.max(1);
            draw_handles(p, &handles(&now, &at), s.look.accent);
            ui.ctx().request_repaint();
            if down {
                Act::Size { page, id, handle, was, now, float, rev }
            } else {
                if now != was {
                    tab.change(if handle == 99 { "Turn" } else { "Change Size" }, at.id, |d| put_shape(d, &was, &now));
                    if let Some(f) = float {
                        let rev = tab.rev(at.id);
                        tab.ghosts.push(Ghost { page: at.id, rev, tex: f.tex, rect: f.rect, back: vec![], seen: at.m });
                    }
                }
                Act::Idle
            }
        }
        Act::Grab(g) => {
            let Some(at) = pages.iter().find(|a| a.index == g.page).copied() else {
                tab.unlift();
                return;
            };
            crate::content_edit::pull(ui, tab, s, &at, g, h, down, mods, p)
        }
        a => a,
    };
}

/// Apply a pull at a handle.
fn reshape(was: &Annot, now: &mut Annot, at: &PageAt, handle: usize, q: Point, h: Pos2, keep: bool) {
    *now = was.clone();
    match handle {
        100.. if !was.callout.is_empty() => {
            now.callout[0] = q;
            bend(now);
        }
        100.. => {
            let i = handle - 100;
            if i < now.points.len() {
                let other = now.points[if i == 0 { 1.min(now.points.len() - 1) } else { i - 1 }];
                now.points[i] = if keep { straight(other, q) } else { q };
            }
            if now.scale.is_some() {
                now.contents = measured(now);
            }
        }
        99 => {
            let c = at.out_rect(was.rect).center();
            let mut deg = ((h - c).angle().to_degrees() + 90.) as f64;
            if keep || (deg / 90. - (deg / 90.).round()).abs() < 0.04 {
                let s = if keep { 15. } else { 90. };
                deg = (deg / s).round() * s;
            }
            now.turn = was.turn - deg;
        }
        _ => {
            let stamp = matches!(was.kind, Kind::Stamp) && !keep;
            if !was.callout.is_empty() {
                let b = was.text_box.unwrap_or(was.rect);
                now.text_box = Some(pulled(b, at, handle, q, false));
                bend(now);
            } else {
                let r = pulled(was.rect, at, handle, q, keep || stamp);
                if matches!(was.kind, Kind::Ink | Kind::Redact | Kind::Link) || !was.points.is_empty() {
                    let (sx, sy) = (r.width() / was.rect.width().max(0.1), r.height() / was.rect.height().max(0.1));
                    now.transform(Affine::new([sx, 0., 0., sy, r.x0 - was.rect.x0 * sx, r.y0 - was.rect.y0 * sy]));
                }
                now.rect = r;
            }
        }
    }
}

/// Lead the line of a callout to the nearest side of its box.
fn bend(a: &mut Annot) {
    let (Some(b), Some(tip)) = (a.text_box, a.callout.first().copied()) else { return };
    let c = b.center();
    let d = tip - c;
    let wide = d.x.abs() / b.width().max(1.) > d.y.abs() / b.height().max(1.);
    let (end, knee) = if wide {
        let x = if d.x > 0. { b.x1 } else { b.x0 };
        let k = x + d.x.signum() * ((tip.x - x).abs() * 0.4).min(18.);
        (Point::new(x, c.y), Point::new(k, c.y))
    } else {
        let y = if d.y > 0. { b.y1 } else { b.y0 };
        let k = y + d.y.signum() * ((tip.y - y).abs() * 0.4).min(18.);
        (Point::new(c.x, y), Point::new(c.x, k))
    };
    a.callout = vec![tip, knee, end];
}

/// Write a changed shape into the document; pictures of stamps are stretched or turned.
fn put_shape(d: &mut Doc, was: &Annot, now: &Annot) {
    match now.kind {
        Kind::Widget => {
            d.edit(now.id, |x| {
                x.set("Rect", now.rect);
            });
            let f = d.form();
            if let Some((i, _)) = f.of.get(&now.id) {
                let f = &f.fields[*i];
                if matches!(f.kind, FieldKind::Check | FieldKind::Radio) {
                    d.edit(now.id, |x| {
                        x.remove("AP");
                    });
                }
                d.draw_field(f);
            }
        }
        Kind::Stamp if now.turn != was.turn => d.turn_stamp(now.id, now.turn - was.turn),
        Kind::Stamp => {
            d.edit(now.id, |x| {
                x.set("Rect", now.rect);
            });
        }
        _ => d.set_annot(now),
    }
}

/// Line up, size alike or spread out what is chosen. The one chosen last stays as it is.
pub fn line_up(tab: &mut Tab, c: Cmd) {
    let (Sel::Fields { page, ids } | Sel::Notes { page, ids }) = tab.sel.clone() else { return };
    // As seen, so that left is left on a turned page too.
    let (w, h) = tab.doc.page_size(page);
    let m = turned(tab.views[tab.focus].turn, w, h) * tab.doc.page_matrix(page);
    let mut v: Vec<(Annot, kurbo::Rect)> =
        ids.iter().filter_map(|i| tab.note(page, *i)).filter(|a| !a.locked).map(|a| (a.clone(), m.transform_rect_bbox(a.rect))).collect();
    let Some(k) = v.last().map(|x| x.1) else { return };
    let across = c == Cmd::SpreadAcross;
    if across || c == Cmd::SpreadDown {
        let (lo, hi) = (|r: &kurbo::Rect| if across { r.x0 } else { r.y0 }, |r: &kurbo::Rect| if across { r.x1 } else { r.y1 });
        v.sort_by(|a, b| (lo(&a.1) + hi(&a.1)).total_cmp(&(lo(&b.1) + hi(&b.1))));
        let all = hi(&v[v.len() - 1].1) - lo(&v[0].1);
        let gap = (all - v.iter().map(|x| hi(&x.1) - lo(&x.1)).sum::<f64>()) / (v.len() - 1).max(1) as f64;
        let mut at = lo(&v[0].1);
        for (_, r) in &mut v {
            let by = at - lo(r);
            *r = *r + if across { Vec2::new(by, 0.) } else { Vec2::new(0., by) };
            at = hi(r) + gap;
        }
    } else {
        for (_, r) in &mut v {
            *r = match c {
                Cmd::LineLeft => *r + Vec2::new(k.x0 - r.x0, 0.),
                Cmd::LineCenter => *r + Vec2::new(k.center().x - r.center().x, 0.),
                Cmd::LineRight => *r + Vec2::new(k.x1 - r.x1, 0.),
                Cmd::LineTop => *r + Vec2::new(0., k.y0 - r.y0),
                Cmd::LineMiddle => *r + Vec2::new(0., k.center().y - r.center().y),
                Cmd::LineBottom => *r + Vec2::new(0., k.y1 - r.y1),
                Cmd::SameWidth => kurbo::Rect::new(r.x0, r.y0, r.x0 + k.width(), r.y1),
                _ => kurbo::Rect::new(r.x0, r.y0, r.x1, r.y0 + k.height()),
            };
        }
    }
    let back = m.inverse();
    tab.change(c.title(), page, |d| {
        for (was, r) in &v {
            let r = back.transform_rect_bbox(*r);
            if (r.width() - was.rect.width()).abs() < 0.01 && (r.height() - was.rect.height()).abs() < 0.01 {
                d.shift_annot(page, was.id, r.origin() - was.rect.origin());
            } else {
                put_shape(d, was, &Annot { rect: r, ..was.clone() });
            }
        }
    });
}

/// Move annotations, or put copies beside them. Returns the numbers of what was moved.
pub fn shift(tab: &mut Tab, page: Id, ids: &[Id], d: Vec2, copy: bool) -> Vec<Id> {
    if d.hypot() < 1e-6 {
        return ids.to_vec();
    }
    let ids = ids.to_vec();
    tab.change(if copy { "Copy" } else { "Move" }, page, |doc| {
        ids.iter()
            .map(|i| {
                let id = if copy { doc.copy_annot(page, *i, page) } else { *i };
                doc.shift_annot(page, id, d);
                id
            })
            .collect()
    })
}

fn band(tab: &Tab, s: &mut Shared, at: &PageAt, tool: Tool, from: Point, to: Point, p: &egui::Painter) {
    let r = Rect::from_two_pos(at.out(from), at.out(to));
    let st = s.prefs.style(tool);
    let c = crate::kit::color32(st.color);
    let k = Stroke::new((st.width * at.scale).max(1.) as f32, c);
    match tool {
        Tool::Rect => {
            let f = st.fill.map_or(Color32::TRANSPARENT, crate::kit::color32);
            p.rect(r, 0., f, k, StrokeKind::Inside);
        }
        Tool::Oval => {
            let f = st.fill.map_or(Color32::TRANSPARENT, crate::kit::color32);
            p.add(Shape::Ellipse(egui::epaint::EllipseShape { center: r.center(), radius: r.size() / 2., fill: f, stroke: k, angle: 0. }));
        }
        Tool::TextBox => {
            p.rect(r, 0., Color32::from_rgba_unmultiplied(255, 255, 255, 170), k, StrokeKind::Inside);
        }
        Tool::Callout => {
            let mut a = made_by(Tool::Callout, s);
            a.text_box = Some(callout_box(from, to, a.look.size, at, tab));
            a.callout = vec![from, from, from];
            bend(&mut a);
            let v: Vec<Pos2> = a.callout.iter().map(|q| at.out(*q)).collect();
            p.add(Shape::line(v, k));
            p.rect(at.out_rect(a.text_box.unwrap()), 0., Color32::WHITE, k, StrokeKind::Inside);
        }
        Tool::Highlight => {
            p.rect_filled(r, 0., c.gamma_multiply(0.4));
        }
        Tool::Redact => {
            p.rect(r, 0., Color32::from_rgba_unmultiplied(220, 30, 30, 40), Stroke::new(1.2, Color32::from_rgb(210, 30, 30)), StrokeKind::Inside);
        }
        Tool::Crop => {
            let r = crop_now(s, at, from, to).map_or(r, |c| at.out_rect(c));
            shade_around(p, at.rect, r);
            let v = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            ants(p, &v, Color32::WHITE, Color32::BLACK);
        }
        Tool::Stamp | Tool::AttachFile if r.width() < 6. && r.height() < 6. => {}
        _ => {
            let v = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            ants(p, &v, Color32::WHITE, Color32::BLACK);
        }
    }
    if matches!(tool, Tool::Crop | Tool::Rect | Tool::Link | Tool::TextField) && r.width() > 30. {
        let u = s.prefs.unit;
        let t = format!("{} × {} {}", u.show(r.width() as f64 / at.scale), u.show(r.height() as f64 / at.scale), u.short());
        let g = p.layout_no_wrap(t, crate::kit::font(11.), Color32::WHITE);
        let q = Rect::from_min_size(r.right_bottom() + vec2(6., 6.), g.size() + vec2(8., 4.));
        p.rect_filled(q, 1., Color32::from_black_alpha(170));
        p.galley(q.min + vec2(4., 2.), g, Color32::WHITE);
    }
}

fn crop_now(s: &Shared, at: &PageAt, from: Point, to: Point) -> Option<kurbo::Rect> {
    let (i, r) = s.crop_grab?;
    Some(if i == 8 {
        r + (to - from)
    } else {
        pulled(r, at, i, to, false)
    })
}

fn callout_box(from: Point, to: Point, size: f64, at: &PageAt, tab: &Tab) -> kurbo::Rect {
    let turned = tab.doc.rotation(at.id) % 180 != 0;
    let (w, h) = if turned { (size * 2.4, size * 11.) } else { (size * 11., size * 2.4) };
    let d = to - from;
    let x = if d.x >= 0. { to.x } else { to.x - w };
    let y = to.y - h / 2.;
    kurbo::Rect::new(x, y, x + w, y + h)
}

#[allow(clippy::too_many_arguments)]
fn finish_band(ui: &Ui, tab: &mut Tab, s: &mut Shared, which: usize, at: &PageAt, tool: Tool, from: Point, r: kurbo::Rect, h: Pos2, mods: egui::Modifiers, now: f64) {
    let small = r.width() * at.scale < 5. && r.height() * at.scale < 5.;
    let turn = (tab.doc.rotation(at.id) as f64).rem_euclid(360.);
    match tool {
        Tool::Select => {
            if small {
                follow_link(tab, s, h);
                return;
            }
            // Words within the box, or else comments.
            let t = tab.text_now(&mut s.service, at.id).0;
            let words = boxed_words(&t, r);
            if !words.is_empty() {
                s.say("Copied the words in the box.", false);
                ui.ctx().copy_text(words);
                return;
            }
            let ids: Vec<Id> = tab.notes(at.id).iter().filter(|a| a.kind.is_comment() && r.union(a.rect) == r).map(|a| a.id).collect();
            tab.sel = if ids.is_empty() { Sel::None } else { Sel::Notes { page: at.id, ids } };
        }
        Tool::Zoom => {
            let v = &mut tab.views[which];
            if small {
                let k = if mods.alt { 1. / 1.5 } else { 1.5 };
                v.remember();
                v.zoom_by(v.scale * k, h, now);
            } else {
                let m = tab.doc.page_matrix(at.id);
                v.show_box(at.index, m.transform_rect_bbox(r));
            }
        }
        Tool::Snapshot => {
            if small {
                return;
            }
            copy_part(tab, s, at.id, r);
            tab.sel = Sel::Box { page: at.id, rect: r, tool };
            s.tool_used();
        }
        Tool::Crop => {
            let page = tab.doc.crop_box(at.id);
            let new = crop_now(s, at, from, at.back(at.rect.clamp(h))).unwrap_or(r).intersect(page);
            s.crop_grab = None;
            if new.width() * at.scale > 6. && new.height() * at.scale > 6. {
                tab.sel = Sel::Box { page: at.id, rect: new, tool };
            }
        }
        Tool::Rect | Tool::Oval => {
            let mut a = made_by(tool, s);
            a.rect = if small { kurbo::Rect::from_center_size(from, (72., 48.)) } else { r };
            add(tab, s, at, a, s.tool_title());
        }
        Tool::Highlight | Tool::Underline | Tool::Strike | Tool::Squiggly | Tool::Redact => {
            if small {
                return;
            }
            let mut a = made_by(tool, s);
            a.rect = r;
            a.quads = vec![Annot::quad_of(r)];
            if tool == Tool::Redact {
                a.quads.clear();
            }
            add(tab, s, at, a, s.tool_title());
        }
        Tool::TextBox => {
            let mut a = made_by(tool, s);
            a.page = at.id;
            a.turn = turn;
            let z = a.look.size;
            a.rect = if small {
                let k = Affine::translate(from.to_vec2()) * Affine::rotate(turn.to_radians());
                k.transform_rect_bbox(kurbo::Rect::new(0., -z * 2., z * 14., 0.))
            } else {
                r
            };
            tab.act = Act::Edit(Box::new(Edit::note(at.index, a, true)));
        }
        Tool::Callout => {
            let to = at.back(at.rect.clamp(h));
            let mut a = made_by(tool, s);
            a.page = at.id;
            a.turn = turn;
            let to = if small { from + Vec2::new(60., 40.) } else { to };
            a.text_box = Some(callout_box(from, to, a.look.size, at, tab));
            a.callout = vec![from, from, from];
            bend(&mut a);
            a.rect = a.text_box.unwrap();
            tab.act = Act::Edit(Box::new(Edit::note(at.index, a, true)));
        }
        Tool::Stamp => place_stamp(tab, s, at, from, (!small).then_some(r)),
        Tool::AttachFile => s.ask_attach = Some((at.id, from)),
        Tool::Link => {
            if small {
                return;
            }
            let mut a = made_by(tool, s);
            a.rect = r;
            let id = tab.change("Add Link", at.id, |d| d.add_annot(at.id, &a));
            tab.sel = Sel::Notes { page: at.id, ids: vec![id] };
            s.new_link = Some((at.id, id));
        }
        Tool::PlaceSign => s.sign_place = Some((at.id, if small { kurbo::Rect::from_center_size(from, (180., 54.)) } else { r })),
        t if t.field().is_some() => {
            let kind = t.field().unwrap();
            let r = if small {
                let (w, h) = match kind {
                    FieldKind::Check | FieldKind::Radio => (14., 14.),
                    FieldKind::List => (140., 60.),
                    FieldKind::Button => (90., 22.),
                    FieldKind::Sign => (180., 48.),
                    _ => (140., 20.),
                };
                let (w, h) = if turn as i32 % 180 != 0 { (h, w) } else { (w, h) };
                kurbo::Rect::new(from.x, from.y - h, from.x + w, from.y)
            } else {
                r
            };
            crate::fields::add(tab, s, at.id, r, kind);
        }
        Tool::AddImage => s.ask_image = Some((at.id, if small { None } else { Some(r) }, from)),
        Tool::EditObject if !small => crate::content_edit::band(tab, s, at, r),
        _ => {}
    }
}

/// Put a new comment on the page and choose it.
fn add(tab: &mut Tab, s: &mut Shared, at: &PageAt, a: Annot, name: &str) -> Id {
    let id = tab.change(name, at.id, |d| d.add_annot(at.id, &a));
    if a.kind != Kind::Redact {
        tab.sel = Sel::Notes { page: at.id, ids: vec![id] };
    } else {
        tab.sel = Sel::None;
    }
    s.tool_used();
    id
}

fn finish_points(tab: &mut Tab, s: &mut Shared, at: &PageAt, tool: Tool, mut pts: Vec<Point>) {
    pts.dedup_by(|a, b| (*a - *b).hypot() * at.scale < 1.5);
    let need = if matches!(tool, Tool::Polygon | Tool::Cloud | Tool::Area) { 3 } else { 2 };
    if pts.len() < need {
        return;
    }
    let mut a = made_by(tool, s);
    a.points = pts;
    if a.scale.is_some() {
        a.contents = measured(&a);
    }
    let name = s.tool_title();
    add(tab, s, at, a, name);
}

fn draw_points(p: &egui::Painter, at: &PageAt, tool: Tool, pts: &[Point], st: &Style, s: &Shared) {
    let v: Vec<Pos2> = pts.iter().map(|q| at.out(*q)).collect();
    let k = Stroke::new((st.width * at.scale).max(1.) as f32, crate::kit::color32(st.color));
    let closed = matches!(tool, Tool::Polygon | Tool::Cloud | Tool::Area);
    if closed && v.len() > 2 {
        p.add(Shape::closed_line(v.clone(), Stroke::new(k.width, k.color.gamma_multiply(0.45))));
    }
    p.add(Shape::line(v.clone(), k));
    if !matches!(tool, Tool::Line | Tool::Arrow) {
        for q in &v {
            p.rect_filled(Rect::from_center_size(*q, vec2(4., 4.)), 0., k.color);
        }
    }
    if tool == Tool::Arrow && v.len() > 1 {
        let (a, b) = (v[v.len() - 2], v[v.len() - 1]);
        if (b - a).length() > 6. {
            let u = (a - b).normalized();
            let l = (st.width * at.scale * 4.).max(8.) as f32;
            for t in [0.45f32, -0.45] {
                p.line_segment([b, b + egui::emath::Rot2::from_angle(t) * u * l], k);
            }
        }
    }
    if matches!(tool, Tool::Distance | Tool::Perimeter | Tool::Area) {
        let mut a = made_by(tool, s);
        a.points = pts.to_vec();
        let g = p.layout_no_wrap(measured(&a), crate::kit::font(12.), Color32::WHITE);
        let q = Rect::from_min_size(*v.last().unwrap() + vec2(12., 12.), g.size() + vec2(10., 4.));
        p.rect_filled(q, 1., Color32::from_black_alpha(180));
        p.galley(q.min + vec2(5., 2.), g, Color32::WHITE);
    }
}

fn finish_ink(tab: &mut Tab, s: &mut Shared, at: &PageAt, pts: Vec<Point>, now: f64) {
    let v = if pts.len() > 2 { papermoth_core::draw::thin_out(&pts, 0.35 / at.scale) } else { pts };
    let v = if v.len() == 1 { vec![v[0], v[0] + Vec2::new(0.1, 0.)] } else { v };
    let st = s.prefs.style(Tool::Pencil);
    // Strokes that follow quickly belong together, like the parts of a letter.
    if let Some((page, id, t)) = s.last_ink
        && page == at.id
        && now - t < 1.3
        && let Some(mut a) = tab.note(page, id)
        && a.color == Some(st.color)
        && a.width == st.width
    {
        a.ink.push(v);
        a.modified = None;
        tab.change_as("Pencil", page, id.num as u64 | 1 << 40, |d| d.set_annot(&a));
        s.last_ink = Some((page, id, now));
        return;
    }
    let mut a = made_by(Tool::Pencil, s);
    a.ink = vec![v];
    let id = tab.change("Pencil", at.id, |d| d.add_annot(at.id, &a));
    tab.sel = Sel::None;
    s.last_ink = Some((at.id, id, now));
}

/// Take out the parts of pencil lines near a point.
fn rub(tab: &mut Tab, at: &PageAt, q: Point, r: f64, more: bool) -> u32 {
    let notes = tab.notes(at.id);
    let mut n = 0;
    for a in notes.iter().filter(|a| a.kind == Kind::Ink && !a.locked && a.rect.inflate(r, r).contains(q)) {
        let mut out = vec![];
        let mut hit = false;
        for l in &a.ink {
            let mut cur: Vec<Point> = vec![];
            for w in l.windows(2) {
                // Look closely, as points can be far apart.
                let k = ((w[1] - w[0]).hypot() / (r * 0.5)).ceil().clamp(1., 400.) as usize;
                for i in 0..k {
                    let p = w[0].lerp(w[1], i as f64 / k as f64);
                    if (p - q).hypot() <= r {
                        hit = true;
                        if cur.len() > 1 {
                            out.push(std::mem::take(&mut cur));
                        }
                        cur.clear();
                    } else if i == 0 || cur.is_empty() || hit {
                        cur.push(p);
                    }
                }
            }
            if let Some(e) = l.last() {
                if (*e - q).hypot() <= r { hit = true } else { cur.push(*e) }
            }
            if cur.len() > 1 {
                out.push(cur);
            }
        }
        if hit {
            n += 1;
            let mut b = a.clone();
            b.ink = out;
            b.modified = None;
            tab.change_as("Erase", at.id, if more || n > 1 { 7 << 41 } else { 7 << 41 }, |d| {
                if b.ink.is_empty() { d.delete_annots(at.id, &[b.id]) } else { d.set_annot(&b) }
            });
        }
    }
    n
}

/// Turn the chosen words into a mark.
pub fn mark_words(tab: &mut Tab, s: &mut Shared, tool: Tool) {
    let Some((a, b)) = tab.sel.words() else { return };
    let mut parts = vec![];
    for i in a.0..=b.0 {
        let id = tab.page_id(i);
        let t = tab.text_now(&mut s.service, id).0;
        if let Some(r) = tab.sel.on_page(i, t.len()) {
            let q = t.quads(r.clone());
            if !q.is_empty() {
                parts.push((id, q, t.string(r, true)));
            }
        }
    }
    if parts.is_empty() {
        return;
    }
    let base = made_by(tool, s);
    let caret = (tool == Tool::Replace).then(|| made_by(Tool::Insert, s));
    let touch = Touch::Pages(parts.iter().map(|p| p.0).collect());
    let made = tab.change(s.tool_title_of(tool), touch, |d| {
        let mut last = None;
        for (page, quads, _) in &parts {
            let mut a = base.clone();
            a.quads = quads.clone();
            if let Some(c) = &caret {
                // The new words hang on a caret at the end of what is crossed out.
                let mut c = c.clone();
                let q = quads[quads.len() - 1];
                let h = (q[3] - q[0]).hypot();
                c.rect = kurbo::Rect::new(q[1].x - h * 0.3, q[1].y - h * 0.2, q[1].x + h * 0.3, q[1].y + h * 0.4);
                c.intent = "Replace".into();
                let cid = d.add_annot(*page, &c);
                a.reply_to = Some(cid);
                a.grouped = true;
                a.intent = "StrikeOutTextEdit".into();
                d.add_annot(*page, &a);
                last = Some((*page, cid));
            } else {
                let id = d.add_annot(*page, &a);
                last = Some((*page, id));
            }
        }
        last
    });
    tab.sel = Sel::None;
    if let Some((page, id)) = made {
        if tool == Tool::Replace {
            tab.open_popup(page, id, true);
            tab.sel = Sel::Notes { page, ids: vec![id] };
        }
    }
    s.tool_used();
}

/// The words inside a box, line by line: good for a column of a table.
pub fn boxed_words(t: &PageText, r: kurbo::Rect) -> String {
    let mut out = String::new();
    for l in &t.lines {
        let mut line = String::new();
        for i in l.chars.clone() {
            let c = &t.chars[i];
            if c.ch == '\n' {
                continue;
            }
            let m = l.at((c.a + c.b) / 2., (l.lo + l.hi) / 2.);
            if r.contains(m) {
                line.push(c.ch);
            }
        }
        let line = line.trim();
        if !line.is_empty() {
            out += line;
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

/// The chosen words as text.
pub fn chosen_words(tab: &mut Tab, s: &mut Shared, flow: bool) -> String {
    let Some((a, b)) = tab.sel.words() else { return String::new() };
    let mut out = String::new();
    for i in a.0..=b.0 {
        let id = tab.page_id(i);
        let t = tab.text_now(&mut s.service, id).0;
        if let Some(r) = tab.sel.on_page(i, t.len()) {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out += &t.string(r, flow);
        }
    }
    out.trim_end_matches('\n').to_string()
}

/// Copy a part of a page as a picture, sharp enough to print.
pub fn copy_part(tab: &Tab, s: &mut Shared, page: Id, r: kurbo::Rect) {
    let m = tab.doc.page_matrix(page);
    let b = m.transform_rect_bbox(r);
    let scale = (300f64 / 72.).min(6000. / b.width().max(1.)).min(6000. / b.height().max(1.));
    let (w, h) = ((b.width() * scale).round().max(1.) as u16, (b.height() * scale).round().max(1.) as u16);
    let paint = Paint { notes: !tab.hide_notes, layers: tab.layers.clone(), ..Default::default() };
    let t = s.service.painter.tile(&tab.doc, page, scale, b.x0 * scale, b.y0 * scale, w, h, &paint);
    s.clip = None;
    s.copied_picture(t.w, t.h, t.rgba, (b.width(), b.height()));
    s.say("Copied as a picture.", false);
}

/// The stamp that would be placed, faint under the pointer.
fn stamp_shadow(tab: &Tab, s: &mut Shared, pages: &[PageAt], h: Pos2, p: &egui::Painter) {
    let Some(at) = pages.iter().find(|a| a.rect.contains(h)) else { return };
    let (w, hh) = s.stamp_size();
    let turned = tab.doc.rotation(at.id) % 180 != 0;
    let (w, hh) = if turned { (hh, w) } else { (w, hh) };
    let r = Rect::from_center_size(h, vec2((w * at.scale) as f32, (hh * at.scale) as f32));
    p.rect_stroke(r, 3., Stroke::new(1.5, Color32::from_rgba_unmultiplied(180, 40, 40, 160)), StrokeKind::Inside);
    let g = p.layout_no_wrap(s.stamp_words(), crate::kit::strong((r.height() * 0.42).clamp(6., 60.)), Color32::from_rgba_unmultiplied(180, 40, 40, 150));
    let k = (r.width() * 0.86 / g.size().x.max(1.)).min(1.);
    let _ = k;
    if g.size().x < r.width() {
        p.galley(r.center() - g.size() / 2., g, Color32::RED);
    }
}

fn place_stamp(tab: &mut Tab, s: &mut Shared, at: &PageAt, from: Point, r: Option<kurbo::Rect>) {
    let turn = (tab.doc.rotation(at.id) as f64).rem_euclid(360.);
    let (w, h) = s.stamp_size();
    let (w, h) = if turn as i32 % 180 != 0 { (h, w) } else { (w, h) };
    let r = match r {
        // A drawn box sets the size but not the shape.
        Some(r) => {
            let k = (r.width() / w).min(r.height() / h);
            kurbo::Rect::from_center_size(r.center(), (w * k, h * k))
        }
        None => kurbo::Rect::from_center_size(from, (w, h)),
    };
    // Keep it on the page.
    let page = tab.doc.crop_box(at.id);
    let r = r + Vec2::new((page.x0 - r.x0).max(0.) + (page.x1 - r.x1).min(0.), (page.y0 - r.y0).max(0.) + (page.y1 - r.y1).min(0.));
    crate::stamps::place(tab, s, at.id, r, turn);
}

/// Double click: write in a text box, or open the note of a comment.
fn open_note(tab: &mut Tab, s: &mut Shared, at: &PageAt, a: &Annot) {
    if a.kind == Kind::Link {
        s.new_link = Some((at.id, a.id));
    } else if a.kind == Kind::Text && !a.locked {
        tab.popup = None;
        tab.act = Act::Edit(Box::new(Edit::note(at.index, a.clone(), false)));
    } else if a.kind == Kind::File {
        s.open_file = Some((at.id, a.id));
    } else if a.kind != Kind::Redact {
        tab.open_popup(at.id, a.id, true);
    }
}

fn follow_link(tab: &mut Tab, s: &mut Shared, h: Pos2) {
    let Some((page, id, from)) = s.pressed_link.take() else { return };
    if (h - from).length() < 5.
        && let Some(a) = tab.note(page, id)
        && let Some(t) = a.target
    {
        s.follow = Some(t);
    }
}

/// A field was clicked while reading.
fn press_field(tab: &mut Tab, s: &mut Shared, at: &PageAt, a: &Annot, h: Pos2) {
    let form = tab.form();
    let Some((i, wi)) = form.of.get(&a.id).copied() else { return };
    let f = &form.fields[i];
    tab.sel = Sel::None;
    if f.kind == FieldKind::Button {
        if let Some(t) = &a.target {
            s.follow = Some(t.clone());
        }
        return;
    }
    if f.kind == FieldKind::Sign {
        s.sign_field = Some((f.name.clone(), a.id));
        return;
    }
    if f.is(flag::READ_ONLY) {
        return;
    }
    let ok = allowed(tab);
    if !(ok.fill || ok.change || ok.comment) {
        s.say("This file does not allow filling in its form.", true);
        return;
    }
    match f.kind {
        FieldKind::Check | FieldKind::Radio => {
            let on = &f.widgets[wi].on;
            let now = f.text() == on;
            let v = if now {
                if f.kind == FieldKind::Radio && f.is(flag::NO_TOGGLE_OFF) {
                    return;
                }
                vec![]
            } else {
                vec![on.clone()]
            };
            tab.fill(i, v);
        }
        FieldKind::Combo if !f.is(flag::EDIT) => s.choose = Some((at.index, i, a.id, h)),
        FieldKind::List => {
            // The line that was clicked, as the list is drawn.
            let d = tab.doc.dress(a.id, f);
            let size = if d.size > 0. { d.size } else { 12. };
            let lead = size * 1.16;
            let edge = if d.border.is_some() { d.width * if matches!(d.style, 'B' | 'I') { 2. } else { 1. } } else { 0. };
            let (m, _, bh) = papermoth_core::annots::turned_box(a.rect, d.turn as f64);
            let q = m.inverse() * at.back(h);
            let rows = ((bh - 2. * edge) / lead).floor().max(1.) as usize;
            let top = f.options.iter().position(|o| f.value.contains(&o.0)).unwrap_or(0);
            let first = if top >= rows { top + 1 - rows } else { 0 };
            let k = first + ((bh - edge - q.y) / lead).max(0.) as usize;
            if let Some(o) = f.options.get(k) {
                let mut v = f.value.clone();
                let more = s.ctx.input(|i| i.modifiers.command || i.modifiers.shift);
                if f.is(flag::MULTI_SELECT) && more {
                    if v.contains(&o.0) { v.retain(|x| *x != o.0) } else { v.push(o.0.clone()) }
                } else {
                    v = vec![o.0.clone()];
                }
                tab.fill(i, v);
            }
        }
        _ => {
            write_field(tab, at.index, a.id, Some(at.back(h)));
        }
    }
}

/// Start writing in a text field.
pub fn write_field(tab: &mut Tab, page: usize, widget: Id, _: Option<Point>) -> bool {
    let form = tab.form();
    let Some((i, wi)) = form.of.get(&widget).copied() else { return false };
    let f = &form.fields[i];
    if !matches!(f.kind, FieldKind::Text | FieldKind::Combo) || f.is(flag::READ_ONLY) {
        return false;
    }
    let w = &f.widgets[wi];
    let words = if f.kind == FieldKind::Combo { f.shown() } else { f.text().to_string() };
    let l = tab.doc.place_in(f, w, &words);
    let mut e = Edit::new(page, w.page, What::Field(f.name.clone(), widget), &words);
    (e.m, e.width, e.height, e.size) = (l.m, l.width, l.height, l.size);
    (e.align, e.multi, e.cells, e.font, e.color) = (l.align, l.multi, l.cells, l.font, l.dress.color);
    e.max = f.max_len;
    e.secret = f.is(flag::PASSWORD);
    e.spacing = if l.multi { 1.16 } else { 1.2 };
    e.paper = Some(l.dress.paper.unwrap_or([1.; 3]));
    e.pad = 1.5;
    tab.act = Act::Edit(Box::new(e));
    true
}

/// Go on writing, and put the words into the document at the end.
fn writing(ui: &mut Ui, tab: &mut Tab, s: &mut Shared, pages: &[PageAt], p: &egui::Painter, pressed: bool) {
    let Act::Edit(mut e) = std::mem::take(&mut tab.act) else { return };
    let Some(at) = pages.iter().find(|a| a.id == e.page_id).copied() else {
        // Scrolled out of sight: keep the words.
        tab.act = Act::Edit(e);
        return;
    };
    let out = edit_box::show(ui, s, &mut e, &at, p);
    // Escape is done, too: what was written stays, and Undo takes it back.
    let mut end = matches!(out, Out::Done | Out::Next | Out::Back | Out::Cancel);
    if pressed && e.hold.is_none() {
        let r = at.out_rect(e.m.transform_rect_bbox(kurbo::Rect::new(-e.pad, -e.pad, e.width + e.pad, e.height + e.pad))).expand(3.);
        end |= ui.input(|i| i.pointer.interact_pos()).is_some_and(|h| {
            // A picture in the middle of the words is not one of them.
            !r.contains(h) || matches!(e.what, What::Text(_)) && crate::content_edit::on_picture(tab, s, &at, h)
        });
    }
    // A single key press can be refused, such as a letter in a number.
    if out == Out::Changed
        && let What::Field(name, _) = &e.what
    {
        let form = tab.form();
        if let Some(f) = form.find(name).map(|i| &form.fields[i]) {
            match papermoth_core::script_calc::accept(&f.scripts.key, "", &e.w.text) {
                Err(why) if !why.is_empty() => {
                    e.w.text = e.was_ok.clone();
                    e.w.caret = e.w.caret.min(e.w.text.len());
                    while !e.w.text.is_char_boundary(e.w.caret) {
                        e.w.caret -= 1;
                    }
                    e.w.anchor = e.w.caret;
                    e.refuse = Some((why, ui.input(|i| i.time)));
                }
                _ => e.was_ok = e.w.text.clone(),
            }
        }
    }
    if !end {
        tab.act = Act::Edit(e);
        return;
    }
    let step = match out {
        Out::Next => 1,
        Out::Back => -1,
        _ => 0,
    };
    if let What::Field(_, w) = &e.what {
        tab.last_field = Some(*w);
    }
    // Escape leaves the text box chosen, and so does choosing more with Shift, as it is then one of them.
    let more = pressed && out != Out::Cancel && ui.input(|i| i.modifiers.shift || i.modifiers.command);
    let box_ = match &e.what {
        What::Text(t) if out == Out::Cancel || more => Some(t.block.m.transform_rect_bbox(t.block.area())),
        _ => None,
    };
    if let Err(e) = commit(tab, s, e, &at) {
        match e.refuse {
            // Words that the field does not take go back to what they were.
            Some((why, _)) if out == Out::Cancel => s.say(&why, true),
            _ => tab.act = Act::Edit(e),
        }
        return;
    }
    if let Some(r) = box_ {
        crate::content_edit::choose_text(tab, s, at.id, r);
    }
    if step != 0 {
        s.next_field = Some(step);
    }
}

/// Put the words that were written into the document.
pub fn commit(tab: &mut Tab, s: &mut Shared, mut e: Box<Edit>, at: &PageAt) -> Result<(), Box<Edit>> {
    let same = e.w.text == e.was;
    match &mut e.what {
        What::Note(a, new) => {
            let mut a = (**a).clone();
            if e.w.text.trim().is_empty() {
                if !*new {
                    tab.change("Delete Text Box", at.id, |d| d.delete_annots(at.id, &[a.id]));
                }
                return Ok(());
            }
            if same && !*new && e.before.is_empty() {
                return Ok(());
            }
            a.contents = e.w.text.clone();
            // The box as it has grown.
            let pad = e.pad;
            let b = e.m.transform_rect_bbox(kurbo::Rect::new(-pad, -pad, e.width + pad, e.height + pad));
            if a.callout.is_empty() {
                a.rect = b;
            } else {
                a.text_box = Some(b);
                bend(&mut a);
            }
            a.modified = None;
            let id = if *new {
                let id = tab.change(s.tool_title(), at.id, |d| d.add_annot(at.id, &a));
                s.tool_used();
                id
            } else {
                tab.change("Change Text", at.id, |d| d.set_annot(&a));
                a.id
            };
            tab.sel = if s.tool == Tool::Typewriter { Sel::None } else { Sel::Notes { page: at.id, ids: vec![id] } };
        }
        What::Field(name, _) => {
            if same {
                return Ok(());
            }
            let form = tab.form();
            let Some(i) = form.find(name) else { return Ok(()) };
            let f = &form.fields[i];
            match papermoth_core::script_calc::accept(&f.scripts.format, &f.scripts.check, &e.w.text) {
                Ok(v) => {
                    // The words of a list stand for a value.
                    let v = f.options.iter().find(|o| o.1 == v).map_or(v, |o| o.0.clone());
                    tab.fill(i, if v.is_empty() { vec![] } else { vec![v] });
                }
                Err(why) => {
                    e.refuse = Some((why, s.ctx.input(|i| i.time)));
                    e.fresh = true;
                    return Err(e);
                }
            }
        }
        What::Text(_) => {
            crate::content_edit::commit_text(tab, s, &mut e, at);
            return Ok(());
        }
    }
    edit_box::leave_ghost(tab, &e, at);
    Ok(())
}

/// Finish whatever is going on, before saving or switching to something else.
pub fn finish(tab: &mut Tab, s: &mut Shared) {
    if let Act::Edit(e) = std::mem::take(&mut tab.act) {
        let i = e.page;
        let id = e.page_id;
        let at = tab.views[tab.focus.min(tab.views.len() - 1)].at(i).copied().unwrap_or(PageAt { index: i, id, rect: Rect::NOTHING, m: tab.doc.page_matrix(id), scale: 1. });
        let _ = commit(tab, s, e, &at);
    }
}

/// Go to the field before or after the one just written in.
pub fn next_field(tab: &mut Tab, from: Id, by: i32) {
    let form = tab.form();
    let ids = tab.doc.page_ids();
    let at = tab.page();
    let mut all: Vec<(usize, Id)> = vec![];
    for (i, p) in ids.iter().enumerate() {
        // Looking at every page of a big file would take too long; near ones will do.
        if i + 6 < at || i > at + 6 {
            continue;
        }
        for w in tab.doc.annot_ids(*p) {
            if form.of.get(&w).is_some_and(|(f, _)| {
                let f = &form.fields[*f];
                matches!(f.kind, FieldKind::Text | FieldKind::Combo) && !f.is(flag::READ_ONLY)
            }) {
                all.push((i, w));
            }
        }
    }
    let Some(k) = all.iter().position(|a| a.1 == from) else { return };
    let n = all.len() as i32;
    let (page, w) = all[((k as i32 + by).rem_euclid(n)) as usize];
    if let Some((f, wi)) = form.of.get(&w) {
        let r = form.fields[*f].widgets[*wi].rect;
        let m = tab.doc.page_matrix(ids[page]);
        tab.view().reveal(page, m.transform_rect_bbox(r));
    }
    if write_field(tab, page, w, None)
        && let Act::Edit(e) = &mut tab.act
    {
        e.w.select_all();
    }
}

/// Whether the arrow keys move what is chosen.
pub fn steers(tab: &Tab) -> bool {
    matches!(tab.sel, Sel::Notes { .. } | Sel::Fields { .. } | Sel::Items { .. })
}

/// Shift with the arrows takes in more or fewer words: by letters, whole words or lines.
pub fn stretch(ctx: &egui::Context, tab: &mut Tab, s: &mut Shared) {
    let Sel::Words { a, b } = tab.sel else { return };
    let shift = egui::Modifiers::SHIFT;
    let whole = shift | if ctx.os().is_mac() { egui::Modifiers::ALT } else { egui::Modifiers::COMMAND };
    let mut todo = vec![];
    ctx.input_mut(|i| {
        for k in [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown, Key::Home, Key::End] {
            for (m, words) in [(whole, true), (shift, false)] {
                for _ in 0..i.count_and_consume_key(m, k) {
                    todo.push((k, words));
                }
            }
        }
    });
    if todo.is_empty() {
        return;
    }
    let ids = tab.doc.page_ids();
    let mut at = b;
    for (k, words) in todo {
        let (t, _) = tab.text_now(&mut s.service, ids[at.0]);
        let n = t.len();
        let i = at.1.min(n);
        let rtl = n > 0 && t.chars[i.min(n - 1)].rtl;
        let ahead = match k {
            Key::ArrowLeft => rtl,
            Key::ArrowRight => !rtl,
            Key::ArrowDown | Key::End => true,
            _ => false,
        };
        // From one page to the next, and back.
        let sideways = !matches!(k, Key::Home | Key::End);
        if sideways && ahead && i >= n {
            if at.0 + 1 < ids.len() {
                at = (at.0 + 1, 0);
            }
            continue;
        }
        if sideways && !ahead && i == 0 {
            if at.0 > 0 {
                at = (at.0 - 1, tab.text_now(&mut s.service, ids[at.0 - 1]).0.len());
            }
            continue;
        }
        at.1 = match k {
            Key::ArrowLeft | Key::ArrowRight => {
                let mut i = i;
                loop {
                    let c = if ahead { i } else { i - 1 };
                    let r = if words { t.word_at(c) } else { c..c + 1 };
                    i = if ahead { r.end } else { r.start };
                    let ch = t.chars[r.start].ch;
                    let enough = if words { ch.is_alphanumeric() } else { ch != '\n' };
                    if enough || i == 0 || i >= n {
                        break i;
                    }
                }
            }
            Key::ArrowUp | Key::ArrowDown => {
                let l = t.line_of(i);
                if ahead && l + 1 >= t.lines.len() {
                    n
                } else if !ahead && l == 0 {
                    0
                } else {
                    t.caret(i).map_or(i, |c| t.place_in(if ahead { l + 1 } else { l - 1 }, c[0]))
                }
            }
            _ => {
                let r = t.line_at(i);
                let end = r.end > r.start && t.chars[r.end - 1].ch == '\n';
                if ahead { r.end - end as usize } else { r.start }
            }
        };
    }
    if at == b {
        return;
    }
    tab.sel = Sel::Words { a, b: at };
    if let Some(c) = tab.text_now(&mut s.service, ids[at.0]).0.caret(at.1) {
        let m = tab.doc.page_matrix(ids[at.0]);
        tab.view().reveal(at.0, kurbo::Rect::from_points(m * c[0], m * c[1]));
    }
    ctx.request_repaint();
}

/// Keys that act on what is chosen on the page.
fn keys(ui: &Ui, tab: &mut Tab, s: &mut Shared, which: usize) {
    if ui.ctx().egui_wants_keyboard_input() || s.modal {
        return;
    }
    let (enter, shift_key) = ui.input(|i| (i.key_pressed(Key::Enter), i.modifiers.shift));
    if enter {
        match (&mut tab.act, &tab.sel) {
            (Act::Points { tool, page, pts, .. }, _) => {
                let (t, pg, mut v) = (*tool, *page, std::mem::take(pts));
                v.pop();
                tab.act = Act::Idle;
                if let Some(at) = tab.views[which].at(pg).copied() {
                    finish_points(tab, s, &at, t, v);
                }
            }
            (_, Sel::Box { tool: Tool::Crop, .. }) => s.cmds.push(Cmd::CropPages),
            (_, Sel::Notes { page, ids }) if ids.len() == 1 => {
                let (page, id) = (*page, ids[0]);
                if let (Some(a), Some(at)) = (tab.note(page, id), tab.views[which].seen.iter().find(|a| a.id == page).copied()) {
                    open_note(tab, s, &at, &a);
                }
            }
            (_, Sel::Items { page, ids, words }) if ids.is_empty() && words.len() == 1 => {
                let page = *page;
                if let Some(at) = tab.views[which].seen.iter().find(|a| a.id == page).copied() {
                    crate::content_edit::open_chosen(tab, s, &at);
                }
            }
            _ => {}
        }
    }
    if steers(tab) {
        let step = if shift_key { 10. } else { 1. };
        let mut d = Vec2::ZERO;
        ui.input_mut(|i| {
            for (k, v) in [
                (Key::ArrowLeft, Vec2::new(-1., 0.)),
                (Key::ArrowRight, Vec2::new(1., 0.)),
                (Key::ArrowUp, Vec2::new(0., -1.)),
                (Key::ArrowDown, Vec2::new(0., 1.)),
            ] {
                for m in [egui::Modifiers::NONE, egui::Modifiers::SHIFT] {
                    while i.consume_key(m, k) {
                        d += v * step;
                    }
                }
            }
        });
        if d != Vec2::ZERO
            && let Sel::Items { page, .. } = tab.sel.clone()
        {
            let (w, h) = tab.doc.page_size(page);
            let m = (turned(tab.views[which].turn, w, h) * tab.doc.page_matrix(page)).inverse();
            let v = (m * Point::new(d.x, d.y)) - (m * Point::ZERO);
            crate::content_edit::nudge(tab, s, v);
        } else if d != Vec2::ZERO
            && let Sel::Notes { page, ids } | Sel::Fields { page, ids } = tab.sel.clone()
        {
            // As seen, so that right is right on a turned page too.
            let (w, h) = tab.doc.page_size(page);
            let m = (turned(tab.views[which].turn, w, h) * tab.doc.page_matrix(page)).inverse();
            let v = (m * Point::new(d.x, d.y)) - (m * Point::ZERO);
            let merge = ids.iter().fold(3u64 << 42, |a, i| a ^ i.num as u64);
            tab.change_as("Move", page, merge, |doc| {
                for i in &ids {
                    doc.shift_annot(page, *i, v);
                }
            });
        }
    }
}

/// What a right click was aimed at.
#[derive(Clone, Debug, PartialEq)]
pub enum Aim {
    Page(usize),
    Words(usize),
    Note(Id, Id),
    Field(Id, Id),
}

fn aim_menu(ui: &Ui, tab: &mut Tab, s: &mut Shared, pages: &[PageAt], h: Pos2) {
    let _ = ui;
    let Some(at) = pages.iter().find(|a| a.rect.contains(h)).copied() else {
        s.aim = Some(Aim::Page(tab.page()));
        return;
    };
    s.aim_at = at.back(h);
    s.aim = Some(match over_at(tab, s, pages, h) {
        Some((_, Over::Note(a))) if a.kind == Kind::Widget => {
            match &mut tab.sel {
                // The one pointed at is what the others are lined up with.
                Sel::Fields { ids, .. } if ids.contains(&a.id) => {
                    ids.retain(|i| *i != a.id);
                    ids.push(a.id);
                }
                sel if s.tool == Tool::EditForm => *sel = Sel::Fields { page: at.id, ids: vec![a.id] },
                _ => {}
            }
            Aim::Field(at.id, a.id)
        }
        Some((_, Over::Note(a) )) => {
            if !matches!(&tab.sel, Sel::Notes { ids, .. } if ids.contains(&a.id)) {
                tab.sel = Sel::Notes { page: at.id, ids: vec![a.id] };
            }
            Aim::Note(at.id, a.id)
        }
        _ => {
            if matches!(tab.sel, Sel::Words { .. }) { Aim::Words(at.index) } else { Aim::Page(at.index) }
        }
    });
}
