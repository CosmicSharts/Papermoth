//! Buttons, menu lines and fields in the old style.

use crate::app::Shared;
use crate::command::{Cmd, M, show_key};
use crate::state::{can, is_on};
use crate::tab::Tab;
use crate::theme::{bold, shade, vline};
use egui::{Align2, Color32, FontId, Rangef, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

pub const TOOL: Vec2 = Vec2::new(25., 24.);

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn strong(size: f32) -> FontId {
    FontId::new(size, bold())
}

/// The frame of a button by state.
fn face(ui: &Ui, s: &Shared, r: Rect, resp: &Response, on: bool, enabled: bool) {
    let p = ui.painter();
    let l = &s.look;
    let down = resp.is_pointer_button_down_on() && resp.hovered();
    let (fill, edge) = if !enabled {
        return;
    } else if on || down {
        (l.on, l.on_edge)
    } else if resp.hovered() || resp.has_focus() {
        (l.hot, l.hot_edge)
    } else {
        return;
    };
    if l.flat {
        // The icon itself takes the color.
        if !on || resp.hovered() {
            p.rect_filled(r, 4., l.hot.0);
        }
        if resp.has_focus() {
            p.rect_stroke(r, 4., Stroke::new(1., l.accent), StrokeKind::Inside);
        }
        return;
    }
    shade(p, r.shrink(1.), fill);
    p.rect_stroke(r, 2., Stroke::new(1., edge), StrokeKind::Inside);
}

/// Draw the icon of a button.
fn icon_of(ui: &Ui, s: &Shared, icon: &str, r: Rect, on: bool, alpha: f32) {
    if s.look.flat && on {
        s.icons.paint_in(ui.painter(), icon, r, s.look.accent.gamma_multiply(alpha));
    } else {
        s.icons.paint(ui.painter(), icon, r, alpha);
    }
}

/// A line of words that is ready to be drawn, whoever has set it.
pub struct Piece {
    set: Set,
    pub size: Vec2,
    /// From the top to the line the letters stand on.
    pub base: f32,
    color: Color32,
}
enum Set {
    Galley(std::sync::Arc<egui::Galley>),
    Picture(egui::TextureId),
}
impl Piece {
    pub fn galley(g: std::sync::Arc<egui::Galley>, color: Color32) -> Self {
        let base = g.rows.first().and_then(|r| r.row.glyphs.first().map(|l| r.pos.y + l.pos.y)).unwrap_or(g.size().y * 0.8);
        Self { size: g.size(), base, set: Set::Galley(g), color }
    }
    pub fn picture(id: egui::TextureId, size: Vec2, base: f32) -> Self {
        Self { set: Set::Picture(id), size, base, color: Color32::WHITE }
    }
    /// Draw it from its top left corner on.
    pub fn draw(&self, p: &egui::Painter, at: egui::Pos2) {
        match &self.set {
            Set::Galley(g) => {
                p.galley(at, g.clone(), self.color);
            }
            Set::Picture(id) => {
                p.image(*id, Rect::from_min_size(at, self.size), Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
            }
        }
    }
    /// Draw it standing on a line, so that words of different sizes stand level.
    pub fn stand(&self, p: &egui::Painter, x: f32, y: f32) {
        self.draw(p, pos2(x, y - self.base));
    }
    /// Draw it in the middle of a height.
    pub fn middle(&self, p: &egui::Painter, x: f32, y: f32) {
        self.draw(p, pos2(x, y - self.size.y / 2.));
    }
}

/// A list that drops down, with a small arrow.
pub fn combo<'a>(id: impl egui::AsIdSalt) -> egui::ComboBox<'a> {
    egui::ComboBox::from_id_salt(id).icon(|ui, r, v, _| arrow_down(ui, r.center(), v.fg_stroke.color))
}
/// A list that drops down for names that people gave, which may be in any script. Answers with the
/// line that was clicked.
pub fn choose(ui: &mut Ui, s: &Shared, name: &str, width: f32, shown: &str, list: &[String], at: Option<usize>) -> Option<usize> {
    let r = ui.allocate_response(vec2(width, ui.spacing().interact_size.y), Sense::click());
    r.widget_info(|| {
        let mut i = egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), name);
        i.current_text_value = Some(shown.into());
        i
    });
    let v = *ui.style().interact(&r);
    let (p, c) = (ui.painter().clone(), r.rect.center().y);
    p.rect(r.rect.expand(v.expansion), v.corner_radius, v.weak_bg_fill, v.bg_stroke, StrokeKind::Inside);
    s.piece(&p, shown, false, 12.5, width - 32., v.text_color()).middle(&p, r.rect.min.x + 9., c);
    arrow_down(ui, pos2(r.rect.max.x - 12., c), v.fg_stroke.color);
    let mut out = None;
    if list.is_empty() {
        return out;
    }
    egui::Popup::menu(&r).width(width).show(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        egui::ScrollArea::vertical().max_height(300.).show(ui, |ui| {
            for (i, n) in list.iter().enumerate() {
                let (q, l) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::click());
                told(&l, egui::Role::MenuItem, n, at == Some(i));
                let p = ui.painter().clone();
                if at == Some(i) {
                    p.rect_filled(q, 0., s.look.pick);
                }
                if l.hovered() {
                    shade(&p, q.shrink(1.), s.look.on);
                    p.rect_stroke(q, 1., Stroke::new(1., s.look.on_edge), StrokeKind::Inside);
                }
                s.piece(&p, n, false, 12.5, q.width() - 16., s.look.text).middle(&p, q.min.x + 8., q.center().y);
                if l.clicked() {
                    out = Some(i);
                    ui.close();
                }
            }
        });
    });
    out
}
/// A round button with a name that someone gave, in any script. True when it was clicked.
pub fn radio(ui: &mut Ui, s: &Shared, on: bool, name: &str, width: f32) -> bool {
    if !crate::words::needs_us(name) {
        let g = cut(ui.painter(), name, font(12.5), width, s.look.text);
        return ui.radio(on, g).clicked();
    }
    let a = ui.radio(on, "").accessible_name(name).clicked();
    let g = s.piece(ui.painter(), name, false, 12.5, width, s.look.text);
    let (q, b) = ui.allocate_exact_size(vec2(g.size.x, 21.), Sense::click());
    told(&b, egui::Role::RadioButton, name, on);
    g.middle(ui.painter(), q.min.x, q.center().y);
    a || b.clicked()
}
/// A tip with words that people gave, in any script.
pub fn tip(r: Response, s: &Shared, t: &str) -> Response {
    if !crate::words::needs_us(t) {
        return r.on_hover_text(t);
    }
    if !r.hovered() && !r.is_tooltip_open() {
        return r;
    }
    r.on_hover_ui(|ui| s.say_wrapped(ui, t, 320., s.look.text))
}
/// A slider whose rail can be seen.
pub fn slider(ui: &mut Ui, w: egui::Slider) -> Response {
    let rail = ui.painter().add(egui::Shape::Noop);
    let r = ui.add(w);
    let (long, high) = (ui.spacing().slider_width, ui.spacing().slider_rail_height);
    let q = Rect::from_min_size(pos2(r.rect.min.x, r.rect.center().y - high / 2.), vec2(long, high));
    let edge = ui.visuals().widgets.inactive.bg_stroke.color;
    ui.painter().set(rail, egui::Shape::rect_filled(q.expand(1.), 2., edge));
    r
}

pub fn arrow_down(ui: &Ui, c: egui::Pos2, color: Color32) {
    ui.painter().add(egui::Shape::convex_polygon(
        vec![c + vec2(-3., -1.5), c + vec2(3., -1.5), c + vec2(0., 2.)],
        color,
        Stroke::NONE,
    ));
}

/// Say what something drawn by hand is, for people who hear the window instead of seeing it.
pub fn told(r: &Response, what: egui::Role, name: &str, on: bool) {
    r.widget_info(|| egui::WidgetInfo::selected(what, true, on, name));
}

/// A small button with an icon, as on a toolbar.
pub fn icon_button(ui: &mut Ui, s: &Shared, icon: &str, size: Vec2, on: bool, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let r = ui.allocate_response(size, sense);
    // Its name comes from the tip that is added later.
    r.widget_info(|| if on { egui::WidgetInfo::selected(egui::Role::Button, enabled, true, "") } else { egui::WidgetInfo::labeled(egui::Role::Button, enabled, "") });
    if ui.is_rect_visible(r.rect) {
        face(ui, s, r.rect, &r, on, enabled);
        let i = Rect::from_center_size(r.rect.center(), vec2(20., 20.));
        icon_of(ui, s, icon, i, on, if enabled { 1. } else { 0.32 });
    }
    r
}

/// An icon with words, and an arrow when it opens a menu.
pub fn label_button(ui: &mut Ui, s: &Shared, icon: &str, label: &str, height: f32, on: bool, enabled: bool, arrow: bool) -> Response {
    let color = if !enabled { s.look.weak } else if on && s.look.flat { s.look.accent } else { s.look.text };
    let g = ui.painter().layout_no_wrap(label.into(), font(12.5), color);
    let ico = if icon.is_empty() { 0. } else { 23. };
    let w = 5. + ico + g.size().x + if arrow { 14. } else { 0. } + 6.;
    let r = ui.allocate_response(vec2(w, height), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, label));
    if ui.is_rect_visible(r.rect) {
        face(ui, s, r.rect, &r, on, enabled);
        let c = r.rect.center().y;
        let x = r.rect.min.x + 5.;
        if !icon.is_empty() {
            let i = Rect::from_min_size(pos2(x, c - 10.), vec2(20., 20.));
            icon_of(ui, s, icon, i, on, if enabled { 1. } else { 0.35 });
        }
        let end = x + ico + g.size().x;
        ui.painter().galley(pos2(x + ico, c - g.size().y / 2.), g, color);
        if arrow {
            arrow_down(ui, pos2(end + 9., c), color);
        }
    }
    r
}

/// Name, key and hint of a command under the pointer. A button without words is called like its command.
pub fn hint(r: Response, s: &Shared, c: Cmd) -> Response {
    let (title, _, _, tip) = c.info();
    let title = title.trim_end_matches('…');
    r.ctx.accesskit_node_builder(r.id, |n| {
        if n.label().is_none_or(str::is_empty) {
            n.set_label(title);
        }
    });
    if !r.hovered() && !r.is_tooltip_open() {
        return r;
    }
    let key = show_key(&s.prefs.key(c));
    r.on_hover_ui(|ui| {
        ui.set_max_width(260.);
        ui.spacing_mut().item_spacing.y = 2.;
        let t = if key.is_empty() { title.to_string() } else { format!("{title}  ({key})") };
        ui.label(egui::RichText::new(t).font(strong(12.)));
        if !tip.is_empty() && tip != title {
            ui.label(egui::RichText::new(tip).size(11.5));
        }
    })
}

/// The button of a command.
pub fn command(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>, c: Cmd) -> Response {
    let (on, ok) = (is_on(tab, s, c), can(tab, s, c));
    let r = icon_button(ui, s, c.icon(), TOOL, on, ok);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ok, on, c.title().trim_end_matches('…')));
    // A small lock shows that the tool stays.
    if on && s.lock && matches!(c, Cmd::Tool(_)) {
        let q = r.rect.right_bottom() + vec2(-7., -7.);
        ui.painter().rect_filled(Rect::from_center_size(q, vec2(6., 5.)), 1., s.look.accent);
        ui.painter().circle_stroke(q - vec2(0., 3.), 2., Stroke::new(1.2, s.look.accent));
    }
    let r = hint(r, s, c);
    if r.clicked() {
        s.cmds.push(c);
    }
    if r.double_clicked() && matches!(c, Cmd::Tool(_)) {
        s.lock = true;
    }
    r
}

pub fn sep(ui: &mut Ui, s: &Shared, h: f32) {
    let r = ui.allocate_response(vec2(7., h), Sense::hover()).rect;
    let x = r.center().x.floor();
    let y = Rangef::new(r.min.y + 3., r.max.y - 3.);
    vline(ui.painter(), x, y, s.look.edge.gamma_multiply(0.7));
    vline(ui.painter(), x + 1., y, s.look.shine);
}

/// Dots to hold a group of buttons by.
pub fn grip(ui: &mut Ui, s: &Shared, h: f32) -> Response {
    let r = ui.allocate_response(vec2(8., h), Sense::click_and_drag());
    let x = r.rect.min.x + 3.;
    let mut y = r.rect.min.y + 5.;
    while y < r.rect.max.y - 4. {
        ui.painter().rect_filled(Rect::from_min_size(pos2(x + 1., y + 1.), vec2(1.5, 1.5)), 0., s.look.shine);
        ui.painter().rect_filled(Rect::from_min_size(pos2(x, y), vec2(1.5, 1.5)), 0., s.look.edge);
        y += 4.;
    }
    r
}

/// A push button of the usual size.
pub fn push(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(text).min_size(vec2(78., 23.)))
}
pub fn push_if(ui: &mut Ui, on: bool, text: &str) -> Response {
    ui.add_enabled(on, egui::Button::new(text).min_size(vec2(78., 23.)))
}

/// One line of a menu.
pub struct Line<'a> {
    pub icon: &'a str,
    pub title: &'a str,
    pub key: &'a str,
    pub on: bool,
    pub enabled: bool,
    pub sub: bool,
}

pub fn menu_line(ui: &mut Ui, s: &Shared, l: &Line) -> Response {
    let color = if l.enabled { s.look.text } else { s.look.weak.gamma_multiply(0.8) };
    let p = ui.painter().clone();
    let g = s.piece(&p, l.title, false, 12.5, 700., color);
    let k = p.layout_no_wrap(l.key.into(), font(12.), if l.enabled { s.look.weak } else { s.look.weak.gamma_multiply(0.7) });
    let w = 30. + g.size.x + if l.key.is_empty() { 0. } else { 26. + k.size().x } + if l.sub { 22. } else { 14. };
    let r = ui.allocate_response(vec2(w, 22.), if l.enabled { Sense::click() } else { Sense::hover() });
    let q = r.rect;
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::MenuItem, l.enabled, l.on, l.title));
    if !ui.is_rect_visible(q) {
        return r;
    }
    // The strip behind the icons.
    p.rect_filled(Rect::from_min_max(q.min, pos2(q.min.x + 25., q.max.y)), 0., s.look.strip.gamma_multiply(0.6));
    if l.enabled && (r.hovered() || r.has_focus()) {
        shade(&p, q.shrink(1.), s.look.on);
        p.rect_stroke(q, 1., Stroke::new(1., s.look.on_edge), StrokeKind::Inside);
    }
    let c = q.center().y;
    let i = Rect::from_min_size(pos2(q.min.x + 2.5, c - 10.), vec2(20., 20.));
    if l.on {
        p.rect(i.shrink(0.5), 1., s.look.on.1, Stroke::new(1., s.look.on_edge), StrokeKind::Inside);
    }
    if !l.icon.is_empty() && s.icons.has(l.icon) {
        s.icons.paint(&p, l.icon, i.shrink(1.5), if l.enabled { 1. } else { 0.32 });
    } else if l.on {
        let m = i.center();
        p.add(egui::Shape::line(vec![m + vec2(-4., 0.), m + vec2(-1., 3.5), m + vec2(4.5, -4.)], Stroke::new(1.8, s.look.text)));
    }
    g.middle(&p, q.min.x + 31., c);
    let kx = q.max.x - 12. - k.size().x;
    p.galley(pos2(kx, c - k.size().y / 2.), k, color);
    if l.sub {
        let m = pos2(q.max.x - 9., c);
        p.add(egui::Shape::convex_polygon(vec![m + vec2(-2., -3.5), m + vec2(-2., 3.5), m + vec2(2., 0.)], color, Stroke::NONE));
    }
    r
}

pub fn menu_sep(ui: &mut Ui, s: &Shared) {
    let r = ui.allocate_response(vec2(20., 5.), Sense::hover()).rect;
    ui.painter().rect_filled(Rect::from_min_max(r.min, pos2(r.min.x + 25., r.max.y)), 0., s.look.strip.gamma_multiply(0.6));
    crate::theme::hline(ui.painter(), Rangef::new(r.min.x + 29., r.max.x - 2.), r.center().y.floor(), s.look.edge.gamma_multiply(0.6));
}

/// A line for a command; true when it was chosen.
/// The words of a command in a menu.
pub fn title_of(tab: Option<&Tab>, c: Cmd) -> String {
    match c {
        Cmd::ZoomTo(z) => format!("{z}%"),
        Cmd::Undo => tab.and_then(|t| t.undo.last()).map_or("Undo".into(), |u| format!("Undo {}", u.name)),
        Cmd::Redo => tab.and_then(|t| t.redo.last()).map_or("Redo".into(), |u| format!("Redo {}", u.name)),
        c => c.title().to_string(),
    }
}

pub fn menu_command(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>, c: Cmd) -> bool {
    named_command(ui, s, tab, c, &title_of(tab, c))
}

fn named_command(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>, c: Cmd, title: &str) -> bool {
    let (on, ok) = (is_on(tab, s, c), can(tab, s, c));
    let key = show_key(&s.prefs.key(c));
    let r = menu_line(ui, s, &Line { icon: c.icon(), title, key: &key, on, enabled: ok, sub: false });
    let r = if c.info().3.is_empty() { r } else { r.on_hover_text(c.info().3) };
    if r.clicked() {
        s.cmds.push(c);
        ui.close();
        return true;
    }
    false
}

pub fn menu(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>, items: &[M]) {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    for m in items {
        match m {
            M::C(c) => {
                menu_command(ui, s, tab, *c);
            }
            M::Named(t, c) => {
                named_command(ui, s, tab, *c, t);
            }
            M::Sep => menu_sep(ui, s),
            M::Sub(t, v) => {
                let icon = match v.first() {
                    Some(M::C(c)) if !matches!(*t, "Zoom" | "Go To" | "Page Display" | "Toolbars" | "Navigation Panels") => c.icon(),
                    _ => "",
                };
                let r = menu_line(ui, s, &Line { icon, title: t, key: "", on: false, enabled: true, sub: true });
                egui::containers::menu::SubMenu::new().show(ui, &r, |ui| menu(ui, s, tab, v));
            }
            M::Recents => {
                let v: Vec<String> = s.prefs.recent.iter().take(20).map(|r| crate::platform::file_name(&r.path)).collect();
                if v.is_empty() {
                    menu_line(ui, s, &Line { icon: "", title: "No files yet", key: "", on: false, enabled: false, sub: false });
                }
                for (i, n) in v.iter().enumerate() {
                    let tip = s.prefs.recent[i].path.display().to_string();
                    let r = menu_line(ui, s, &Line { icon: "pdf", title: n, key: "", on: false, enabled: true, sub: false });
                    if self::tip(r, s, &tip).clicked() {
                        s.cmds.push(Cmd::Recent(i as u8));
                        ui.close();
                    }
                }
                if !v.is_empty() {
                    menu_sep(ui, s);
                    menu_command(ui, s, tab, Cmd::ClearRecent);
                }
            }
            M::Tabs => {
                for (i, n) in s.tab_names.clone().iter().enumerate() {
                    let r = menu_line(ui, s, &Line { icon: "", title: n, key: "", on: i == s.tab_now, enabled: true, sub: false });
                    if r.clicked() {
                        s.cmds.push(Cmd::Tab(i as u8));
                        ui.close();
                    }
                }
            }
            M::Stamps => stamps(ui, s),
            M::Signs => {
                let v: Vec<String> = s.prefs.signs.iter().take(12).map(|m| m.name.clone()).collect();
                for (i, n) in v.iter().enumerate() {
                    let c = Cmd::MySign(i as u8);
                    let ok = crate::state::can(tab, s, c);
                    if menu_line(ui, s, &Line { icon: "initials", title: &format!("Place {n}"), key: "", on: false, enabled: ok, sub: false }).clicked() {
                        s.cmds.push(c);
                        ui.close();
                    }
                }
                if !v.is_empty() {
                    menu_sep(ui, s);
                }
            }
        }
    }
}

fn stamps(ui: &mut Ui, s: &mut Shared) {
    let mine: Vec<String> = s.prefs.stamps.iter().map(|m| m.name.clone()).collect();
    for (i, n) in mine.iter().enumerate() {
        if menu_line(ui, s, &Line { icon: "stamp", title: n, key: "", on: false, enabled: true, sub: false }).clicked() {
            s.cmds.push(Cmd::MyStamp(i as u8));
            ui.close();
        }
    }
    if !mine.is_empty() {
        menu_sep(ui, s);
    }
    for (i, st) in papermoth_core::annots::STAMPS.iter().enumerate() {
        if menu_line(ui, s, &Line { icon: "stamp", title: &stamp_title(st.1), key: "", on: false, enabled: true, sub: false }).clicked() {
            s.cmds.push(Cmd::Stamp(i as u8));
            ui.close();
        }
    }
}
/// `NOT APPROVED` as `Not Approved`.
pub fn stamp_title(words: &str) -> String {
    words
        .split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_string() + &c.as_str().to_lowercase())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Words on a line of their own with a rule after them, for parts of a dialog.
pub fn heading(ui: &mut Ui, s: &Shared, text: &str) {
    ui.add_space(4.);
    let g = ui.painter().layout_no_wrap(text.into(), strong(12.5), s.look.text);
    let r = ui.allocate_response(vec2(ui.available_width(), g.size().y + 4.), Sense::hover()).rect;
    let x = r.min.x + g.size().x + 8.;
    let y = r.center().y.floor();
    ui.painter().galley(pos2(r.min.x, r.min.y + 1.), g, s.look.text);
    crate::theme::hline(ui.painter(), Rangef::new(x, r.max.x), y, s.look.edge.gamma_multiply(0.6));
    crate::theme::hline(ui.painter(), Rangef::new(x, r.max.x), y + 1., s.look.shine);
}

/// A few words of explanation.
pub fn say(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(text).wrap());
    ui.add_space(4.);
}

/// Label on the left in a column of fixed width, control on the right.
pub fn row<R>(ui: &mut Ui, w: f32, label: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(w, 21.), Sense::hover());
        let c = ui.visuals().text_color();
        ui.painter().text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, label, font(12.5), c);
        ui.name_inputs(label, f)
    })
    .inner
}

pub fn color32(c: [f32; 3]) -> Color32 {
    let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    Color32::from_rgb(b(c[0]), b(c[1]), b(c[2]))
}

pub const COLORS: [[f32; 3]; 24] = [
    [0., 0., 0.], [0.25, 0.25, 0.25], [0.5, 0.5, 0.5], [0.75, 0.75, 0.75], [1., 1., 1.], [0.45, 0.25, 0.1],
    [0.9, 0.13, 0.16], [0.75, 0., 0.], [1., 0.45, 0.], [1., 0.65, 0.], [1., 0.82, 0.], [1., 0.95, 0.4],
    [0.05, 0.45, 0.15], [0.13, 0.65, 0.25], [0.55, 0.85, 0.3], [0.2, 0.75, 0.75], [0.4, 0.8, 1.], [0.75, 0.9, 1.],
    [0.1, 0.35, 0.85], [0., 0.15, 0.5], [0.45, 0.25, 0.75], [0.75, 0.3, 0.8], [0.95, 0.4, 0.65], [1., 0.75, 0.85],
];

/// A button with a small patch of color; the menu offers a palette and any other color.
/// Returns true when the color changed.
pub fn color_button(ui: &mut Ui, s: &Shared, color: &mut Option<[f32; 3]>, none: bool, tip: &str) -> bool {
    let r = ui.allocate_response(vec2(34., 21.), Sense::click());
    let p = ui.painter().clone();
    face(ui, s, r.rect, &r, false, true);
    let q = Rect::from_min_size(r.rect.min + vec2(4., 4.), vec2(16., 13.));
    patch(&p, q, *color, s);
    arrow_down(ui, pos2(r.rect.max.x - 7., r.rect.center().y), s.look.text);
    let r = r.on_hover_text(tip);
    let mut changed = false;
    egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().item_spacing = vec2(3., 3.);
        ui.set_width(6. * 25.);
        if none {
            let line = Line { icon: "", title: "No color", key: "", on: color.is_none(), enabled: true, sub: false };
            if menu_line(ui, s, &line).clicked() {
                *color = None;
                changed = true;
                ui.close();
            }
        }
        for row in COLORS.chunks(6) {
            ui.horizontal(|ui| {
                for c in row {
                    let (q, r) = ui.allocate_exact_size(vec2(22., 18.), Sense::click());
                    patch(ui.painter(), q, Some(*c), s);
                    if *color == Some(*c) || r.hovered() {
                        ui.painter().rect_stroke(q.expand(1.5), 1., Stroke::new(1.5, s.look.on_edge), StrokeKind::Outside);
                    }
                    if r.clicked() {
                        *color = Some(*c);
                        changed = true;
                        ui.close();
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            let mut c = color.unwrap_or([1., 0., 0.]);
            ui.label("Any other color:");
            if ui.color_edit_button_rgb(&mut c).changed() {
                *color = Some(c);
                changed = true;
            }
        });
    });
    changed
}
fn patch(p: &egui::Painter, r: Rect, c: Option<[f32; 3]>, s: &Shared) {
    match c {
        Some(c) => {
            p.rect(r, 0., color32(c), Stroke::new(1., s.look.weak), StrokeKind::Inside);
        }
        None => {
            p.rect(r, 0., Color32::WHITE, Stroke::new(1., s.look.weak), StrokeKind::Inside);
            p.line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.5, Color32::from_rgb(210, 40, 40)));
        }
    }
}

/// Text cut off with dots when it is too long.
pub fn cut(p: &egui::Painter, text: &str, f: FontId, w: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.replace('\n', " "), f, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w.max(8.));
    p.layout_job(job)
}

/// Leave room below the page of a dialog, so that its buttons stand at the same place on every page.
pub fn fill_to(ui: &mut Ui, top: f32, h: f32) {
    let y = ui.cursor().min.y;
    if y < top + h {
        ui.add_space(top + h - y);
    }
}

/// Names above the pages of a dialog, as on filing cards. True when another was chosen.
pub fn cards(ui: &mut Ui, s: &Shared, now: &mut usize, names: &[&str]) -> bool {
    let h = 26.;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h + 8.), Sense::hover());
    let p = ui.painter().clone();
    crate::theme::hline(&p, r.x_range(), r.min.y + h, s.look.edge);
    let mut x = r.min.x + 2.;
    let mut hit = false;
    for (i, n) in names.iter().enumerate() {
        let on = *now == i;
        let g = p.layout_no_wrap(n.to_string(), if on { strong(12.5) } else { font(12.5) }, s.look.text);
        let q = Rect::from_min_size(pos2(x, r.min.y + if on { 0. } else { 3. }), vec2(g.size().x + 24., h - if on { 0. } else { 3. }));
        let b = ui.interact(q, ui.scope_id().with(("card", i)), Sense::click());
        b.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, *n));
        let fill = if on { s.look.panel } else if b.hovered() { s.look.hot.0 } else { s.look.strip };
        p.rect(q, 0., fill, egui::Stroke::new(1., s.look.edge), egui::StrokeKind::Inside);
        if on {
            // Open towards the page below.
            p.rect_filled(Rect::from_min_max(pos2(q.min.x + 1., q.max.y - 1.), pos2(q.max.x - 1., q.max.y + 1.)), 0., s.look.panel);
            p.rect_filled(Rect::from_min_size(q.min, vec2(q.width(), 2.)), 0., s.look.accent);
        }
        p.galley(pos2(q.min.x + 12., q.center().y - g.size().y / 2.), g, s.look.text);
        if b.clicked() && !on {
            *now = i;
            hit = true;
        }
        x = q.max.x - 1.;
    }
    hit
}

/// A field with a name in front, as wide as there is room.
pub fn entry(ui: &mut Ui, w: f32, label: &str, text: &mut String) -> Response {
    row(ui, w, label, |ui| ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width())))
}
/// A name and what it stands for, which can be marked and copied.
pub fn fact(ui: &mut Ui, s: &Shared, w: f32, label: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(w, 18.), Sense::hover());
        ui.painter().text(pos2(r.min.x, r.min.y + 1.), egui::Align2::LEFT_TOP, label, font(12.5), s.look.weak);
        ui.add(egui::Label::new(egui::RichText::new(text).size(12.5)).wrap());
    });
}

/// A long list of rows of one height without gaps. Only the rows in sight are drawn.
pub fn rows<R>(ui: &mut egui::Ui, area: egui::ScrollArea, h: f32, n: usize, f: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>) -> R) -> egui::scroll_area::ScrollAreaOutput<R> {
    // The height of the list is worked out from the gaps outside of it.
    let was = std::mem::replace(&mut ui.spacing_mut().item_spacing, egui::Vec2::ZERO);
    let out = area.show_rows(ui, h, n, f);
    ui.spacing_mut().item_spacing = was;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The list is as high as its rows, so that it can fill the room to the bottom and end with the last row.
    #[test]
    fn a_list_is_as_high_as_its_rows() {
        let mut seen = (0..0, 0.);
        let mut h = egui_kittest::Harness::builder().with_size(vec2(200., 300.)).build_ui(|ui| {
            ui.spacing_mut().item_spacing = vec2(6., 5.);
            let out = rows(ui, egui::ScrollArea::vertical().auto_shrink(false), 20., 100, |ui, r| {
                for _ in r.clone() {
                    ui.allocate_exact_size(vec2(ui.available_width(), 20.), Sense::hover());
                }
                r
            });
            assert_eq!(ui.spacing().item_spacing, vec2(6., 5.));
            seen = (out.inner, out.content_size.y);
        });
        h.run_steps(3);
        drop(h);
        assert_eq!(seen.1, 2000.);
        assert!(seen.0.end as f32 * 20. >= 280., "{seen:?}");
    }
}
