//! Everything around the pages: menus, task buttons, toolbars, tabs and the status line.

use crate::app::Shared;
use crate::command::{Bar, Cmd, M, Panel, Tool, bar_items, menus};
use crate::kit::{self, TOOL};
use crate::prefs::BARS;
use crate::state::{can, has, is_on};
use crate::tab::Tab;
use crate::theme::{hline, shade, vline};
use crate::view::STEPS;
use egui::{Align, Align2, Color32, Id, Layout, Rangef, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};
use std::sync::atomic::Ordering::Relaxed;

/// The menu bar inside the window, for systems without one at the top of the screen.
pub fn menu_bar(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>) {
    let r = ui.available_rect_before_wrap();
    let r = Rect::from_min_size(r.min, vec2(r.width(), 22.));
    shade(ui.painter(), r, s.look.bar);
    ui.allocate_ui_with_layout(r.size(), Layout::left_to_right(Align::Center), |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            ui.spacing_mut().button_padding = vec2(8., 2.);
            for (t, items) in menus() {
                egui::containers::menu::MenuButton::from_button(egui::Button::new(t).fill(Color32::TRANSPARENT).stroke(Stroke::NONE))
                    .ui(ui, |ui| kit::menu(ui, s, tab, &items));
            }
        });
    });
}

fn task_list() -> Vec<(&'static str, &'static str, Vec<M>)> {
    use Cmd::*;
    use M::*;
    use crate::command::Tool as T;
    let t = |t| C(Tool(t));
    vec![
        ("create", "Create PDF", vec![C(NewFromFiles), C(Scan), C(NewFromClipboard), C(NewBlank), Sep, C(Combine)]),
        ("combine", "Combine", vec![C(Combine), Sep, C(InsertPages), C(InsertBlank), C(ExtractPages), C(ReplacePages), C(SplitDocument)]),
        ("scan", "Scan", vec![C(Scan), Sep, C(Ocr), C(Straighten)]),
        ("export", "Export", vec![C(ExportWord), C(ExportExcel), C(ExportText), C(ExportHtml), C(ExportMarkdown), Sep, C(ExportImages), C(ExtractImages)]),
        ("lock", "Secure", vec![C(Password), C(RemovePassword), Sep, t(T::Redact), C(MarkText), C(ApplyRedactions), Sep, C(Examine)]),
        ("sign", "Sign", vec![Signs, C(MySignature), Sep, C(SignDocument), C(CertifyDocument), t(T::SignField), Sep, C(ValidateAll), C(Panel(self::Panel::Signatures)), Sep, C(MyIds)]),
        ("forms", "Forms", vec![
            t(T::Typewriter), t(T::Tick), t(T::Cross), t(T::Dot), Sep, C(HighlightFields), C(ClearForm), C(ImportForm), C(ExportForm), Sep,
            C(DetectFields), t(T::EditForm),
            Sub("Add a Field", vec![t(T::TextField), t(T::CheckBox), t(T::Radio), t(T::Combo), t(T::List), t(T::Button), t(T::SignField)]),
            Sep, Named("Show Forms Toolbar", Bar(self::Bar::Forms)),
        ]),
        ("note", "Review & Comment", vec![
            t(T::Note), t(T::Highlight), t(T::Underline), t(T::Strike), t(T::Replace), t(T::Insert), t(T::TextBox), t(T::Callout), t(T::Pencil),
            Sub("Stamps", vec![Stamps, Sep, C(AddStamp)]), Sep,
            C(CommentsList), Named("Show Comment & Markup Toolbar", Bar(self::Bar::Comment)), Named("Show Drawing Toolbar", Bar(self::Bar::Draw)), Sep,
            C(ImportComments), C(ExportComments), C(SummarizeComments),
        ]),
    ]
}

/// The row of big buttons with menus.
pub fn tasks(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>) {
    const H: f32 = 33.;
    let r = ui.available_rect_before_wrap();
    let r = Rect::from_min_size(r.min, vec2(r.width(), H));
    shade(ui.painter(), r, s.look.bar);
    hline(ui.painter(), r.x_range(), r.max.y - 1., s.look.edge.gamma_multiply(0.55));
    let list = task_list();
    // Leave the words off when there is no room for them.
    let words = s.prefs.show_labels && r.width() > 830.;
    ui.scope_builder(UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        ui.add_space(4.);
        // What people look for first: one click, no menu.
        let (on, ok) = (is_on(tab, s, Cmd::EditPage), can(tab, s, Cmd::EditPage));
        let b = kit::label_button(ui, s, "edittext", if words { "Edit" } else { "" }, 27., on, ok, false);
        if kit::hint(b, s, Cmd::EditPage).clicked() {
            s.cmds.push(Cmd::EditPage);
        }
        kit::sep(ui, s, 24.);
        for (icon, title, items) in &list {
            let b = kit::label_button(ui, s, icon, if words { title } else { "" }, 27., false, true, true);
            let b = if words { b } else { b.on_hover_text(*title) };
            // Moving along the row with a menu open opens the next one.
            let id = Id::unique("tasks open");
            let other = ui.data(|d| d.get_temp::<Id>(id)).filter(|o| *o != b.id && egui::Popup::is_id_open(ui.ctx(), *o));
            let mut m = egui::Popup::menu(&b).id(b.id);
            if other.is_some() && b.hovered() {
                m = m.open_memory(Some(egui::SetOpenCommand::Bool(true)));
            }
            if m.show(|ui| kit::menu(ui, s, tab, items)).is_some() {
                ui.data_mut(|d| d.insert_temp(id, b.id));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.);
            let b = kit::label_button(ui, s, "search", if words && r.width() > 1040. { "Find a Tool" } else { "" }, 27., false, true, false);
            if kit::hint(b, s, Cmd::Palette).clicked() {
                s.cmds.push(Cmd::Palette);
            }
        });
    });
    ui.allocate_rect(r, Sense::hover());
}

fn shown(s: &Shared, b: Bar) -> Vec<Cmd> {
    bar_items(b).into_iter().filter(|c| !s.prefs.off.contains(&c.name())).collect()
}

fn bar_width(s: &Shared, b: Bar) -> f32 {
    let n = shown(s, b).len() as f32;
    let grip = if s.prefs.lock_bars { 3. } else { 10. };
    grip + 3.
        + match b {
            Bar::Navigate => n * TOOL.x + 42. + s.nav_text,
            Bar::Zoom => n * TOOL.x + 74.,
            Bar::Find => TOOL.x * 2. + 18. + FIND.0,
            Bar::File => n * TOOL.x + 7.,
            _ => n * TOOL.x,
        }
}
/// The field for finding words: at least, and at most when it stands at the end of a row.
const FIND: (f32, f32) = (120., 210.);

/// Rows of buttons in groups that can be moved about.
const H: f32 = 28.;

/// Break the groups of buttons into rows. Returns their places and where the last row starts.
fn places(s: &Shared, min: egui::Pos2, w: f32) -> (Vec<Rect>, f32) {
    let mut at = vec![];
    let (mut x, mut y) = (2., 0.);
    for b in &s.prefs.bars {
        let bw = bar_width(s, *b);
        if x + bw > w && x > 2. {
            x = 2.;
            y += H;
        }
        at.push(Rect::from_min_size(min + vec2(x, y), vec2(bw, H)));
        x += bw + 1.;
    }
    for (i, b) in s.prefs.bars.iter().enumerate() {
        if *b == Bar::Find && at.get(i + 1).is_none_or(|n| n.min.y > at[i].min.y) {
            let r = &mut at[i];
            r.max.x = (r.max.x + FIND.1 - FIND.0).min(min.x + w - 2.).max(r.max.x);
        }
    }
    (at, y)
}
pub fn toolbars_height(s: &Shared, w: f32) -> f32 {
    places(s, egui::Pos2::ZERO, w).1 + H
}

pub fn toolbars(ui: &mut Ui, s: &mut Shared, mut tab: Option<&mut Tab>) {
    let area = ui.available_rect_before_wrap();
    let w = area.width();
    let bars = s.prefs.bars.clone();
    let (at, y) = places(s, area.min, w);
    if bars.is_empty() {
        return;
    }
    let all = Rect::from_min_size(area.min, vec2(w, y + H));
    let back = ui.interact(all, ui.scope_id().with("bars"), Sense::click());
    let rows = (y / H) as usize + 1;
    for i in 0..rows {
        let r = Rect::from_min_size(area.min + vec2(0., i as f32 * H), vec2(w, H));
        shade(ui.painter(), r, s.look.bar);
        hline(ui.painter(), r.x_range(), r.max.y - 1., s.look.edge.gamma_multiply(if i + 1 == rows { 0.8 } else { 0.35 }));
    }
    let mut drop = None;
    for (i, (b, r)) in bars.iter().zip(&at).enumerate() {
        ui.scope_builder(UiBuilder::new().id_salt(("bar", *b as u8)).max_rect(*r).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            if s.prefs.lock_bars {
                ui.add_space(3.);
            } else {
                let g = kit::grip(ui, s, H).on_hover_cursor(egui::CursorIcon::Grab);
                if g.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("bar moving")));
                    if let Some(m) = g.interact_pointer_pos() {
                        p.rect_stroke(r.translate(m - g.rect.center()), 2., Stroke::new(1.5, s.look.accent), StrokeKind::Inside);
                    }
                }
                if g.drag_stopped()
                    && let Some(m) = g.interact_pointer_pos()
                {
                    drop = Some((i, m));
                }
                ui.add_space(2.);
            }
            let find = FIND.0 + r.width() - bar_width(s, *b);
            one_bar(ui, s, tab.as_deref_mut(), *b, find);
        });
        if i + 1 < at.len() && at[i + 1].min.y == r.min.y {
            vline(ui.painter(), r.max.x, Rangef::new(r.min.y + 4., r.max.y - 5.), s.look.edge.gamma_multiply(0.5));
        }
    }
    if let Some((i, m)) = drop {
        // In front of the group whose middle lies behind the pointer.
        let b = s.prefs.bars[i];
        let to = at.iter().position(|r| m.y < r.max.y && m.x < r.center().x).unwrap_or(at.len());
        s.prefs.bars.insert(to, b);
        s.prefs.bars.remove(if to <= i { i + 1 } else { i });
    }
    back.context_menu(|ui| bar_menu(ui, s, tab.as_deref()));
    ui.allocate_rect(all, Sense::hover());
}

pub fn bar_menu(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>) {
    use Cmd::*;
    let mut v: Vec<M> = BARS.iter().map(|b| M::C(Bar(*b))).collect();
    v.push(M::Sep);
    v.extend([self::Bar::Comment, self::Bar::Draw, self::Bar::Edit, self::Bar::Pages, self::Bar::Forms, self::Bar::Measure].map(|b| M::C(Bar(b))));
    v.extend([M::Sep, M::C(LockToolbars), M::C(CustomizeToolbars), M::C(ResetToolbars)]);
    kit::menu(ui, s, tab, &v);
}

fn one_bar(ui: &mut Ui, s: &mut Shared, mut tab: Option<&mut Tab>, b: Bar, find: f32) {
    let items = shown(s, b);
    match b {
        Bar::Navigate => {
            for c in &items {
                kit::command(ui, s, tab.as_deref(), *c);
                if *c == Cmd::NextPage {
                    page_box(ui, s, tab.as_deref_mut());
                }
            }
            if !items.contains(&Cmd::NextPage) {
                page_box(ui, s, tab);
            }
        }
        Bar::Zoom => {
            for c in &items {
                kit::command(ui, s, tab.as_deref(), *c);
                if *c == Cmd::ZoomOut {
                    zoom_box(ui, s, tab.as_deref_mut());
                }
            }
            if !items.contains(&Cmd::ZoomOut) {
                zoom_box(ui, s, tab);
            }
        }
        Bar::Find => find_box(ui, s, tab, find),
        Bar::File => {
            for c in &items {
                if *c == Cmd::Undo {
                    kit::sep(ui, s, 24.);
                }
                kit::command(ui, s, tab.as_deref(), *c);
            }
        }
        _ => {
            for c in &items {
                kit::command(ui, s, tab.as_deref(), *c);
            }
        }
    }
}

/// The box with the page number.
pub fn page_box(ui: &mut Ui, s: &mut Shared, tab: Option<&mut Tab>) {
    let id = Id::unique("page box");
    ui.add_space(4.);
    let (name, all) = match &tab {
        Some(_) => {
            let t = tab.unwrap();
            let i = t.page();
            let n = t.page_name(i);
            let all = t.doc.page_count();
            let more = if n == (i + 1).to_string() { format!("/ {all}") } else { format!("({} / {all})", i + 1) };
            (n, more)
        }
        None => (String::new(), String::new()),
    };
    let on = !name.is_empty();
    let typing = ui.memory(|m| m.has_focus(id));
    if !typing {
        s.page_text = name;
    }
    let r = ui.add_enabled(on, egui::TextEdit::singleline(&mut s.page_text).id(id).desired_width(34.).align(Align2::RIGHT_CENTER).margin(vec2(4., 2.)));
    let r = r.accessible_name("Page").on_hover_text("Type a page number and press Enter");
    if r.gained_focus() {
        select_all(ui, id, s.page_text.chars().count());
    }
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        s.go_page = Some(s.page_text.clone());
    }
    ui.add_space(4.);
    let g = ui.painter().layout_no_wrap(all, kit::font(12.5), s.look.text);
    // Room for the count of a middling document, more when it is needed.
    let need = (g.size().x + 6.).ceil().max(38.);
    let (q, _) = ui.allocate_exact_size(vec2(s.nav_text, 22.), Sense::hover());
    if need != s.nav_text {
        s.nav_text = need;
        ui.ctx().request_repaint();
    }
    ui.painter().galley(pos2(q.min.x, q.center().y - g.size().y / 2.), g, s.look.text);
}

pub fn select_all(ui: &Ui, id: Id, n: usize) {
    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
        egui::TextEdit::store_state(ui.ctx(), id, st);
    }
}

pub fn zoom_box(ui: &mut Ui, s: &mut Shared, tab: Option<&mut Tab>) {
    let id = Id::unique("zoom box");
    let percent = tab.as_ref().map(|t| t.views[t.focus].percent() * 100.);
    let typing = ui.memory(|m| m.has_focus(id));
    if !typing {
        s.zoom_text = percent.map_or(String::new(), |p| {
            if (p - p.round()).abs() < 0.05 { format!("{p:.0}%") } else { format!("{p:.1}%") }
        });
    }
    ui.add_space(3.);
    let r = ui.add_enabled(percent.is_some(), egui::TextEdit::singleline(&mut s.zoom_text).id(id).desired_width(56.).margin(vec2(4., 2.))).accessible_name("Zoom");
    if r.gained_focus() {
        select_all(ui, id, s.zoom_text.chars().count());
    }
    if r.lost_focus()
        && ui.input(|i| i.key_pressed(egui::Key::Enter))
        && let Ok(z) = s.zoom_text.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>()
    {
        s.set_zoom = Some(z / 100.);
    }
    let b = kit::icon_button(ui, s, "", vec2(15., 22.), false, percent.is_some()).on_hover_text("Zoom steps");
    kit::arrow_down(ui, b.rect.center(), s.look.text);
    egui::Popup::menu(&b).show(|ui| {
        use Cmd::*;
        let mut v: Vec<M> = [25, 50, 75, 100, 125, 150, 200, 300, 400, 800, 1600, 3200, 6400].map(|z| M::C(ZoomTo(z))).into();
        v.extend([M::Sep, M::C(ActualSize), M::C(FitPage), M::C(FitWidth), M::C(FitVisible)]);
        kit::menu(ui, s, tab.as_deref(), &v);
    });
}

/// The field for finding words, with the count and the way to the next.
pub fn find_box(ui: &mut Ui, s: &mut Shared, tab: Option<&mut Tab>, width: f32) {
    let id = Id::unique("find box");
    let Some(t) = tab else {
        let mut none = String::new();
        ui.add_enabled(false, egui::TextEdit::singleline(&mut none).desired_width(width).hint_text("Find").margin(vec2(4., 2.)));
        return;
    };
    ui.add_space(3.);
    // How many there are, at the end of the field.
    let count = found(t, s);
    let g = ui.painter().layout_no_wrap(count, kit::font(11.), s.look.weak);
    let room = if g.size().x > 0. { g.size().x + 6. } else { 0. };
    let f = &mut t.find;
    let before = f.words.clone();
    let color = if f.missed && !f.words.is_empty() { Some(Color32::from_rgb(200, 30, 30)) } else { None };
    let r = ui.add(
        egui::TextEdit::singleline(&mut f.words)
            .id(id)
            .desired_width(width)
            .hint_text("Find")
            .margin(egui::Margin { left: 4, right: (4. + room) as i8, top: 2, bottom: 2 })
            .text_color_opt(color),
    );
    ui.painter().galley(pos2(r.rect.max.x - 4. - g.size().x, r.rect.center().y - g.size().y / 2.), g, s.look.weak);
    if f.focus {
        f.focus = false;
        r.request_focus();
        select_all(ui, id, f.words.chars().count());
    }
    let mut new = f.words != before;
    // Options in a menu at the end of the field.
    let b = kit::icon_button(ui, s, "", vec2(15., 22.), false, true).on_hover_text("Find options");
    kit::arrow_down(ui, b.rect.center(), s.look.text);
    egui::Popup::menu(&b).show(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for (n, v) in [("Whole Words Only", &mut f.whole), ("Match Case", &mut f.case)] {
            if kit::menu_line(ui, s, &kit::Line { icon: "", title: n, key: "", on: *v, enabled: true, sub: false }).clicked() {
                *v = !*v;
                new = true;
                ui.close();
            }
        }
        kit::menu_sep(ui, s);
        kit::menu_command(ui, s, None, Cmd::SearchAll);
    });
    if r.has_focus() || r.gained_focus() || new {
        t.index = true;
        t.find.open = true;
    }
    if new {
        s.find_again = true;
    }
    if r.lost_focus() {
        let (enter, shift, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift, i.key_pressed(egui::Key::Escape)));
        if enter {
            s.cmds.push(if shift { Cmd::FindPrevious } else { Cmd::FindNext });
            r.request_focus();
        } else if esc {
            t.find.open = false;
        }
    }
    kit::command(ui, s, Some(t), Cmd::FindPrevious);
    kit::command(ui, s, Some(t), Cmd::FindNext);
}

/// Which of the found places this is, and how many there are.
fn found(t: &Tab, s: &Shared) -> String {
    let f = &t.find;
    if f.words.trim().is_empty() || !f.open {
        return String::new();
    }
    let all = t.doc.page_count();
    let which = f.at.as_ref().map(|a| {
        let before: usize = f.hits.iter().take_while(|h| h.0 < a.0).map(|h| h.1).sum();
        before + s.find_nth + 1
    });
    let more = if f.ready < all { "+" } else { "" };
    match (which, f.total) {
        (_, 0) if f.ready < all => format!("{}%", f.ready * 100 / all.max(1)),
        (_, 0) => "None".into(),
        (Some(n), t) => format!("{n} of {t}{more}"),
        (None, t) => format!("{t}{more}"),
    }
}

/// The open documents.
pub fn tabs(ui: &mut Ui, s: &mut Shared, tabs: &[Tab], now: usize) {
    let flat = s.look.flat;
    let h = if flat { crate::modern::TABS } else { 25. };
    let r = ui.available_rect_before_wrap();
    let r = Rect::from_min_size(r.min, vec2(r.width(), h));
    let p = ui.painter().clone();
    p.rect_filled(r, 0., s.look.strip);
    if !flat {
        hline(&p, r.x_range(), r.max.y - 1., s.look.edge);
    }
    let n = tabs.len().max(1) as f32;
    let w = ((r.width() - 40.) / n).clamp(60., 230.);
    let mut x = r.min.x + 3.;
    let (m, time) = ui.input(|i| (i.pointer.latest_pos(), i.time));
    if s.drag_pages.is_none() || !m.is_some_and(|m| r.contains(m)) {
        s.over_tab = None;
    }
    for (i, t) in tabs.iter().enumerate() {
        let q = Rect::from_min_max(pos2(x, r.min.y + if flat { 0. } else { 3. }), pos2(x + w, r.max.y));
        // Dragged pages that rest on a tab bring its document to the front.
        if i != now && s.drag_pages.is_some() && m.is_some_and(|m| q.contains(m)) {
            let since = s.over_tab.filter(|o| o.0 == t.id).map_or(time, |o| o.1);
            s.over_tab = Some((t.id, since));
            if time - since > 0.3 {
                s.cmds.push(Cmd::Tab(i as u8));
            }
            ui.ctx().request_repaint();
        }
        let resp = ui.interact(q, Id::unique(("tab", t.id)), Sense::click_and_drag());
        let on = i == now && s.place == Default::default();
        if flat && (on || resp.hovered()) {
            p.rect_filled(q, 0., if on { s.look.panel } else { s.look.hot.0 });
        } else if on {
            shade(&p, q, (s.look.shine, s.look.panel));
            p.rect_filled(Rect::from_min_size(q.min, vec2(q.width(), 2.)), 0., s.look.accent);
        } else if resp.hovered() {
            shade(&p, Rect::from_min_max(q.min, q.max - vec2(0., 1.)), s.look.hot);
        }
        let e = s.look.edge;
        vline(&p, q.min.x, Rangef::new(q.min.y, q.max.y - 1.), e);
        vline(&p, q.max.x, Rangef::new(q.min.y, q.max.y - 1.), e);
        if !flat {
            hline(&p, q.x_range(), q.min.y - 1., e);
        }
        let name = if t.is_dirty() { format!("{} *", t.name) } else { t.name.clone() };
        kit::told(&resp, egui::Role::Tab, &t.name, on);
        s.piece(&p, &name, on && !flat, if flat { 13. } else { 12. }, w - 32., s.look.text).middle(&p, q.min.x + if flat { 12. } else { 8. }, q.center().y + 0.5);
        let c = Rect::from_center_size(pos2(q.max.x - 12., q.center().y + 0.5), vec2(15., 15.));
        let close = ui.interact(c, Id::unique(("close tab", t.id)), Sense::click());
        kit::told(&close, egui::Role::Button, &format!("Close {}", t.name), false);
        if close.hovered() {
            p.rect(c, 2., s.look.hot.1, Stroke::new(1., s.look.hot_edge), StrokeKind::Inside);
        }
        let k = Stroke::new(1.4, if close.hovered() { Color32::from_rgb(200, 40, 40) } else { s.look.weak });
        let m = c.center();
        p.line_segment([m + vec2(-3., -3.), m + vec2(3., 3.)], k);
        p.line_segment([m + vec2(-3., 3.), m + vec2(3., -3.)], k);
        if close.clicked() || resp.middle_clicked() {
            s.close_tab = Some(i);
        } else if resp.clicked() {
            s.cmds.push(Cmd::Tab(i as u8));
        }
        // Drag to another place in the row.
        if resp.dragged()
            && let Some(m) = resp.interact_pointer_pos()
        {
            let to = (((m.x - r.min.x - 3.) / (w + 1.)).floor().max(0.) as usize).min(tabs.len() - 1);
            if to != i {
                s.move_tab = Some((i, to));
            }
        }
        let tip = t.path.as_ref().map_or_else(|| "Not saved yet".into(), |p| p.display().to_string());
        kit::tip(resp.clone(), s, &tip);
        resp.context_menu(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let line = |ui: &mut Ui, s: &Shared, t: &str, on: bool| {
                kit::menu_line(ui, s, &kit::Line { icon: "", title: t, key: "", on: false, enabled: on, sub: false }).clicked()
            };
            if line(ui, s, "Close", true) {
                s.close_tab = Some(i);
                ui.close();
            }
            if line(ui, s, "Close Others", tabs.len() > 1) {
                s.close_others = Some(i);
                ui.close();
            }
            kit::menu_sep(ui, s);
            if line(ui, s, if on { "Show Next to Another One" } else { "Show Next to the Open One" }, tabs.len() > 1) {
                s.show_beside = Some(i);
                ui.close();
            }
            kit::menu_sep(ui, s);
            if line(ui, s, "Copy File Name with Folder", t.path.is_some())
                && let Some(p) = &t.path
            {
                ui.ctx().copy_text(p.display().to_string());
                ui.close();
            }
            if line(ui, s, "Show in Folder", t.path.is_some())
                && let Some(p) = &t.path
            {
                crate::platform::show_in_folder(p);
                ui.close();
            }
        });
        x += w + 1.;
    }
    ui.allocate_rect(r, Sense::hover());
}

/// The narrow strip of buttons for the panels at the left.
pub fn strip(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>) {
    let r = ui.available_rect_before_wrap();
    let p = ui.painter().clone();
    p.rect_filled(r, 0., s.look.strip);
    vline(&p, r.max.x - 1., r.y_range(), s.look.edge);
    ui.spacing_mut().item_spacing.y = 2.;
    ui.add_space(5.);
    for q in Panel::SIDE {
        let on = tab.is_some_and(|t| t.panel == Some(q));
        let b = ui
            .horizontal(|ui| {
                ui.add_space(3.);
                kit::icon_button(ui, s, q.icon(), vec2(26., 27.), on, tab.is_some())
            })
            .inner;
        // A dot tells that there is something inside.
        if tab.is_some_and(|t| has(t, q)) {
            p.circle_filled(b.rect.right_top() + vec2(-5., 5.), 2.2, s.look.accent);
        }
        if b.on_hover_text(q.title()).clicked() {
            s.cmds.push(Cmd::Panel(q));
        }
    }
    let y = r.max.y - 34.;
    if y > ui.cursor().min.y {
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(pos2(r.min.x + 3., y), vec2(26., 27.))), |ui| {
            let b = kit::icon_button(ui, s, "note", vec2(26., 27.), tab.is_some_and(|t| t.list), tab.is_some());
            if b.on_hover_text("Comments").clicked() {
                s.cmds.push(Cmd::CommentsList);
            }
        });
    }
}

/// The line at the bottom: page size, running jobs, and how pages are shown.
pub fn status(ui: &mut Ui, s: &mut Shared, tab: Option<&mut Tab>) {
    let r = ui.available_rect_before_wrap();
    let p = ui.painter().clone();
    shade(&p, r, (s.look.bar.1, s.look.bar.1));
    hline(&p, r.x_range(), r.min.y, s.look.edge.gamma_multiply(0.8));
    ui.scope_builder(UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        ui.add_space(8.);
        let label = |ui: &mut Ui, t: String, c: Color32| {
            let g = ui.painter().layout_no_wrap(t, kit::font(11.5), c);
            let (q, resp) = ui.allocate_exact_size(vec2(g.size().x + 12., 20.), Sense::click());
            ui.painter().galley(pos2(q.min.x, q.center().y - g.size().y / 2.), g, c);
            resp
        };
        if let Some(t) = &tab {
            let (w, h) = t.doc.page_size(t.page_id(t.page()));
            let u = s.prefs.unit;
            let named = paper_name(w, h).map_or(String::new(), |n| format!("  {n}"));
            let size = format!("{} × {} {}{named}", u.show(w), u.show(h), u.short());
            let b = label(ui, size.clone(), s.look.weak);
            kit::told(&b, egui::Role::Button, &size, false);
            if b.on_hover_text("Page size. Click for another unit.").clicked() {
                let k = crate::prefs::Unit::ALL.iter().position(|x| *x == u).unwrap_or(0);
                s.prefs.unit = crate::prefs::Unit::ALL[(k + 1) % 3];
            }
            if !t.picked.is_empty() && t.panel == Some(Panel::Pages) {
                let n = t.picked.len();
                label(ui, format!("{n} page{} chosen", if n == 1 { "" } else { "s" }), s.look.weak);
            }
        }
        for j in s.service.tasks.clone() {
            let (d, n) = (j.done.load(Relaxed), j.total.load(Relaxed));
            let title = j.title.lock().map(|t| t.clone()).unwrap_or_default();
            label(ui, title, s.look.text);
            let (q, _) = ui.allocate_exact_size(vec2(130., 11.), Sense::hover());
            p.rect(q, 0., s.look.field, Stroke::new(1., s.look.edge), StrokeKind::Inside);
            let f = if n > 0 { d as f32 / n as f32 } else { ((ui.input(|i| i.time) * 0.7) % 1.) as f32 };
            p.rect_filled(Rect::from_min_size(q.min + vec2(1., 1.), vec2((q.width() - 2.) * f.clamp(0., 1.), 9.)), 0., s.look.accent);
            ui.add_space(6.);
            if ui.small_button("Cancel").clicked() {
                j.stop.store(true, Relaxed);
            }
            ui.add_space(14.);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            ui.add_space(6.);
            let small = vec2(22., 19.);
            let Some(t) = tab else { return };
            zoom_slider(ui, s, t);
            kit::sep(ui, s, 20.);
            for c in [Cmd::TwoUpContinuous, Cmd::TwoUp, Cmd::Continuous, Cmd::SinglePage] {
                let b = kit::icon_button(ui, s, c.icon(), small, crate::state::is_on(Some(t), s, c), true);
                if kit::hint(b, s, c).clicked() {
                    s.cmds.push(c);
                }
            }
        });
    });
}

fn zoom_slider(ui: &mut Ui, s: &mut Shared, t: &mut Tab) {
    let look = s.look.clone();
    let z = t.views[t.focus].percent();
    let b = kit::icon_button(ui, s, "zoomin", vec2(20., 19.), false, true);
    if kit::hint(b, s, Cmd::ZoomIn).clicked() {
        s.cmds.push(Cmd::ZoomIn);
    }
    let (r, resp) = ui.allocate_exact_size(vec2(104., 19.), Sense::click_and_drag());
    kit::told(&resp, egui::Role::Slider, "Zoom", false);
    let y = r.center().y;
    ui.painter().rect(Rect::from_min_max(pos2(r.min.x + 5., y - 1.5), pos2(r.max.x - 5., y + 1.5)), 0., look.field, Stroke::new(1., look.edge), StrokeKind::Inside);
    // 100 % stands in the middle; each side covers a factor of eight.
    let f = |z: f64| ((z.log2() / 3.).clamp(-1., 1.) * 0.5 + 0.5) as f32;
    let x = r.min.x + 6. + f(z) * (r.width() - 12.);
    vline(ui.painter(), r.center().x.floor(), Rangef::new(y - 5., y + 5.), look.edge);
    let h = Rect::from_center_size(pos2(x, y), vec2(7., 13.));
    shade(ui.painter(), h, if resp.hovered() { look.hot } else { look.bar });
    ui.painter().rect_stroke(h, 1., Stroke::new(1., if resp.hovered() { look.hot_edge } else { look.edge }), StrokeKind::Inside);
    if let Some(m) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
        let v = ((m.x - r.min.x - 6.) / (r.width() - 12.)).clamp(0., 1.) as f64;
        let mut z = 2f64.powf((v - 0.5) * 6.);
        // It holds on to the round numbers.
        if let Some(n) = STEPS.iter().find(|n| (z / **n - 1.).abs() < 0.035) {
            z = *n;
        }
        let v = t.view();
        v.zoom_by(z * v.base, v.area.center(), ui.input(|i| i.time));
    }
    let b = kit::icon_button(ui, s, "zoomout", vec2(20., 19.), false, true);
    if kit::hint(b, s, Cmd::ZoomOut).clicked() {
        s.cmds.push(Cmd::ZoomOut);
    }
}

/// The common name of a paper size.
pub fn paper_name(w: f64, h: f64) -> Option<&'static str> {
    let (a, b) = (w.min(h), w.max(h));
    PAPERS.iter().find(|p| (p.1 - a).abs() < 2.5 && (p.2 - b).abs() < 2.5).map(|p| p.0)
}
pub const PAPERS: [(&str, f64, f64); 9] = [
    ("A4", 595.28, 841.89), ("A3", 841.89, 1190.55), ("A5", 419.53, 595.28), ("A2", 1190.55, 1683.78), ("A6", 297.64, 419.53),
    ("Letter", 612., 792.), ("Legal", 612., 1008.), ("Tabloid", 792., 1224.), ("B5", 498.9, 708.66),
];

/// The tool that is chosen, what it does, and how it draws.
pub fn options(ui: &mut Ui, s: &mut Shared, tab: Option<&mut Tab>) {
    let r = ui.available_rect_before_wrap();
    let r = Rect::from_min_size(r.min, vec2(r.width(), 26.));
    ui.painter().rect_filled(r, 0., s.look.panel);
    hline(ui.painter(), r.x_range(), r.max.y - 1., s.look.edge.gamma_multiply(0.8));
    ui.scope_builder(UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 5.;
        ui.add_space(6.);
        crate::options::show(ui, s, tab);
    });
    ui.allocate_rect(r, Sense::hover());
}

pub fn wants_options(s: &Shared, tab: Option<&Tab>) -> bool {
    tab.is_some() && (!matches!(s.tool, Tool::Select | Tool::Hand | Tool::Zoom) || tab.is_some_and(|t| t.sel.has_options()))
}
