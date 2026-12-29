//! The modern look: tabs for Home and Tools, one toolbar, the list of tools at the right, and a second bar
//! for the group of tools in use. Everything it does goes through the same commands as the classic look.

use crate::app::{App, Shared};
use crate::bars;
use crate::command::{Cmd, M, Panel, Tool};
use crate::kit::{self, TOOL};
use crate::state::{can, is_on};
use crate::tab::Tab;
use crate::theme::{hline, vline};
use egui::{Align, Align2, Color32, Id, Layout, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};

pub const TABS: f32 = 31.;
pub const TOP: f32 = 40.;
/// The narrow strip that opens and shuts a side.
pub const EDGE: f32 = 12.;
const LIST: f32 = 194.;
const RAIL: f32 = 38.;

/// What fills the window below the tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Place {
    #[default]
    File,
    Home,
    Tools,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Create, Combine, Edit, Fill, Export, Organize, Comment, Scan, Protect, Redact, Forms, Stamp, Measure, Compare, More,
}

/// The tools of a group on their bar.
enum Item {
    C(&'static str, Cmd),
    Menu(&'static str, &'static str, Vec<M>),
}

impl Group {
    pub const ALL: [Group; 15] = [
        Group::Create, Group::Combine, Group::Edit, Group::Fill, Group::Export, Group::Organize, Group::Comment, Group::Scan, Group::Protect,
        Group::Redact, Group::Forms, Group::Stamp, Group::Measure, Group::Compare, Group::More,
    ];
    /// Those that stand in the list at the right; the page of tools shows all.
    const LISTED: [Group; 11] = [
        Group::Create, Group::Combine, Group::Edit, Group::Fill, Group::Export, Group::Organize, Group::Comment, Group::Scan, Group::Protect, Group::Forms,
        Group::More,
    ];

    /// Name, icon, color.
    fn info(self) -> (&'static str, &'static str, u32) {
        match self {
            Group::Create => ("Create PDF", "create", 0xF1716F),
            Group::Combine => ("Combine Files", "combine", 0x9A95FA),
            Group::Edit => ("Edit PDF", "edittext", 0xF56BB7),
            Group::Fill => ("Fill & Sign", "sign", 0xB98AF5),
            Group::Export => ("Export PDF", "export", 0x34C3B4),
            Group::Organize => ("Organize Pages", "pages", 0x9BE05A),
            Group::Comment => ("Comment", "note", 0xFBD932),
            Group::Scan => ("Scan & OCR", "scan", 0x55D56F),
            Group::Protect => ("Protect", "lock", 0x8C9BFA),
            Group::Redact => ("Redact", "redact", 0xF1716F),
            Group::Forms => ("Prepare Form", "forms", 0xC58BEF),
            Group::Stamp => ("Stamp", "stamp", 0xF59A57),
            Group::Measure => ("Measure", "ruler", 0x5FB4F0),
            Group::Compare => ("Compare Files", "compare", 0x5FB4F0),
            Group::More => ("More Tools", "gear", 0xBDBDBD),
        }
    }
    pub fn title(self) -> &'static str {
        self.info().0
    }
    fn color(self, s: &Shared) -> Color32 {
        let v = self.info().2;
        let k = if s.look.dark { 1. } else { 0.72 };
        let c = |n: u32| ((v >> n & 255) as f32 * k) as u8;
        Color32::from_rgb(c(16), c(8), c(0))
    }

    /// The tools, and whether their names are shown.
    fn items(self) -> (Vec<Item>, bool) {
        use Cmd::*;
        use Item::{C, Menu};
        use self::Tool as T;
        let t = |n, t| C(n, Tool(t));
        let m = |v: &[Cmd]| v.iter().map(|c| M::C(*c)).collect::<Vec<_>>();
        let v = match self {
            Group::Create => vec![C("From Files", NewFromFiles), C("From Clipboard", NewFromClipboard), C("From Scanner", Scan), C("Blank Page", NewBlank)],
            Group::Edit => vec![
                C("Edit", EditPage), t("Add Text", T::AddText), t("Add Image", T::AddImage),
                Menu("Link", "link", m(&[Tool(T::Link), MakeLinks, RemoveLinks])),
                t("Crop Page", T::Crop), C("Header & Footer", HeaderFooter), C("Watermark", Watermark),
                Menu("More", "gear", m(&[Background, Bates, RemoveMarks, ReplaceWords, Tool(T::EditObject), AttachToFile])),
            ],
            Group::Fill => vec![
                t("Add Text", T::Typewriter), t("Tick", T::Tick), t("Cross", T::Cross), t("Dot", T::Dot),
                Menu("Sign Yourself", "sign", vec![M::Signs, M::C(MySignature)]),
                Menu("Certificates", "certificate", m(&[SignDocument, CertifyDocument, ValidateAll, MyIds])),
            ],
            Group::Export => vec![
                C("Word", ExportWord), C("Excel", ExportExcel), C("Pictures", ExportImages), C("Text", ExportText), C("Web Page", ExportHtml), C("Markdown", ExportMarkdown),
            ],
            Group::Organize => vec![
                Menu("Insert", "insertpages", m(&[InsertPages, InsertBlank, InsertClipboard])),
                C("Extract", ExtractPages), C("Replace", ReplacePages), C("Delete", DeletePages), C("Rotate Left", RotateLeft), C("Rotate Right", RotateRight),
                C("Split", SplitDocument), Menu("More", "gear", m(&[DuplicatePages, CropPages, NumberPages])),
            ],
            Group::Comment => {
                let marks = [T::Note, T::Highlight, T::Underline, T::Strike, T::Replace, T::Insert, T::Typewriter, T::TextBox, T::Pencil, T::Eraser];
                let mut v: Vec<Item> = marks.map(|x| C("", Tool(x))).into();
                v.push(Menu("", "stamp", vec![M::Stamps, M::Sep, M::C(AddStamp)]));
                v.push(t("", T::AttachFile));
                v.push(Menu("", "rect", m(&[T::Line, T::Arrow, T::Rect, T::Oval, T::Polygon, T::PolyLine, T::Cloud, T::Callout].map(Tool))));
                v.push(C("", CommentsList));
                return (v, false);
            }
            Group::Scan => vec![C("Scan", Scan), C("Recognize Text", Ocr), C("Straighten and Clean", Straighten)],
            Group::Protect => vec![C("Encrypt", Password), C("Remove Security", RemovePassword), C("Hidden Details", Examine), C("Certify", CertifyDocument)],
            Group::Redact => vec![t("Mark for Redaction", T::Redact), C("Search and Redact", MarkText), C("Mark Pages", MarkPages), C("Apply", ApplyRedactions)],
            Group::Forms => vec![
                C("Find Fields", DetectFields), t("Select Fields", T::EditForm),
                Menu("Add a Field", "textfield", m(&[T::TextField, T::CheckBox, T::Radio, T::Combo, T::List, T::Button, T::SignField].map(Tool))),
                C("Properties", FieldProperties), C("Clear", ClearForm), Menu("Data", "export", m(&[ImportForm, ExportForm, FlattenForm])),
            ],
            Group::Stamp => vec![Menu("Stamp", "stamp", vec![M::Stamps]), C("Create a Stamp", AddStamp)],
            Group::Measure => vec![t("Distance", T::Distance), t("Perimeter", T::Perimeter), t("Area", T::Area)],
            Group::Combine | Group::Compare | Group::More => vec![],
        };
        (v, true)
    }
}

/// Begin with a group of tools.
pub fn open(s: &mut Shared, tab: Option<&Tab>, g: Group) {
    match g {
        Group::Combine => return s.cmds.push(Cmd::Combine),
        Group::Compare => return s.cmds.push(Cmd::Compare),
        Group::More => {
            s.place = Place::Tools;
            return;
        }
        Group::Create | Group::Scan => {}
        _ if tab.is_none() => return s.say("Open a document first.", false),
        _ => {}
    }
    s.place = if tab.is_some() { Place::File } else { Place::Home };
    let edit = s.edit_all;
    s.group = Some(g);
    if edit != (g == Group::Edit) {
        s.cmds.push(Cmd::EditPage);
    }
    if g == Group::Organize && tab.is_some_and(|t| t.panel != Some(Panel::Pages)) {
        s.cmds.push(Cmd::Panel(Panel::Pages));
    }
}

fn close(s: &mut Shared) {
    if s.edit_all {
        s.cmds.push(Cmd::EditPage);
    } else {
        s.cmds.push(Cmd::Tool(s.plain_tool()));
    }
    s.group = None;
}

/// The bars at the top and the tools at the right. Gives back what is left for the document.
pub fn around(app: &mut App, ui: &mut Ui, mut r: Rect) -> Rect {
    let mut top = |h: f32| {
        let q = Rect::from_min_size(r.min, vec2(r.width(), h));
        r.min.y += h;
        q
    };
    let q = top(TABS);
    app.part(ui, q, "modern tabs", tabs);
    if app.s.place == Place::Tools || app.tabs.is_empty() && app.s.group.is_none() {
        return r;
    }
    let file = app.s.place == Place::File;
    if file {
        let q = top(TOP);
        app.part(ui, q, "modern tools", |ui, app| toolbar(ui, &mut app.s, app.tabs.get_mut(app.now)));
    }
    if let Some(g) = app.s.group
        && (file || app.tabs.is_empty())
    {
        let q = top(TOP);
        app.part(ui, q, "modern group", |ui, app| group(ui, &mut app.s, app.tabs.get(app.now), g));
    }
    if !file || app.tabs.is_empty() {
        return r;
    }
    let wide = app.s.prefs.tool_list && r.width() > 760.;
    let edit = app.s.group == Some(Group::Edit);
    let w = EDGE + if app.s.group.is_none() && wide { LIST } else { RAIL } + if edit && wide { LIST } else { 0. };
    let q = Rect::from_min_max(pos2(r.max.x - w, r.min.y), r.max);
    r.max.x -= w;
    let e = Rect::from_min_size(q.min, vec2(EDGE, q.height()));
    app.part(ui, e, "modern edge", |ui, app| {
        if edge(ui, &app.s, wide, "Tools") {
            app.s.prefs.tool_list ^= true;
        }
    });
    let mut q = Rect::from_min_max(pos2(e.max.x, q.min.y), q.max);
    if edit && wide {
        let f = Rect::from_min_size(q.min, vec2(LIST, q.height()));
        q.min.x = f.max.x;
        app.part(ui, f, "modern format", format);
    }
    if app.s.group.is_none() && wide {
        app.part(ui, q, "modern list", list);
    } else {
        app.part(ui, q, "modern rail", rail);
    }
    r
}

/// A strip with a small arrow. `right` is where it points.
pub fn edge(ui: &mut Ui, s: &Shared, right: bool, name: &str) -> bool {
    let r = ui.max_rect();
    let resp = ui.interact(r, ui.scope_id().with("edge"), Sense::click());
    kit::told(&resp, egui::Role::Button, &format!("Show or Hide {name}"), false);
    let p = ui.painter();
    p.rect_filled(r, 0., if resp.hovered() { s.look.hot.0 } else { s.look.strip });
    let (c, k) = (r.center(), if right { 1. } else { -1. });
    p.add(egui::Shape::convex_polygon(vec![c + vec2(-2. * k, -4.), c + vec2(2.5 * k, 0.), c + vec2(-2. * k, 4.)], s.look.ink, Stroke::NONE));
    resp.on_hover_text(format!("Show or hide {}", name.to_lowercase())).clicked()
}

fn tabs(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    ui.painter().rect_filled(r, 0., app.s.look.strip);
    let mut x = r.min.x + 2.;
    for (name, place) in [("Home", Place::Home), ("Tools", Place::Tools)] {
        let q = Rect::from_min_size(pos2(x, r.min.y), vec2(60., r.height()));
        let b = ui.interact(q, ui.scope_id().with(name), Sense::click());
        let on = app.s.place == place || place == Place::Home && app.tabs.is_empty() && app.s.place == Place::File;
        kit::told(&b, egui::Role::Tab, name, on);
        if on || b.hovered() {
            ui.painter().rect_filled(q, 0., if on { app.s.look.panel } else { app.s.look.hot.0 });
        }
        ui.painter().text(q.center(), Align2::CENTER_CENTER, name, kit::font(13.5), app.s.look.text);
        if b.clicked() {
            app.finish_work();
            app.s.place = place;
        }
        x += 60.;
    }
    let mut left = r.max.x - 4.;
    for c in [Cmd::Preferences, Cmd::HelpPage] {
        left -= 32.;
        let q = Rect::from_min_size(pos2(left, r.min.y + 2.), vec2(30., r.height() - 4.));
        ui.scope_builder(UiBuilder::new().max_rect(q), |ui| button(ui, &mut app.s, None, c, q.size()));
    }
    let q = Rect::from_min_max(pos2(x + 8., r.min.y), pos2(left - 4., r.max.y));
    if !app.tabs.is_empty() && q.width() > 60. {
        ui.scope_builder(UiBuilder::new().max_rect(q), |ui| bars::tabs(ui, &mut app.s, &app.tabs, app.now));
    }
}

fn button(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>, c: Cmd, size: Vec2) {
    let icon = match c {
        Cmd::Find => "search",
        Cmd::DeletePages => "trash",
        c => c.icon(),
    };
    let b = kit::icon_button(ui, s, icon, size, is_on(tab, s, c), can(tab, s, c));
    let b = kit::hint(b, s, c);
    if b.clicked() {
        s.cmds.push(c);
    }
    if b.double_clicked() && matches!(c, Cmd::Tool(_)) {
        s.lock = true;
    }
}

/// Parts of the toolbar.
enum Part {
    C(Cmd),
    Pages,
    Zoom,
    Menu(&'static str, &'static str, Vec<M>),
    Sep,
}

fn toolbar(ui: &mut Ui, s: &mut Shared, mut tab: Option<&mut Tab>) {
    use Cmd::*;
    let r = ui.max_rect();
    let p = ui.painter().clone();
    p.rect_filled(r, 0., s.look.panel);
    hline(&p, r.x_range(), r.max.y - 1., s.look.edge);
    let cell = vec2(if r.width() > 1060. { 36. } else { 29. }, 32.);
    let row = |ui: &mut Ui, x: f32, w: f32, f: &mut dyn FnMut(&mut Ui)| {
        let q = Rect::from_min_size(pos2(x, r.min.y), vec2(w, TOP - 1.));
        ui.scope_builder(UiBuilder::new().id_salt(x.to_bits()).max_rect(q).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            f(ui)
        });
    };
    let left = [Save, AddBookmark, Print, Find, Undo, Redo];
    let lw = left.len() as f32 * cell.x;
    row(ui, r.min.x + 5., lw, &mut |ui| left.iter().for_each(|c| button(ui, s, tab.as_deref(), *c, cell)));
    let right = [ShowInFolder, Email];
    let rw = right.len() as f32 * cell.x;
    row(ui, r.max.x - 5. - rw, rw, &mut |ui| right.iter().for_each(|c| button(ui, s, tab.as_deref(), *c, cell)));

    let t = |t| Part::C(Tool(t));
    use self::Tool as T;
    let mut v = vec![
        Part::C(PreviousPage), Part::C(NextPage), Part::Pages, Part::Sep, t(T::Select), t(T::Hand), Part::C(ZoomOut), Part::C(ZoomIn), Part::Zoom,
        Part::Menu("Fit", "fitwidth", [FitWidth, FitPage, FitVisible, ActualSize].map(M::C).into()),
        Part::Menu("Page Display", "cont", [SinglePage, Continuous, TwoUp, TwoUpContinuous, CoverPage, SplitView, DarkPages, ReadMode, FullScreen].map(M::C).into()),
        Part::Sep, t(T::Note), t(T::Highlight), Part::Menu("Sign", "sign", vec![M::Signs, M::C(MySignature), M::C(SignDocument)]), Part::C(EditPage),
        Part::C(DeletePages), Part::C(RotateRight),
    ];
    let width = |s: &Shared, x: &Part| match x {
        Part::C(_) => cell.x,
        Part::Pages => 46. + s.nav_text,
        Part::Zoom => 84.,
        Part::Menu(..) => cell.x + 10.,
        Part::Sep => 17.,
    };
    let room = r.width() - lw - rw - 34.;
    // What has no room is still in the menus and in the list of tools.
    while v.iter().map(|x| width(s, x)).sum::<f32>() > room && v.len() > 3 {
        v.pop();
    }
    let w: f32 = v.iter().map(|x| width(s, x)).sum();
    let x = (r.center().x - w / 2.).clamp(r.min.x + lw + 12., (r.max.x - rw - 12. - w).max(r.min.x + lw + 12.));
    row(ui, x.floor(), w + 4., &mut |ui| {
        for x in &v {
            match x {
                Part::C(c) => button(ui, s, tab.as_deref(), *c, cell),
                Part::Pages => bars::page_box(ui, s, tab.as_deref_mut()),
                Part::Zoom => bars::zoom_box(ui, s, tab.as_deref_mut()),
                Part::Menu(name, icon, m) => {
                    let b = kit::icon_button(ui, s, icon, vec2(cell.x + 10., cell.y), false, tab.is_some());
                    kit::arrow_down(ui, pos2(b.rect.max.x - 6., b.rect.center().y), s.look.ink);
                    kit::told(&b, egui::Role::Button, name, false);
                    let b = b.on_hover_text(*name);
                    egui::Popup::menu(&b).show(|ui| kit::menu(ui, s, tab.as_deref(), m));
                }
                Part::Sep => {
                    let (q, _) = ui.allocate_exact_size(vec2(17., 24.), Sense::hover());
                    vline(ui.painter(), q.center().x.floor(), q.y_range(), s.look.hot_edge);
                }
            }
        }
    });
}

/// The bar of the group that is open.
fn group(ui: &mut Ui, s: &mut Shared, tab: Option<&Tab>, g: Group) {
    let r = ui.max_rect();
    let p = ui.painter().clone();
    p.rect_filled(r, 0., s.look.panel);
    hline(&p, r.x_range(), r.max.y - 1., s.look.edge);
    p.rect_filled(Rect::from_min_size(r.min, vec2(8., r.height() - 1.)), 0., g.color(s));
    let name = p.text(pos2(r.min.x + 17., r.center().y), Align2::LEFT_CENTER, g.title(), kit::strong(13.), s.look.text);
    let c = Rect::from_min_size(pos2(r.max.x - 74., r.min.y + 7.), vec2(62., 25.));
    let b = ui.interact(c, ui.scope_id().with("close group"), Sense::click());
    kit::told(&b, egui::Role::Button, "Close Tools", false);
    p.rect(c, 4., if b.hovered() { s.look.hot.0 } else { s.look.panel }, Stroke::new(1., s.look.weak), StrokeKind::Inside);
    p.text(c.center(), Align2::CENTER_CENTER, "Close", kit::strong(12.5), s.look.text);
    if b.clicked() {
        close(s);
    }
    let (items, words) = g.items();
    let wide = |t: &str, menu: bool| {
        let w = if t.is_empty() { 0. } else { p.layout_no_wrap(t.into(), kit::font(12.5), s.look.text).size().x };
        34. + w + if menu { 14. } else { 0. } + 6.
    };
    let sum = |words: bool| -> f32 {
        items.iter().map(|i| match i {
            Item::C(t, _) => wide(if words { t } else { "" }, false),
            Item::Menu(t, ..) => wide(if words { t } else { "" }, true),
        }).sum()
    };
    let (from, to) = (name.max.x + 14., c.min.x - 10.);
    let words = words && sum(true) <= to - from;
    let w = sum(words);
    let x = (r.center().x - w / 2.).clamp(from, (to - w).max(from)).floor();
    let q = Rect::from_min_max(pos2(x, r.min.y), pos2(to.max(x + 1.), r.max.y - 1.));
    ui.scope_builder(UiBuilder::new().max_rect(q).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.set_clip_rect(q.intersect(ui.clip_rect()));
        ui.spacing_mut().item_spacing.x = 6.;
        for i in &items {
            match i {
                Item::C(t, c) => {
                    let b = kit::label_button(ui, s, c.icon(), if words { t } else { "" }, 30., is_on(tab, s, *c), can(tab, s, *c), false);
                    let b = kit::hint(b, s, *c);
                    if b.clicked() {
                        s.cmds.push(*c);
                    }
                    if b.double_clicked() && matches!(c, Cmd::Tool(_)) {
                        s.lock = true;
                    }
                }
                Item::Menu(t, icon, m) => {
                    let b = kit::label_button(ui, s, icon, if words { t } else { "" }, 30., false, true, true);
                    let name = match (*t, *icon) {
                        ("", "stamp") => "Stamps",
                        ("", _) => "Drawing Tools",
                        (t, _) => t,
                    };
                    kit::told(&b, egui::Role::Button, name, false);
                    let b = b.on_hover_text(name);
                    egui::Popup::menu(&b).show(|ui| kit::menu(ui, s, tab, m));
                }
            }
        }
    });
}

/// The list of tools, or what fits the words in the field above it.
fn list(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    let App { s, tabs, now, .. } = app;
    let tab = tabs.get(*now);
    ui.painter().rect_filled(r, 0., s.look.panel);
    let f = Rect::from_min_size(r.min + vec2(12., 12.), vec2(r.width() - 24., 28.));
    let mut words = std::mem::take(&mut s.tool_words);
    let e = egui::TextEdit::singleline(&mut words).id(Id::unique("search tools")).hint_text("Search tools").margin(vec2(9., 6.)).desired_width(f.width() - 18.);
    let e = ui.put(f, e).accessible_name("Search tools");
    if e.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        words.clear();
    }
    let go = e.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let q = Rect::from_min_max(pos2(r.min.x, f.max.y + 10.), r.max);
    let found = if words.trim().is_empty() { None } else { Some(crate::settings::search(&words)) };
    if let (true, Some(c)) = (go, found.as_ref().and_then(|v| v.iter().find(|c| can(tab, s, **c)))) {
        s.cmds.push(*c);
        words.clear();
    }
    ui.scope_builder(UiBuilder::new().max_rect(q), |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match found {
            Some(v) => {
                if v.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(14.);
                        ui.weak("Nothing fits those words.");
                    });
                }
                for c in v.iter().take(40) {
                    let title = c.title().trim_end_matches('…');
                    let b = line(ui, s, title, c.icon(), s.look.ink, 30., can(tab, s, *c));
                    if kit::hint(b, s, *c).clicked() {
                        s.cmds.push(*c);
                        words.clear();
                    }
                }
            }
            None => {
                let h = (q.height() / Group::LISTED.len() as f32).clamp(29., 39.);
                for g in Group::LISTED {
                    let c = g.color(s);
                    if line(ui, s, g.title(), g.info().1, c, h, true).clicked() {
                        open(s, tab, g);
                    }
                }
            }
        });
    });
    s.tool_words = words;
}

fn line(ui: &mut Ui, s: &Shared, title: &str, icon: &str, color: Color32, h: f32, ok: bool) -> egui::Response {
    let (q, b) = ui.allocate_exact_size(vec2(ui.available_width(), h), if ok { Sense::click() } else { Sense::hover() });
    kit::told(&b, egui::Role::Button, title, false);
    let p = ui.painter();
    if ok && b.hovered() {
        p.rect_filled(q, 0., s.look.hot.0);
    }
    let k = if ok { 1. } else { 0.4 };
    s.icons.paint_in(p, icon, Rect::from_center_size(pos2(q.min.x + 26., q.center().y), vec2(22., 22.)), color.gamma_multiply(k));
    let g = kit::cut(p, title, kit::font(13.), q.width() - 54., s.look.text.gamma_multiply(k));
    p.galley(pos2(q.min.x + 47., q.center().y - g.size().y / 2.), g, s.look.text);
    b
}

/// The same tools as a narrow row of icons.
fn rail(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    let App { s, tabs, now, .. } = app;
    ui.painter().rect_filled(r, 0., s.look.panel);
    vline(ui.painter(), r.min.x, r.y_range(), s.look.edge);
    let h = (r.height() / Group::LISTED.len() as f32).clamp(24., 39.);
    for (i, g) in Group::LISTED.into_iter().enumerate() {
        let q = Rect::from_min_size(r.min + vec2(1., i as f32 * h), vec2(r.width() - 1., h));
        let b = ui.interact(q, ui.scope_id().with(g.title()), Sense::click());
        let on = s.group == Some(g);
        kit::told(&b, egui::Role::Button, g.title(), on);
        let c = g.color(s);
        if on || b.hovered() {
            ui.painter().rect_filled(q, 0., if on { c } else { s.look.hot.0 });
        }
        s.icons.paint_in(ui.painter(), g.info().1, Rect::from_center_size(q.center(), vec2(22., 22.)), if !on { c } else if c.r() as u32 + 2 * c.g() as u32 > 580 { Color32::from_gray(40) } else { Color32::WHITE });
        if b.on_hover_text(g.title()).clicked() {
            if on { close(s) } else { open(s, tabs.get(*now), g) }
        }
    }
}

/// Everything about the words or the picture that is being changed.
fn format(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    let App { s, tabs, now, .. } = app;
    ui.painter().rect_filled(r, 0., s.look.panel);
    let Some(t) = tabs.get_mut(*now) else { return };
    s.bar_area = r;
    let inner = r.shrink2(vec2(13., 10.));
    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(inner.width());
            let head = |ui: &mut Ui, s: &Shared, t: &str, first: bool| {
                if !first {
                    ui.add_space(8.);
                    let (q, _) = ui.allocate_exact_size(vec2(inner.width(), 1.), Sense::hover());
                    hline(ui.painter(), q.x_range(), q.min.y, s.look.edge);
                    ui.add_space(6.);
                }
                ui.label(egui::RichText::new(t).font(kit::strong(11.)));
                ui.add_space(3.);
            };
            head(ui, s, "FORMAT", true);
            if !crate::content_edit::format_words(ui, s, t) {
                ui.weak("Click words on the page to change their font, size, color and alignment.");
            }
            head(ui, s, "OBJECTS", false);
            if matches!(t.sel, crate::act::Sel::Items { .. }) {
                ui.horizontal_wrapped(|ui| crate::content_edit::options(ui, s, t));
            } else {
                ui.weak("Click a picture or shape to turn, replace or delete it. Click the frame around words to move them, also with the arrow keys.");
            }
            head(ui, s, "SCANNED DOCUMENTS", false);
            let ok = can(Some(t), s, Cmd::Ocr);
            if kit::push_if(ui, ok, "Recognize Text…").clicked() {
                s.cmds.push(Cmd::Ocr);
            }
            ui.add_space(4.);
            ui.checkbox(&mut s.prefs.boxes, "Show bounding boxes");
            head(ui, s, "NEXT ACTIONS", false);
            for g in [Group::Organize, Group::Fill, Group::Protect] {
                if line(ui, s, g.title(), g.info().1, s.look.ink, 28., true).clicked() {
                    open(s, Some(t), g);
                }
            }
        });
    });
}

/// The page with all tools.
pub fn centre(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    let App { s, tabs, now, .. } = app;
    ui.painter().rect_filled(r, 0., s.look.panel);
    const PARTS: [(&str, &[Group]); 4] = [
        ("Create & Edit", &[Group::Create, Group::Combine, Group::Edit, Group::Organize, Group::Export, Group::Scan]),
        ("Review", &[Group::Comment, Group::Stamp, Group::Measure, Group::Compare]),
        ("Forms & Signatures", &[Group::Fill, Group::Forms]),
        ("Protect", &[Group::Protect, Group::Redact]),
    ];
    ui.scope_builder(UiBuilder::new().max_rect(r.shrink2(vec2(26., 14.))), |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (t, v) in PARTS {
                ui.add_space(8.);
                ui.label(egui::RichText::new(t).font(kit::strong(14.)));
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8., 8.);
                    for g in v {
                        let (q, b) = ui.allocate_exact_size(vec2(128., 92.), Sense::click());
                        kit::told(&b, egui::Role::Button, g.title(), false);
                        let p = ui.painter();
                        p.rect_filled(q, 4., if b.hovered() { s.look.hot.0 } else { s.look.strip });
                        s.icons.paint_in(p, g.info().1, Rect::from_center_size(q.center() - vec2(0., 12.), vec2(34., 34.)), g.color(s));
                        p.text(pos2(q.center().x, q.max.y - 18.), Align2::CENTER_CENTER, g.title(), kit::font(12.5), s.look.text);
                        if b.clicked() {
                            open(s, tabs.get(*now), *g);
                        }
                    }
                });
            }
            ui.add_space(14.);
            if ui.button("Find a Tool…").clicked() {
                s.cmds.push(Cmd::Palette);
            }
        });
    });
}

/// The field for finding words, over the page.
pub fn find(ui: &mut Ui, s: &mut Shared, t: &mut Tab, area: Rect) {
    if !t.find.open || t.panel == Some(Panel::Search) {
        return;
    }
    let w = 330f32.min(area.width() - 30.);
    let q = Rect::from_min_size(pos2(area.max.x - w - 20., area.min.y + 8.), vec2(w, 40.));
    ui.interact(q, ui.scope_id().with("find over page"), Sense::click_and_drag());
    let p = ui.painter();
    p.rect_filled(q.translate(vec2(1., 2.)), 4., Color32::from_black_alpha(60));
    p.rect(q, 4., s.look.panel, Stroke::new(1., s.look.edge), StrokeKind::Inside);
    ui.scope_builder(UiBuilder::new().id_salt("find words").max_rect(q.shrink2(vec2(6., 4.))).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        bars::find_box(ui, s, Some(t), w - TOOL.x * 3. - 48.);
        if kit::icon_button(ui, s, "x", TOOL, false, true).on_hover_text("Close Find").clicked() {
            t.find.open = false;
        }
    });
}
