//! The window: what its parts share, and how one picture of it is put together.

use crate::modern;
use crate::act::Aim;
use crate::bars;
use crate::command::{Cmd, Tool, read_key};
use crate::dialogs::Dialog;
use crate::icons::Icons;
use crate::kit;
use crate::prefs::Prefs;
use crate::service::{Done, Job, Service, Tiles};
use crate::stamps::Which;
use crate::tab::Tab;
use crate::theme::{self, Look, hline};
use crate::words::{self, Words};
use egui::{Color32, CursorIcon, Event, Key, KeyboardShortcut, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};
use kurbo::Point;
use papermoth_core::outline::Target;
use papermoth_core::{Doc, Id};
use rustc_hash::{FxHashMap, FxHashSet};

/// What was cut or copied inside the program.
#[derive(Clone)]
pub enum Clip {
    Notes { doc: Doc, page: Id, ids: Vec<Id>, times: u32 },
    Pages { doc: Doc, pages: Vec<Id> },
    Items(crate::content_edit::Taken),
}

/// What all parts of the window can reach.
pub struct Shared {
    pub ctx: egui::Context,
    pub prefs: Prefs,
    pub look: Look,
    pub icons: Icons,
    pub tiles: Tiles,
    pub service: Service,
    pub words: std::cell::RefCell<Words>,
    /// Work for the threads, most urgent first.
    pub jobs: Vec<(i32, Job)>,
    /// Commands to run at the end of this frame.
    pub cmds: Vec<Cmd>,
    pub tool: Tool,
    pub lock: bool,
    /// Edit is on: a click takes words or a picture, whatever is there.
    pub edit_all: bool,
    /// In the modern look: what fills the window, the group of tools in use, the words in the field for tools.
    pub place: crate::modern::Place,
    pub group: Option<crate::modern::Group>,
    pub tool_words: String,
    pub tab_names: Vec<String>,
    pub tab_now: usize,
    pub page_text: String,
    /// Room for the number of pages in the toolbar.
    pub nav_text: f32,
    pub go_page: Option<String>,
    pub zoom_text: String,
    pub set_zoom: Option<f64>,
    pub find_again: bool,
    pub find_nth: usize,
    pub close_tab: Option<usize>,
    pub close_others: Option<usize>,
    pub move_tab: Option<(usize, usize)>,
    /// A text field of the window has the keyboard.
    pub typing: bool,
    /// A dialog is open.
    pub modal: bool,
    pub full_screen: bool,
    pub reading_mode: bool,
    /// The space bar is held: since when, whether the page was dragged with it, and whether it goes back.
    pub space: Option<(f64, bool, bool)>,
    pub grid: bool,
    pub rulers: bool,
    /// Time, place and count of the last press.
    pub clicks: (f64, Pos2, u8),
    /// Pages whose picture is ready in full.
    pub complete: FxHashSet<Id>,
    pub pressed_link: Option<(Id, Id, Pos2)>,
    pub crop_grab: Option<(usize, kurbo::Rect)>,
    pub last_ink: Option<(Id, Id, f64)>,
    pub last_radio: Option<(u64, String)>,
    pub stamp: Which,
    pub stamp_files: FxHashMap<String, Doc>,
    pub ask_attach: Option<(Id, Point)>,
    pub ask_image: Option<(Id, Option<kurbo::Rect>, Point)>,
    /// A picture of a page to replace (true) or to save.
    pub things: Option<(Id, usize, bool)>,
    /// The strip with the settings of tools, on the screen.
    pub bar_area: Rect,
    pub new_link: Option<(Id, Id)>,
    pub open_file: Option<(Id, Id)>,
    pub follow: Option<Target>,
    pub sign_place: Option<(Id, kurbo::Rect)>,
    pub sign_field: Option<(String, Id)>,
    /// The signature to come certifies the document.
    pub certify: bool,
    /// A drop-down list of a form that is open: page, field, widget, place.
    pub choose: Option<(usize, usize, Id, Pos2)>,
    pub next_field: Option<i32>,
    pub aim: Option<Aim>,
    pub aim_at: Point,
    pub toast: Option<(String, bool, f64)>,
    pub clip: Option<Clip>,
    /// The words that went to the clipboard with it.
    pub clip_words: String,
    /// The picture that went to the clipboard, and how large it is on the page.
    pub clip_shot: Option<crate::run::Shot>,
    pub pasted: Option<crate::run::Pasted>,
    /// Where dragged pages of another document go.
    pub paste_at: Option<usize>,
    /// Pages dragged from the thumbnails of a document.
    pub drag_pages: Option<(u64, Vec<usize>)>,
    /// Pages dropped on another document: to which, from which, which pages, and in front of which.
    pub dropped: Option<(u64, u64, Vec<usize>, usize)>,
    /// Dragged pages have been resting on the tab of this document since then.
    pub over_tab: Option<(u64, f64)>,
    /// The document that was in front before this one.
    pub before: Option<u64>,
    /// Two documents shown next to each other, left and right, by their numbers.
    pub pair: Option<(u64, u64)>,
    /// Both are in sight now.
    pub pair_on: bool,
    /// Show this document next to the one in front.
    pub show_beside: Option<usize>,
    /// Both move as one.
    pub together: bool,
    pub tied: Option<crate::view::Tied>,
    /// What is being drawn belongs to the document that is not in use.
    pub passive: bool,
    pub search: crate::panels::SearchAll,
    keys: (u64, Vec<(KeyboardShortcut, Cmd)>),
    pub app_pic: Option<egui::TextureHandle>,
    /// A file that was chosen for a link.
    pub picked_file: Option<String>,
    /// A picture or page chosen for a watermark or background.
    pub picked_doc: Option<(String, Doc)>,
    /// Files on their way into the list of a dialog.
    pub picked: Vec<crate::platform::Picked>,
    /// The open dialog takes files that are dropped.
    pub wants_files: bool,
    pub watch: crate::watch::Watch,
}

impl Shared {
    fn new(ctx: &egui::Context, prefs: Prefs) -> Self {
        let service = Service::new(ctx.clone());
        Self {
            watch: crate::watch::Watch::new(service.sender()),
            ctx: ctx.clone(),
            look: Look::of(&prefs),
            icons: Icons::default(),
            tiles: Tiles::default(),
            service,
            words: Default::default(),
            jobs: vec![],
            cmds: vec![],
            tool: if prefs.hand { Tool::Hand } else { Tool::Select },
            lock: false,
            edit_all: false,
            place: Default::default(),
            group: None,
            tool_words: String::new(),
            tab_names: vec![],
            tab_now: 0,
            page_text: String::new(),
            nav_text: 38.,
            go_page: None,
            zoom_text: String::new(),
            set_zoom: None,
            find_again: false,
            find_nth: 0,
            close_tab: None,
            close_others: None,
            move_tab: None,
            typing: false,
            modal: false,
            full_screen: false,
            reading_mode: false,
            space: None,
            grid: false,
            rulers: false,
            clicks: (-9., Pos2::ZERO, 0),
            complete: Default::default(),
            pressed_link: None,
            crop_grab: None,
            last_ink: None,
            last_radio: None,
            stamp: Which::Ready(0),
            stamp_files: Default::default(),
            ask_attach: None,
            ask_image: None,
            things: None,
            bar_area: Rect::NOTHING,
            new_link: None,
            open_file: None,
            follow: None,
            sign_place: None,
            sign_field: None,
            certify: false,
            choose: None,
            next_field: None,
            aim: None,
            aim_at: Point::ZERO,
            toast: None,
            clip: None,
            clip_words: String::new(),
            clip_shot: None,
            pasted: None,
            paste_at: None,
            drag_pages: None,
            dropped: None,
            over_tab: None,
            before: None,
            pair: None,
            pair_on: false,
            show_beside: None,
            together: true,
            tied: None,
            passive: false,
            search: Default::default(),
            keys: (1, vec![]),
            app_pic: None,
            picked_file: None,
            picked_doc: None,
            picked: vec![],
            wants_files: false,
            prefs,
        }
    }

    /// A line at the bottom of the window for a few seconds.
    pub fn say(&mut self, t: &str, bad: bool) {
        // The time counts from when it is first seen.
        self.toast = Some((t.into(), bad, f64::NAN));
        self.ctx.request_repaint();
    }

    /// One line of words in any script, ready to be drawn; cut off with dots when it is too long.
    pub fn piece(&self, p: &egui::Painter, t: &str, bold: bool, size: f32, width: f32, color: Color32) -> kit::Piece {
        if words::needs_us(t) {
            let (id, z) = self.words.borrow_mut().get(&self.ctx, t, bold, size, width.max(8.), 1, color);
            let up = papermoth_core::fonts::Font::pick(words::FACE, bold, false).ascent().min(1.);
            kit::Piece::picture(id, z, size * up as f32)
        } else {
            kit::Piece::galley(kit::cut(p, t, if bold { kit::strong(size) } else { kit::font(size) }, width, color), color)
        }
    }
    /// One line of words in any script.
    #[allow(clippy::too_many_arguments)]
    pub fn say_at(&self, p: &egui::Painter, at: Pos2, t: &str, bold: bool, size: f32, width: f32, color: Color32) {
        self.piece(p, t, bold, size, width, color).draw(p, at);
    }
    /// Words over several lines in any script.
    pub fn say_wrapped(&self, ui: &mut Ui, t: &str, width: f32, color: Color32) {
        if words::needs_us(t) {
            let (id, z) = self.words.borrow_mut().get(&self.ctx, t, false, 12.5, width, 60, color);
            ui.image((id, z));
        } else {
            ui.scope(|ui| {
                ui.set_max_width(width);
                ui.label(egui::RichText::new(t).size(12.5).color(color));
            });
        }
    }

    /// Back to the plain tool after a tool was used once, unless it is locked.
    pub fn tool_used(&mut self) {
        if !self.lock && !self.tool.stays() {
            self.tool = self.plain_tool();
        }
    }
    /// The tool that is there when no other is in use.
    pub fn plain_tool(&self) -> Tool {
        if self.edit_all { Tool::EditText } else if self.prefs.hand { Tool::Hand } else { Tool::Select }
    }
    pub fn tool_title(&self) -> &'static str {
        self.tool_title_of(self.tool)
    }
    pub fn tool_title_of(&self, t: Tool) -> &'static str {
        match t {
            Tool::Highlight => "Highlight",
            Tool::Underline => "Underline",
            Tool::Strike => "Cross Out",
            Tool::TextBox => "Text Box",
            t => Cmd::Tool(t).title(),
        }
    }

    /// The keys of all commands, longest combinations first.
    fn keys(&mut self) -> &[(KeyboardShortcut, Cmd)] {
        let mut h = 7u64;
        for (k, v) in &self.prefs.keys {
            for b in k.bytes().chain(v.bytes()) {
                h = h.wrapping_mul(1099511628211) ^ b as u64;
            }
        }
        if self.keys.0 != h {
            let mut v: Vec<(KeyboardShortcut, Cmd)> =
                Cmd::all().filter_map(|c| read_key(&self.prefs.key(c)).map(|k| (k, c))).collect();
            // Second keys that people know from other programs.
            for (k, c) in [
                ("Cmd++", Cmd::ZoomIn), ("Cmd+Y", Cmd::Redo), ("F3", Cmd::FindNext), ("Shift+F3", Cmd::FindPrevious), ("Cmd+PageUp", Cmd::PreviousPage),
                ("Cmd+PageDown", Cmd::NextPage), ("Cmd+N", Cmd::NewBlank), ("Delete", Cmd::Delete), ("Backspace", Cmd::Delete),
                ("Cmd+Home", Cmd::FirstPage), ("Cmd+End", Cmd::LastPage), ("Escape", Cmd::Escape),
            ] {
                if let Some(k) = read_key(k)
                    && !v.iter().any(|x| x.0 == k)
                {
                    v.push((k, c));
                }
            }
            let weight = |k: &KeyboardShortcut| {
                let m = k.modifiers;
                m.shift as u8 + m.alt as u8 + m.ctrl as u8 + m.command as u8
            };
            v.sort_by_key(|k| std::cmp::Reverse(weight(&k.0)));
            self.keys = (h, v);
        }
        &self.keys.1
    }
}

pub struct App {
    pub tabs: Vec<Tab>,
    pub now: usize,
    pub s: Shared,
    pub dialog: Option<Box<dyn Dialog>>,
    /// Dialogs that wait for the one in front.
    pub under: Vec<Box<dyn Dialog>>,
    /// Files that came while a dialog was there.
    pub later: std::collections::VecDeque<(crate::platform::Picked, Option<crate::files::Opened>)>,
    /// The title of the open dialog and the room its content takes.
    pub dialog_size: (String, Vec2),
    /// Files that were read for a dialog.
    pub waiting: Vec<(String, Doc)>,
    /// The menu is at the top of the screen, as on a Mac.
    pub native_menu: bool,
    pub quitting: bool,
    /// Nothing is left to ask, the window may close.
    pub leaving: bool,
    /// Files to open that are being read.
    pub opening: usize,
    pub saved_prefs: (f64, Prefs),
    pub last_backup: f64,
    pub started: web_time::Instant,
    /// The first window: it alone keeps the list of open files.
    pub first: bool,
    pub first_page: Option<std::time::Duration>,
    /// The window was looked for on the screens.
    #[cfg(not(target_arch = "wasm32"))]
    placed: bool,
    /// The strip with fonts and colors is shown.
    options: bool,
}

/// When the program began.
pub static BEGAN: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        papermoth_core::set_zone();
        let prefs = Prefs::load();
        let s = Shared::new(ctx, prefs.clone());
        theme::fonts(ctx, prefs.modern);
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            // The window decides itself how fast pages move.
            o.input_options.max_click_dist = 5.;
        });
        s.look.apply(ctx);
        papermoth_core::fonts::library_start();
        Self {
            tabs: vec![],
            now: 0,
            s,
            dialog: None,
            under: vec![],
            later: Default::default(),
            dialog_size: Default::default(),
            waiting: vec![],
            native_menu: false,
            quitting: false,
            leaving: false,
            opening: 0,
            saved_prefs: (0., prefs),
            last_backup: 0.,
            started: *BEGAN.get_or_init(web_time::Instant::now),
            first_page: None,
            first: true,
            #[cfg(not(target_arch = "wasm32"))]
            placed: false,
            options: false,
        }
    }

    /// The state in a few words, for tests.
    pub fn describe(&mut self) -> String {
        let toast = self.s.toast.as_ref().map_or(String::new(), |t| format!(" | says “{}”", t.0));
        let dialog = self.dialog.as_ref().map_or(String::new(), |d| format!(" | dialog “{}”", d.title()));
        let tool = self.s.tool;
        let Some(t) = self.tab() else { return format!("no document{toast}{dialog}") };
        let n = t.doc.page_count();
        let notes: usize = t.doc.page_ids().iter().map(|p| t.doc.annot_ids(*p).len()).sum();
        let v = t.view();
        let (page, percent) = (v.page + 1, v.percent() * 100.);
        format!(
            "{} | page {} of {n} | {:.0}% | {notes} annotations | {} fields | changed {} | tool {tool:?} | chosen {:?} | steps {:?} | {} pages picked{toast}{dialog}",
            t.name,
            page,
            percent,
            t.doc.form().fields.len(),
            t.is_dirty(),
            t.sel,
            t.undo.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            t.picked.len(),
        )
    }

    pub fn say(&mut self, t: &str, bad: bool) {
        self.s.say(t, bad);
    }
    pub fn tab(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.now)
    }
    /// The document in front together with everything shared.
    pub fn both(&mut self) -> Option<(&mut Tab, &mut Shared)> {
        self.tabs.get_mut(self.now).map(|t| (t, &mut self.s))
    }
    pub fn show_dialog(&mut self, d: impl Dialog + 'static) {
        if let Some(old) = self.dialog.replace(Box::new(d)) {
            self.under.push(old);
        }
    }

    /// One picture of the window.
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.s.ctx = ctx.clone();
        self.receive();
        self.open_waiting();
        self.dropped(&ctx);
        let (dark, flat) = (self.s.prefs.dark(), self.s.prefs.modern);
        let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
        if self.s.look.dark != dark || self.s.look.flat != flat || ctx.theme() != theme {
            if self.s.look.flat != flat {
                theme::fonts(&ctx, flat);
            }
            self.s.look = Look::of(&self.s.prefs);
            self.s.look.apply(&ctx);
            self.window_theme(&ctx);
            ctx.request_repaint();
        }
        self.s.icons.prepare(&ctx, self.s.look.dark, self.s.look.flat.then_some(self.s.look.ink));
        self.now = self.now.min(self.tabs.len().saturating_sub(1));
        self.s.tab_names = self.tabs.iter().map(|t| t.name.clone()).collect();
        self.s.tab_now = self.now;
        self.s.modal = self.dialog.is_some();
        self.s.typing = ctx.egui_wants_keyboard_input() || self.tabs.get(self.now).is_some_and(|t| t.act.editing());
        self.keys(&ctx);

        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0., self.s.look.desk);
        let plain = self.s.reading_mode || self.s.full_screen;
        let mut r = all;
        if !plain && flat {
            if self.s.prefs.show_menu && !self.native_menu {
                self.part(ui, top(&mut r, 22.), "menu", |ui, app| bars::menu_bar(ui, &mut app.s, app.tabs.get(app.now)));
            }
            r = modern::around(self, ui, r);
        }
        if !plain && !flat {
            if self.s.prefs.show_menu && !self.native_menu {
                self.part(ui, top(&mut r, 22.), "menu", |ui, app| bars::menu_bar(ui, &mut app.s, app.tabs.get(app.now)));
            }
            self.part(ui, top(&mut r, 33.), "tasks", |ui, app| bars::tasks(ui, &mut app.s, app.tabs.get(app.now)));
            if self.s.prefs.show_bars && !self.s.prefs.bars.is_empty() {
                let h = bars::toolbars_height(&self.s, r.width());
                self.part(ui, top(&mut r, h), "bars", |ui, app| bars::toolbars(ui, &mut app.s, app.tabs.get_mut(app.now)));
            }
        }
        // The first page and the page of tools have nothing to do with a document.
        let away = flat && !plain && self.s.place != modern::Place::File;
        if !plain {
            // It comes and goes only when no button of the mouse is held down, or the page would
            // move away below what is being pulled.
            if !ctx.input(|i| i.pointer.any_down()) {
                self.options = bars::wants_options(&self.s, self.tabs.get(self.now));
            }
            let pane = flat && self.s.group == Some(modern::Group::Edit) && self.s.prefs.tool_list && all.width() > 760.;
            if self.options && !self.tabs.is_empty() && !away && !(pane && self.s.edit_all) {
                self.part(ui, top(&mut r, 26.), "options", |ui, app| bars::options(ui, &mut app.s, app.tabs.get_mut(app.now)));
            }
            if self.tabs.len() > 1 && !flat {
                self.part(ui, top(&mut r, 25.), "tabs", |ui, app| bars::tabs(ui, &mut app.s, &app.tabs, app.now));
            }
            if !away && let Some(n) = crate::notice::find(self) {
                self.part(ui, top(&mut r, crate::notice::HEIGHT), "notice", |ui, app| crate::notice::show(ui, app, &n));
            }
            if !self.tabs.is_empty() && (!flat || !self.s.service.tasks.is_empty()) {
                let h = 21.;
                let b = Rect::from_min_max(pos2(r.min.x, r.max.y - h), r.max);
                r.max.y -= h;
                self.part(ui, b, "status", |ui, app| bars::status(ui, &mut app.s, app.tabs.get_mut(app.now)));
            }
            if self.tabs.iter().any(|t| t.reading.is_some()) {
                let b = Rect::from_min_max(pos2(r.min.x, r.max.y - crate::speak::HEIGHT), r.max);
                r.max.y = b.min.y;
                self.part(ui, b, "speak", crate::speak::bar);
            }
        }
        if away && self.s.place == modern::Place::Tools {
            self.part(ui, r, "all tools", modern::centre);
        } else if self.tabs.is_empty() || away {
            self.part(ui, r, "start", crate::start::show);
        } else {
            let mut side = self.s.prefs.show_side;
            if flat && !plain {
                let open = self.s.prefs.nav || self.tabs[self.now].panel.is_some();
                side = open;
                let q = Rect::from_min_max(r.min, pos2(r.min.x + modern::EDGE, r.max.y));
                r.min.x += modern::EDGE;
                self.part(ui, q, "left edge", |ui, app| {
                    if modern::edge(ui, &app.s, !open, "Panels") {
                        app.s.prefs.nav = !open;
                        app.tabs[app.now].panel = None;
                    }
                });
            }
            if !plain && side {
                let q = Rect::from_min_max(r.min, pos2(r.min.x + 33., r.max.y));
                r.min.x += 33.;
                self.part(ui, q, "strip", |ui, app| bars::strip(ui, &mut app.s, app.tabs.get(app.now)));
                if self.tabs[self.now].panel.is_some() {
                    let max = (r.width() - 160.).max(150.);
                    let w = self.s.prefs.side_width.clamp(130., max);
                    let q = Rect::from_min_max(r.min, pos2(r.min.x + w, r.max.y));
                    r.min.x += w;
                    self.part(ui, q, "side", crate::panels::show);
                    let grip = Rect::from_min_max(pos2(r.min.x - 3., r.min.y), pos2(r.min.x + 3., r.max.y));
                    let g = ui.interact(grip, ui.scope_id().with("side width"), Sense::drag()).on_hover_cursor(CursorIcon::ResizeColumn);
                    if g.dragged()
                        && let Some(p) = g.interact_pointer_pos()
                    {
                        self.s.prefs.side_width = (p.x - q.min.x).clamp(130., max);
                    }
                }
            }
            if !plain && self.tabs[self.now].list {
                let h = self.s.prefs.list_height.clamp(80., (r.height() - 120.).max(80.));
                let q = Rect::from_min_max(pos2(r.min.x, r.max.y - h), r.max);
                r.max.y -= h;
                self.part(ui, q, "list", crate::panels::comments);
                let grip = Rect::from_min_max(pos2(q.min.x, q.min.y - 3.), pos2(q.max.x, q.min.y + 3.));
                let g = ui.interact(grip, ui.scope_id().with("list height"), Sense::drag()).on_hover_cursor(CursorIcon::ResizeRow);
                if g.dragged()
                    && let Some(p) = g.interact_pointer_pos()
                {
                    self.s.prefs.list_height = (q.max.y - p.y).max(80.);
                }
            }
            self.pages(ui, r);
        }
        crate::panels::dragging(ui, &mut self.s);
        self.show_dialogs(&ctx);
        self.toast(ui, all);
        self.drop_hint(ui, all);
        crate::run::run(self);
        crate::signing::watch(self);
        crate::speak::watch(self);
        crate::watch::frame(self);
        if self.now < self.tabs.len() {
            let t = &mut self.tabs[self.now];
            if t.searching() {
                t.index_jobs(&mut self.s.jobs, 64);
                if !t.count_hits() {
                    self.s.ctx.request_repaint();
                }
            }
        }
        let jobs = std::mem::take(&mut self.s.jobs);
        self.s.service.want(jobs);
        self.s.tiles.tidy();
        self.keep_time();
        #[cfg(target_os = "macos")]
        crate::mac::frame(self);
        #[cfg(target_arch = "wasm32")]
        crate::web::frame(self);
    }

    /// The bar with the title belongs to the system; it follows the modern look.
    fn window_theme(&self, ctx: &egui::Context) {
        use egui::SystemTheme as T;
        let t = match (self.s.look.flat, self.s.look.dark) {
            (false, _) => T::SystemDefault,
            (true, true) => T::Dark,
            (true, false) => T::Light,
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(t));
    }

    /// Draw a part of the window into its place.
    pub fn part(&mut self, ui: &mut Ui, r: Rect, id: &str, f: impl FnOnce(&mut Ui, &mut App)) {
        ui.scope_builder(UiBuilder::new().id_salt(id).max_rect(r), |ui| {
            ui.set_clip_rect(r.intersect(ui.clip_rect()));
            f(ui, self);
        });
    }

    /// The document in front, or two next to each other.
    fn pages(&mut self, ui: &mut Ui, r: Rect) {
        let at = |id: u64| self.tabs.iter().position(|t| t.id == id);
        let both = self.s.pair.map(|(a, b)| at(a).zip(at(b)));
        if both == Some(None) {
            self.s.pair = None;
        }
        // Another document in front hides both for a while.
        let both = both.flatten().filter(|p| (p.0 == self.now || p.1 == self.now) && r.width() > 320.);
        self.s.pair_on = both.is_some();
        let area = match both {
            Some((a, b)) => self.two(ui, r, a, b),
            None => self.views(ui, self.now, r),
        };
        self.drop_here(ui, both);
        if self.first_page.is_none() && !self.s.complete.is_empty() {
            self.first_page = Some(self.started.elapsed());
        }
        let t = &mut self.tabs[self.now];
        let seen = t.views[t.focus.min(t.views.len() - 1)].seen.clone();
        crate::popup::show(ui, t, &mut self.s, &seen, area);
        if self.s.look.flat && !self.s.reading_mode && !self.s.full_screen {
            modern::find(ui, &mut self.s, t, area);
        }
        self.choose_list(ui);
        self.reading_bar(ui);
    }

    /// Two documents next to each other. Gives the place of the one in use.
    fn two(&mut self, ui: &mut Ui, r: Rect, a: usize, b: usize) -> Rect {
        const BAR: f32 = 21.;
        const HEAD: f32 = 22.;
        let id = ui.scope_id().with("two documents");
        let f: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.5);
        let x = (r.min.x + (r.width() - BAR) * f).floor();
        let halves = [(a, Rect::from_min_max(r.min, pos2(x, r.max.y))), (b, Rect::from_min_max(pos2(x + BAR, r.min.y), r.max))];
        // A press makes a document the one that menus and tools are for.
        let (at, pressed) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.any_pressed()));
        if let Some(p) = at.filter(|_| pressed && !self.s.modal)
            && ui.ctx().layer_id_at(p).is_none_or(|l| l == ui.layer_id())
            && let Some((i, _)) = halves.iter().find(|h| h.0 != self.now && h.1.contains(p))
        {
            self.go_tab(*i);
        }
        let mut area = r;
        for (k, (i, q)) in halves.into_iter().enumerate() {
            let on = i == self.now;
            let head = Rect::from_min_size(q.min, vec2(q.width(), HEAD));
            let p = ui.painter().with_clip_rect(head.intersect(ui.clip_rect()));
            theme::shade(&p, head, if on { self.s.look.on } else { self.s.look.bar });
            theme::hline(&p, head.x_range(), head.max.y - 1., self.s.look.edge);
            let t = &self.tabs[i];
            let name = if t.is_dirty() { format!("{} *", t.name) } else { t.name.clone() };
            let left = head.width() - if k == 1 { 34. } else { 14. };
            self.s.piece(&p, &name, on, 12., left, self.s.look.text).middle(&p, head.min.x + 8., head.center().y);
            if k == 1 {
                let c = Rect::from_min_size(pos2(head.max.x - 23., head.min.y + 1.), vec2(20., 20.));
                ui.scope_builder(UiBuilder::new().id_salt("one again").max_rect(c), |ui| {
                    if kit::icon_button(ui, &self.s, "x", vec2(20., 19.), false, true).on_hover_text("Back to one document. Both stay open").clicked() {
                        self.s.cmds.push(Cmd::SideBySide);
                    }
                });
            }
            let body = Rect::from_min_max(pos2(q.min.x, head.max.y), q.max);
            self.s.passive = !on;
            let mut got = body;
            ui.scope_builder(UiBuilder::new().id_salt(("document", k)).max_rect(body), |ui| got = self.views(ui, i, body));
            self.s.passive = false;
            if on {
                area = got;
            }
        }
        let bar = Rect::from_min_max(pos2(x, r.min.y), pos2(x + BAR, r.max.y));
        ui.painter().rect_filled(bar, 0., self.s.look.strip);
        for x in [bar.min.x, bar.max.x - 1.] {
            theme::vline(ui.painter(), x, bar.y_range(), self.s.look.edge);
        }
        let g = ui.interact(bar, id.with("bar"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeColumn);
        if let Some(p) = g.interact_pointer_pos().filter(|_| g.dragged()) {
            let f = (p.x - BAR / 2. - r.min.x) / (r.width() - BAR);
            ui.data_mut(|d| d.insert_temp(id, f.clamp(0.15, 0.85)));
        }
        if g.double_clicked() {
            ui.data_mut(|d| d.insert_temp(id, 0.5f32));
        }
        let c = Rect::from_min_size(bar.min + vec2(1., HEAD + 3.), vec2(BAR - 2., 24.));
        ui.scope_builder(UiBuilder::new().id_salt("together").max_rect(c), |ui| {
            let b = kit::icon_button(ui, &self.s, "link", c.size(), self.s.together, true);
            if b.on_hover_text("Scroll Together\nBoth documents move as one. Hold Alt to move only one of them.").clicked() {
                self.s.cmds.push(Cmd::ScrollTogether);
            }
        });
        self.tie(ui.ctx(), a, b);
        area
    }

    /// Let one of two documents follow the other.
    fn tie(&mut self, ctx: &egui::Context, a: usize, b: usize) {
        if !self.s.together || a == b {
            self.s.tied = None;
            return;
        }
        let alone = ctx.input(|i| i.modifiers.alt);
        let key = (self.tabs[a].id, self.tabs[b].id);
        let last = self.s.tied.take().filter(|t| t.key == key);
        let place = |s: &Self, i: usize| {
            let t = &s.tabs[i];
            t.views[t.focus.min(t.views.len() - 1)].place()
        };
        let (Some(pa), Some(pb)) = (place(self, a), place(self, b)) else { return };
        let mut by = last.as_ref().map_or(pb.at - pa.at, |l| l.by);
        if let Some(l) = &last {
            let (ma, mb) = (pa != l.at.0, pb != l.at.1);
            let b_leads = mb && !ma || (ma == mb || l.again) && self.now == b;
            if alone && (ma || mb) {
                by = pb.at - pa.at;
            } else if ma || mb || l.again {
                let (i, to, by) = if b_leads { (a, pb, -by) } else { (b, pa, by) };
                self.tabs[i].view().go_along(&to, by);
                ctx.request_repaint();
            }
        }
        if let (Some(a), Some(b)) = (place(self, a), place(self, b)) {
            // Pages laid out anew stand right only after they were drawn once more.
            let again = a.shape() != b.shape();
            self.s.tied = Some(crate::view::Tied { key, by, at: (a, b), again });
        }
    }

    /// Pages dragged out of another document go in where they are dropped.
    fn drop_here(&mut self, ui: &Ui, both: Option<(usize, usize)>) {
        let Some((from, pages)) = self.s.drag_pages.clone() else { return };
        let (at, up) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_released()));
        let Some(m) = at else { return };
        let (a, b) = both.unwrap_or((self.now, self.now));
        for t in [a, b].iter().map(|i| &self.tabs[*i]).filter(|t| t.id != from).take(1) {
            let v = &t.views[t.focus.min(t.views.len() - 1)];
            let Some(p) = v.page_near(m).filter(|_| v.area.contains(m)) else { return };
            let after = m.y > p.rect.center().y;
            let y = if after { p.rect.max.y + 2. } else { p.rect.min.y - 5. };
            let line = Rect::from_min_size(pos2(p.rect.min.x, y.clamp(v.area.min.y, v.area.max.y - 4.)), vec2(p.rect.width(), 3.));
            ui.painter().with_clip_rect(v.area).rect_filled(line, 0., self.s.look.accent);
            if up {
                self.s.dropped = Some((t.id, from, pages.clone(), p.index + after as usize));
            }
        }
    }

    /// One document, perhaps in two halves. Gives the place left for its pages.
    fn views(&mut self, ui: &mut Ui, now: usize, mut r: Rect) -> Rect {
        let n = self.tabs[now].views.len();
        if self.s.rulers && !self.s.reading_mode && !self.s.full_screen {
            r = crate::view::rulers(ui, &mut self.s, &self.tabs[now], r);
        }
        let area = r;
        if n > 1 {
            // Two places of one document, one above the other.
            let id = ui.scope_id().with(("split", self.tabs[now].id));
            let f: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.5);
            let y = (r.min.y + r.height() * f).floor();
            let a = Rect::from_min_max(r.min, pos2(r.max.x, y - 3.));
            let b = Rect::from_min_max(pos2(r.min.x, y + 3.), r.max);
            for (i, q) in [a, b].into_iter().enumerate() {
                self.part(ui, q, if i == 0 { "view a" } else { "view b" }, |ui, app| {
                    crate::view::show(ui, &mut app.tabs[now], &mut app.s, i);
                    if app.tabs[now].focus == i {
                        ui.painter().rect_stroke(q, 0., Stroke::new(1., app.s.look.accent), StrokeKind::Inside);
                    }
                });
            }
            let bar = Rect::from_min_max(pos2(r.min.x, y - 3.), pos2(r.max.x, y + 3.));
            theme::shade(ui.painter(), bar, self.s.look.bar);
            let g = ui.interact(bar, id.with("bar"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeRow);
            if let Some(p) = g.interact_pointer_pos().filter(|_| g.dragged()) {
                ui.data_mut(|d| d.insert_temp(id, ((p.y - r.min.y) / r.height()).clamp(0.12, 0.88)));
            }
            if g.double_clicked() {
                self.s.cmds.push(Cmd::SplitView);
            }
        } else {
            self.part(ui, r, "view", |ui, app| crate::view::show(ui, &mut app.tabs[now], &mut app.s, 0));
        }
        area
    }

    /// In reading mode and on the full screen, a small bar at the bottom while the mouse moves.
    fn reading_bar(&mut self, ui: &mut Ui) {
        if !(self.s.reading_mode || self.s.full_screen) {
            return;
        }
        let ctx = ui.ctx().clone();
        let id = egui::Id::unique("reading bar");
        let (idle, at) = ctx.input(|i| (i.pointer.time_since_last_movement(), i.pointer.hover_pos()));
        let over = ctx.memory(|m| m.area_rect(id)).zip(at).is_some_and(|(r, p)| r.contains(p));
        if idle > 2.5 && !over {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        egui::Area::new(id).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_BOTTOM, vec2(0., -18.)).show(&ctx, |ui| {
            let look = self.s.look.clone();
            egui::Frame::NONE.fill(look.bar.1).stroke(Stroke::new(1., look.edge)).inner_margin(5.).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let t = self.tabs.get(self.now);
                    let s = &mut self.s;
                    kit::command(ui, s, t, Cmd::PreviousPage);
                    if let Some(t) = t {
                        let n = format!("{} / {}", t.views[t.focus].page + 1, t.doc.page_count());
                        if kit::label_button(ui, s, "", &n, 24., false, true, false).on_hover_text("Go to a page").clicked() {
                            s.cmds.push(Cmd::GoToPage);
                        }
                    }
                    kit::command(ui, s, t, Cmd::NextPage);
                    kit::sep(ui, s, 24.);
                    for c in [Cmd::ZoomOut, Cmd::ZoomIn, Cmd::FitPage, Cmd::FitWidth] {
                        kit::command(ui, s, t, c);
                    }
                    kit::sep(ui, s, 24.);
                    kit::command(ui, s, t, Cmd::DarkPages);
                    kit::sep(ui, s, 24.);
                    if kit::label_button(ui, s, "", "Show Menus and Tools", 24., false, true, false).clicked() {
                        s.cmds.push(if s.full_screen { Cmd::FullScreen } else { Cmd::ReadMode });
                    }
                });
            });
        });
    }

    /// The open drop-down list of a form.
    fn choose_list(&mut self, ui: &mut Ui) {
        let Some((page, field, widget, _)) = self.s.choose else { return };
        let t = &mut self.tabs[self.now];
        let form = t.form();
        let at = t.views[t.focus].at(page).copied();
        let (Some(f), Some(at)) = (form.fields.get(field), at) else {
            self.s.choose = None;
            return;
        };
        let Some(w) = f.widgets.iter().find(|w| w.id == widget) else { return };
        let r = at.out_rect(w.rect);
        let id = egui::Id::unique(("choose", widget));
        let mut done = None;
        let mut open = true;
        let a = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(r.left_bottom()).show(ui.ctx(), |ui| {
            egui::Frame::NONE.fill(self.s.look.field).stroke(Stroke::new(1., self.s.look.edge)).show(ui, |ui| {
                ui.set_min_width(r.width());
                egui::ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for o in &f.options {
                        let on = f.value.contains(&o.0);
                        let (q, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(r.width()), 21.), Sense::click());
                        kit::told(&resp, egui::Role::Button, &o.1, on);
                        if on || resp.hovered() {
                            ui.painter().rect_filled(q, 0., if resp.hovered() { self.s.look.pick } else { self.s.look.on.1 });
                        }
                        let c = self.s.look.text;
                        self.s.say_at(ui.painter(), q.min + vec2(5., 3.), &o.1, false, 12.5, q.width() - 8., c);
                        if resp.clicked() {
                            done = Some(o.0.clone());
                        }
                    }
                });
            })
        });
        if ui.input(|i| i.pointer.any_pressed()) && !a.response.contains_pointer() && !ui.input(|i| i.pointer.interact_pos().is_some_and(|p| r.contains(p))) {
            open = false;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            open = false;
        }
        if let Some(v) = done {
            t.fill(field, vec![v]);
            open = false;
        }
        if !open {
            self.s.choose = None;
        }
    }

    /// What was finished in the background.
    fn receive(&mut self) {
        for d in self.s.service.finished() {
            match d {
                Done::Tile(k, img) => {
                    let ctx = self.s.ctx.clone();
                    self.s.tiles.put(&ctx, k, img);
                }
                Done::Text(tab, page, rev, t, sc) => {
                    if let Some(x) = self.tabs.iter_mut().find(|x| x.id == tab) {
                        x.put_text(page, (rev, t, sc));
                    }
                }
                Done::Index(tab, page, rev, f) => {
                    if let Some(x) = self.tabs.iter_mut().find(|x| x.id == tab) {
                        x.put_folded(page, rev, f);
                    }
                }
                Done::After(f) => f(self),
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            self.s.space = None;
            return;
        }
        let typing = self.s.typing;
        let letters = self.s.prefs.letters;
        if !typing && let Some((t, s)) = self.both() {
            crate::act::stretch(ctx, t, s);
        }
        // Arrows move what is chosen, or a page that is wider than the window, before they turn pages.
        let (steers, sides) = self.tab().map_or((false, [false; 2]), |t| (crate::act::steers(t), t.view().more_at_sides()));
        let mut run = vec![];
        let mut pasted = None;
        let keys = self.s.keys().to_vec();
        ctx.input_mut(|i| {
            if !typing {
                // Copying and pasting come as events of their own.
                i.events.retain(|e| {
                    let c = match e {
                        Event::Copy => Cmd::Copy,
                        Event::Cut => Cmd::Cut,
                        Event::Paste(t) => {
                            pasted = Some(crate::run::Pasted::Text(t.clone()));
                            Cmd::Paste
                        }
                        Event::PasteImage(p) => {
                            let px = p.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                            pasted = Some(crate::run::Pasted::Picture(p.width(), p.height(), px));
                            Cmd::Paste
                        }
                        _ => return true,
                    };
                    run.push(c);
                    false
                });
            }
            for (k, c) in &keys {
                let m = k.modifiers;
                let plain = !(m.command || m.ctrl || m.alt || m.mac_cmd);
                let function = matches!(
                    k.logical_key,
                    Key::F1 | Key::F2 | Key::F3 | Key::F4 | Key::F5 | Key::F6 | Key::F7 | Key::F8 | Key::F9 | Key::F10 | Key::F11 | Key::F12
                );
                if typing && !function {
                    let own = matches!(c, Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::SelectAll | Cmd::Undo | Cmd::Redo | Cmd::Delete | Cmd::PreviousView | Cmd::NextView | Cmd::FirstPage | Cmd::LastPage);
                    if plain || own {
                        continue;
                    }
                }
                if matches!(c, Cmd::Cut | Cmd::Copy | Cmd::Paste) && !cfg!(target_arch = "wasm32") && !typing {
                    // Already taken from the events above.
                    i.consume_shortcut(k);
                    continue;
                }
                if !letters && plain && matches!(c, Cmd::Tool(_)) {
                    continue;
                }
                let kept = match k.logical_key {
                    Key::ArrowLeft => steers || sides[0],
                    Key::ArrowRight => steers || sides[1],
                    Key::ArrowUp | Key::ArrowDown => steers,
                    _ => false,
                };
                if plain && kept {
                    continue;
                }
                if i.consume_shortcut(k) {
                    run.push(*c);
                }
            }
        });
        if typing {
            self.s.space = None;
        } else {
            self.move_by_keys(ctx, steers);
        }
        if pasted.is_some() {
            self.s.pasted = pasted;
        }
        self.s.cmds.extend(run);
    }

    /// Arrows scroll by a little; Page Up, Page Down and the space bar go by a window, as in every reader.
    fn move_by_keys(&mut self, ctx: &egui::Context, steers: bool) {
        let Some(t) = self.tabs.get_mut(self.now) else { return };
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        let (mut windows, by, now, on, back, held) = ctx.input_mut(|i| {
            let mut n = |m, k| i.count_and_consume_key(m, k) as f64;
            let windows = n(none, Key::PageDown) - n(none, Key::PageUp);
            let by = if steers { (0., 0.) } else { (n(none, Key::ArrowRight) - n(none, Key::ArrowLeft), n(none, Key::ArrowDown) - n(none, Key::ArrowUp)) };
            let (back, on) = (n(shift, Key::Space) > 0., n(none, Key::Space) > 0.);
            (windows, by, i.time, on, back, i.key_down(Key::Space))
        });
        // While the space bar is held the page can be dragged by hand, so it only counts when it is let go.
        if (on || back) && self.s.space.is_none() {
            self.s.space = Some((now, false, back));
        }
        if let Some((_, used, _)) = &mut self.s.space {
            *used |= ctx.input(|i| i.pointer.any_down());
        }
        if !held && let Some((since, used, back)) = self.s.space.take() && !used && now - since < 0.5 {
            windows += if back { -1. } else { 1. };
        }
        let v = t.view();
        if windows != 0. {
            v.go_on(windows, self.s.prefs.smooth, now);
        }
        if by != (0., 0.) {
            v.glide_by((by.0 * 48., by.1 * 48.), self.s.prefs.smooth, now);
        }
        if windows != 0. || by != (0., 0.) {
            ctx.request_repaint();
        }
    }

    fn dropped(&mut self, ctx: &egui::Context) {
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        if files.is_empty() {
            return;
        }
        crate::platform::from_drop(self, files, |app, v| app.let_fall(v));
    }
    /// Files that were let go over the window: a dialog that wants files gets them, else they are opened.
    pub fn let_fall(&mut self, v: Vec<crate::platform::Picked>) {
        if v.is_empty() {
            return;
        }
        if self.s.wants_files {
            self.s.picked.extend(v);
        } else if self.dialog.is_none() {
            self.took(v);
        } else {
            self.say("Close the window in front first, then drop the file again.", false);
        }
    }

    /// A frame around the window while files are held over it.
    fn drop_hint(&mut self, ui: &mut Ui, all: Rect) {
        let n = ui.input(|i| i.raw.hovered_files.len());
        if n == 0 || self.dialog.is_some() && !self.s.wants_files {
            return;
        }
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drop hint")));
        p.rect(all, 0., Color32::from_rgba_unmultiplied(40, 100, 200, 26), Stroke::new(3., self.s.look.accent), StrokeKind::Inside);
        let what = if self.s.wants_files { "add" } else { "open" };
        let t = if n == 1 { format!("Let go to {what} this file") } else { format!("Let go to {what} {n} files") };
        let g = p.layout_no_wrap(t, kit::strong(16.), Color32::WHITE);
        let q = Rect::from_center_size(all.center(), g.size() + vec2(32., 18.));
        p.rect_filled(q, 0., Color32::from_black_alpha(190));
        p.galley(q.center() - g.size() / 2., g, Color32::WHITE);
    }

    fn toast(&mut self, ui: &mut Ui, all: Rect) {
        let Some((t, bad, at)) = self.s.toast.clone() else { return };
        let now = ui.input(|i| i.time);
        let at = if at.is_nan() { now } else { at };
        self.s.toast = Some((t.clone(), bad, at));
        let life = if bad { 7. } else { 3.5 } + t.len() as f64 * 0.02;
        if now - at > life {
            self.s.toast = None;
            return;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("toast")));
        let g = if words::needs_us(&t) {
            let (id, z) = self.s.words.borrow_mut().get(&self.s.ctx, &t, false, 13., 520., 6, Color32::WHITE);
            kit::Piece::picture(id, z, 0.)
        } else {
            kit::Piece::galley(p.layout(t, kit::font(13.), Color32::WHITE, 520.), Color32::WHITE)
        };
        let size = g.size + vec2(28., 14.);
        let q = Rect::from_min_size(pos2(all.center().x - size.x / 2., all.max.y - size.y - 40.), size);
        p.rect_filled(q.translate(vec2(2., 3.)), 0., Color32::from_black_alpha(60));
        p.rect_filled(q, 0., Color32::from_rgb(46, 50, 56));
        p.rect_filled(Rect::from_min_size(q.min, vec2(4., q.height())), 0., if bad { Color32::from_rgb(224, 74, 60) } else { Color32::from_rgb(96, 170, 96) });
        g.draw(&p, q.min + vec2(16., 7.));
    }

    fn show_dialogs(&mut self, ctx: &egui::Context) {
        self.s.wants_files = false;
        let Some(mut d) = self.dialog.take() else {
            self.s.picked.clear();
            return;
        };
        let look = self.s.look.clone();
        let title = d.title();
        let w = d.width();
        let mut close = false;
        // In a small window a big dialog can be scrolled; its buttons must never be out of reach.
        let room = ctx.content_rect().size() - vec2(16., 60.);
        let same = self.dialog_size.0 == title;
        let big = [w > room.x, same && self.dialog_size.1.y > room.y];
        // The title reaches over everything below it, also when that needs more than planned.
        let over = if same { self.dialog_size.1.x.max(w) } else { w };
        let mut size = Vec2::ZERO;
        let m = egui::Modal::new(egui::Id::unique("dialog"))
            .backdrop_color(Color32::from_black_alpha(60))
            .frame(egui::Frame::NONE.fill(look.panel).stroke(Stroke::new(1., look.edge)).shadow(egui::Shadow {
                offset: [0, 5],
                blur: 22,
                spread: 0,
                color: Color32::from_black_alpha(100),
            }))
            .show(ctx, |ui| {
                let full = w;
                let w = w.min(room.x);
                ui.set_width(w);
                let (h, _) = ui.allocate_exact_size(vec2(over.min(room.x), 27.), Sense::hover());
                theme::shade(ui.painter(), h, look.bar);
                hline(ui.painter(), h.x_range(), h.max.y - 1., look.edge);
                ui.painter().text(h.min + vec2(12., 13.), egui::Align2::LEFT_CENTER, &title, kit::strong(13.), look.text);
                let c = Rect::from_center_size(pos2(h.max.x - 15., h.center().y), vec2(17., 17.));
                let x = ui.interact(c, ui.scope_id().with("close"), Sense::click());
                kit::told(&x, egui::Role::Button, "Close", false);
                if x.hovered() {
                    ui.painter().rect(c, 1., look.hot.1, Stroke::new(1., look.hot_edge), StrokeKind::Inside);
                }
                for v in [vec2(3.5, 3.5), vec2(3.5, -3.5)] {
                    ui.painter().line_segment([c.center() - v, c.center() + v], Stroke::new(1.5, look.text));
                }
                close |= x.clicked();
                let mut inside = |ui: &mut Ui| {
                    let r = egui::Frame::NONE.inner_margin(egui::Margin { left: 14, right: 14, top: 10, bottom: 12 }).show(ui, |ui| {
                        ui.set_width(full - 28.);
                        close |= d.show(ui, self);
                    });
                    size = r.response.rect.size();
                };
                if big[0] || big[1] {
                    egui::ScrollArea::new(big).id_salt("dialog").max_height(room.y).max_width(w).show(ui, inside);
                } else {
                    inside(ui);
                }
            });
        if !same || self.dialog_size.1 != size {
            self.dialog_size = (title, size);
            ctx.request_repaint();
        }
        // A click beside a dialog does nothing: what was typed into it must not get lost.
        let escape = m.is_top_modal && !m.any_popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        if escape || m.response.should_close() {
            close |= d.can_escape();
        }
        if close {
            d.closed(self);
            if self.dialog.is_none() {
                self.dialog = self.under.pop();
            }
        } else if self.dialog.is_none() {
            self.dialog = Some(d);
        } else {
            // Another question came up; this one waits behind it.
            self.under.push(d);
        }
    }

    /// As if Escape had been pressed until no dialog is left. Some do not let go of what is in them.
    pub fn shut_dialogs(&mut self) {
        while let Some(d) = self.dialog.take() {
            if !d.can_escape() {
                self.dialog = Some(d);
                return;
            }
            d.closed(self);
            if self.dialog.is_some() {
                // It asks something in turn.
                return;
            }
            self.dialog = self.under.pop();
        }
    }

    /// What goes on when nobody can see the window: it is covered, minimized or hidden, and no picture is made.
    pub fn behind(&mut self, ctx: &egui::Context) {
        let (close, hidden) = ctx.input(|i| (i.viewport().close_requested(), i.viewport().visible() == Some(false)));
        if close && !self.leaving {
            // The button of the window, the task bar or the end of the session: first comes unsaved work.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.s.cmds.push(crate::command::Cmd::Quit);
        }
        if !hidden {
            return;
        }
        self.s.ctx = ctx.clone();
        self.receive();
        crate::speak::watch(self);
        crate::watch::frame(self);
        self.keep_time();
        if self.s.cmds.contains(&crate::command::Cmd::Quit) {
            self.shut_dialogs();
            self.finish_work();
            if self.dialog.is_none() && !self.tabs.iter().any(|t| t.is_dirty() || t.saving) {
                self.s.cmds.clear();
                self.quit();
            }
        }
        // Whatever else is asked for needs somebody who sees it.
        if !self.s.cmds.is_empty() {
            forward(ctx);
        }
    }

    /// Remember where the window is, for the next start.
    #[cfg(not(target_arch = "wasm32"))]
    fn keep_window(&mut self) {
        let (at, size, big, other) = self.s.ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect.map(|r| r.min), i.content_rect().size(), v.maximized == Some(true), v.minimized == Some(true) || v.fullscreen == Some(true) || i.pointer.any_down())
        });
        if !self.first || other {
            return;
        }
        self.s.prefs.maximized = big;
        if !big && size.x > 100. && size.y > 100. {
            // Some systems do not tell where a window is.
            let p = at.unwrap_or_default();
            self.s.prefs.window = Some([p.x, p.y, size.x, size.y].map(f32::round));
        }
    }

    /// Now and then: keep settings, and a copy of unsaved work.
    fn keep_time(&mut self) {
        let now = self.started.elapsed().as_secs_f64();
        if now - self.saved_prefs.0 > 3. {
            self.saved_prefs.0 = now;
            if self.saved_prefs.1 != self.s.prefs {
                self.saved_prefs.1 = self.s.prefs.clone();
                let p = self.s.prefs.clone();
                crate::platform::spawn(move || p.save());
            }
        }
        if now - self.last_backup > 45. {
            self.last_backup = now;
            self.keep_recovery();
        }
        if self.tabs.iter().any(|t| t.is_dirty()) {
            self.s.ctx.request_repaint_after(std::time::Duration::from_secs(20));
        }
    }
}

/// Bring the window to the front, wherever it is.
pub fn forward(ctx: &egui::Context) {
    #[cfg(target_os = "macos")]
    if crate::mac::hidden() {
        return;
    }
    #[cfg(target_os = "macos")]
    if !crate::platform::pretend::on() {
        crate::mac::forward();
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

fn top(r: &mut Rect, h: f32) -> Rect {
    let q = Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + h));
    r.min.y += h;
    q
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.behind(ctx);
    }
    #[cfg(target_arch = "wasm32")]
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn ui(&mut self, ui: &mut Ui, f: &mut eframe::Frame) {
        // A window that was last on a screen that is gone comes to the main one.
        if !std::mem::replace(&mut self.placed, true)
            && let Some(w) = f.winit_window()
            && let Ok(p) = w.outer_position()
        {
            // The Mac counts in points across all screens, other systems in dots.
            let k = |f: f64| if cfg!(target_os = "macos") { f } else { 1. };
            let (me, size) = (k(w.scale_factor()), w.outer_size());
            let (x, y, wide) = (p.x as f64 / me, p.y as f64 / me, size.width as f64 / me);
            // Enough of the bar with the title must be there to take hold of.
            let seen = w.available_monitors().any(|m| {
                let (q, z, k) = (m.position(), m.size(), k(m.scale_factor()));
                let (l, t, r, b) = (q.x as f64 / k, q.y as f64 / k, (q.x as f64 + z.width as f64) / k, (q.y as f64 + z.height as f64) / k);
                x + wide > l + 80. && x < r - 80. && y > t - 10. && y < b - 40.
            });
            if !seen && let Some(m) = w.primary_monitor() {
                let mut q = m.position();
                q.x += (m.size().width.saturating_sub(size.width) / 2) as i32;
                q.y += (m.size().height.saturating_sub(size.height) / 3) as i32;
                w.set_outer_position(q);
            }
        }
        self.frame(ui);
        self.keep_window();
    }
    #[cfg(target_os = "macos")]
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        crate::mac::input(self, raw);
    }
    // In a browser nothing is called when the page is closed; settings are kept as they change.
    #[cfg(not(target_arch = "wasm32"))]
    fn on_exit(&mut self) {
        crate::launch::CLOSING.store(true, std::sync::atomic::Ordering::Relaxed);
        self.keep_places();
        self.s.prefs.save();
    }
    fn persist_egui_memory(&self) -> bool {
        false
    }
}
