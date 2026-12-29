//! Preferences, and finding your way: commands, keys, help.

use crate::app::App;
use crate::command::{Bar, Cmd, bar_items, menus, M, read_key, show_key};
use crate::dialogs::{Dialog, buttons, first};
use crate::kit;
use crate::platform;
use crate::prefs::{BARS, Prefs, Unit};
use crate::view::{Mode, Zoom};
use egui::{Align2, Event, Key, Sense, Ui, pos2, vec2};

// ---- Preferences -------------------------------------------------------------------------

struct Settings {
    card: usize,
    p: Prefs,
    find: String,
    /// The command whose key is being chosen.
    record: Option<Cmd>,
    clash: String,
    scale: (f64, f64),
}
const CARDS: [&str; 4] = ["General", "Pages", "Files", "Keys"];

pub fn ask(app: &mut App) {
    open(app, 0);
}
pub fn shortcuts(app: &mut App) {
    open(app, 3);
}
fn open(app: &mut App, card: usize) {
    let p = app.s.prefs.clone();
    let k = p.measure.0;
    app.show_dialog(Settings { card, scale: (1., k), p, find: String::new(), record: None, clash: String::new() });
}

const MODES: [(Mode, &str); 4] =
    [(Mode::Continuous, "One column, scrolling"), (Mode::Single, "One page at a time"), (Mode::TwoContinuous, "Two columns, scrolling"), (Mode::Two, "Two pages at a time")];

impl Dialog for Settings {
    fn title(&self) -> String {
        "Preferences".into()
    }
    fn width(&self) -> f32 {
        600.
    }
    fn can_escape(&self) -> bool {
        self.record.is_none()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let top = ui.cursor().min.y;
        kit::cards(ui, &app.s, &mut self.card, &CARDS);
        let s = &app.s;
        let p = &mut self.p;
        match self.card {
            0 => {
                kit::entry(ui, 130., "Your name", &mut p.author).on_hover_text("Shown on your comments and stamps");
                kit::row(ui, 130., "Measure in", |ui| {
                    for u in [Unit::Mm, Unit::Inch, Unit::Point] {
                        ui.radio_value(&mut p.unit, u, u.title());
                    }
                });
                kit::heading(ui, s, "Window");
                kit::row(ui, 130., "Look", |ui| {
                    ui.radio_value(&mut p.modern, false, "Classic");
                    ui.radio_value(&mut p.modern, true, "Modern");
                });
                let mut dark = p.dark();
                if ui.checkbox(&mut dark, "Dark window").changed() {
                    if p.modern { p.modern_light = !dark } else { p.dark_window = dark }
                }
                ui.checkbox(&mut p.show_labels, "Words beside the main buttons");
                ui.checkbox(&mut p.lock_bars, "Lock the toolbars in place");
                if ui.button("Choose the Buttons on the Toolbars…").clicked() {
                    let q = p.clone();
                    app.s.prefs = q;
                    app.s.cmds.push(Cmd::CustomizeToolbars);
                    return true;
                }
                kit::heading(ui, &app.s, "Working");
                ui.checkbox(&mut p.letters, "Single letters choose tools (H for the hand, V for select, U for highlight …)");
                ui.checkbox(&mut p.reopen, "Open the same files again when Papermoth starts");
                ui.add_space(6.);
                ui.weak("Papermoth has no account, sends nothing anywhere, and shows no offers.");
            }
            1 => {
                kit::heading(ui, s, "New windows begin with");
                kit::row(ui, 130., "Layout", |ui| {
                    let n = MODES.iter().find(|m| m.0 == p.mode).map_or("", |m| m.1);
                    kit::combo("mode").selected_text(n).width(230.).show_ui(ui, |ui| {
                        for (m, n) in MODES {
                            ui.selectable_value(&mut p.mode, m, n);
                        }
                    });
                });
                kit::row(ui, 130., "Size", |ui| {
                    let name = |z: Zoom| match z {
                        Zoom::Page => "Whole page".to_string(),
                        Zoom::Width => "Page width".into(),
                        Zoom::Visible => "Width of the print".into(),
                        Zoom::At(z) => format!("{:.0}%", z * 100.),
                    };
                    kit::combo("zoom").selected_text(name(p.zoom)).width(230.).show_ui(ui, |ui| {
                        for z in [Zoom::Width, Zoom::Page, Zoom::Visible, Zoom::At(0.75), Zoom::At(1.), Zoom::At(1.25), Zoom::At(1.5), Zoom::At(2.)] {
                            ui.selectable_value(&mut p.zoom, z, name(z));
                        }
                    });
                });
                ui.checkbox(&mut p.cover, "The first page stands alone when two are shown");
                ui.checkbox(&mut p.follow, "Follow a file that says how it should open").on_hover_text("Some files open with their bookmarks showing, or at a certain page. Files you have read before open where you left them.");
                kit::row(ui, 130., "100% means", |ui| {
                    ui.add(egui::DragValue::new(&mut p.ppi).range(60.0..=240.).max_decimals(0).suffix(" dots per inch"));
                    if ui.small_button("Standard").clicked() {
                        p.ppi = 96.;
                    }
                });
                // Hold a ruler against the screen.
                let w = p.ppi as f32 * if p.unit == Unit::Inch { 3. } else { 100. / 25.4 };
                let (r, _) = ui.allocate_exact_size(vec2(w, 14.), Sense::hover());
                let y = r.center().y;
                crate::theme::hline(ui.painter(), r.x_range(), y, s.look.text);
                for x in [r.min.x, r.max.x - 1.] {
                    crate::theme::vline(ui.painter(), x, r.y_range(), s.look.text);
                }
                ui.weak(if p.unit == Unit::Inch { "This line is 3 inches long on your screen when the number is right." } else { "This line is 10 cm long on your screen when the number is right." });
                kit::heading(ui, s, "Reading");
                ui.checkbox(&mut p.smooth, "Glide when moving by keys and clicks");
                ui.checkbox(&mut p.hand, "Start with the Hand tool instead of the Select tool");
                ui.checkbox(&mut p.dark_pages, "Dark pages, for reading at night");
                kit::row(ui, 130., "Text on the screen", |ui| {
                    for (v, n) in [(0, "Fine"), (1, "Normal"), (2, "Strong")] {
                        ui.radio_value(&mut p.text, v, n);
                    }
                });
                ui.checkbox(&mut p.shade_fields, "Shade the fields of forms");
                kit::heading(ui, s, "Measuring tools");
                // Without the name of a unit, lengths are those on the paper.
                let one = if p.unit == Unit::Inch { 72. } else { 72. / 2.54 };
                let mut plan = !p.measure.1.is_empty();
                ui.horizontal(|ui| {
                    if ui.radio_value(&mut plan, false, "As on the paper").clicked() {
                        p.measure = (1., String::new());
                    }
                    let words = if plan { "On a plan," } else { "On a plan" };
                    if ui.radio_value(&mut plan, true, words).clicked() && p.measure.1.is_empty() {
                        p.measure = (1. / one, "m".into());
                    }
                    if !plan {
                        return;
                    }
                    ui.add(egui::DragValue::new(&mut self.scale.0).range(0.01..=10000.).max_decimals(2)).accessible_name("On paper");
                    ui.label(format!("{} on paper stands for", if p.unit == Unit::Inch { "inch" } else { "cm" }));
                    let mut real = p.measure.0 * one * self.scale.0;
                    if ui.add(egui::DragValue::new(&mut real).range(0.0001..=1e9).max_decimals(4)).accessible_name("In reality").changed() {
                        p.measure.0 = real / one / self.scale.0;
                    }
                    ui.add(egui::TextEdit::singleline(&mut p.measure.1).desired_width(50.)).accessible_name("Unit");
                    if p.measure.1.is_empty() {
                        p.measure.1 = " ".into();
                    }
                });
            }
            2 => {
                kit::heading(ui, s, "Safety");
                ui.checkbox(&mut p.backups, "Keep the original of a file when it is changed for the first time");
                ui.indent("b", |ui| {
                    ui.weak("The newest 100 are kept for 60 days, on this computer only.");
                    if ui.button("Show the Originals").clicked() {
                        let d = platform::home().join("Backups");
                        let _ = std::fs::create_dir_all(&d);
                        platform::open_with_system(&d);
                    }
                });
                ui.add_space(4.);
                ui.weak("Work that is not saved yet is noted every 45 seconds and offered again if something goes wrong.");
                kit::heading(ui, s, "PDF files on this computer");
                ui.label("Double-clicking a PDF file can open it in Papermoth.");
                if ui.button("Use Papermoth for PDF Files…").clicked() {
                    match platform::be_default() {
                        Ok(t) => app.say(&t, false),
                        Err(e) => app.say(&e, true),
                    }
                }
                kit::heading(ui, &app.s, "Recent files");
                ui.horizontal(|ui| {
                    let n = p.recent.len();
                    ui.label(format!("{n} are remembered."));
                    if ui.add_enabled(n > 0, egui::Button::new("Forget Them")).clicked() {
                        p.recent.retain(|r| r.pin);
                    }
                });
            }
            _ => self.keys(ui, app),
        }
        kit::fill_to(ui, top, 395.);
        match buttons(ui, &["OK", "Cancel"], self.record.is_none()) {
            Some(0) => {
                // What the window itself has changed meanwhile stays.
                let new = std::mem::take(&mut self.p);
                let q = &mut app.s.prefs;
                let (recent, bars, off, window, maximized, open) = (q.recent.clone(), q.bars.clone(), q.off.clone(), q.window, q.maximized, q.open_files.clone());
                let keep = new.recent.len() >= recent.len();
                let ppi = q.ppi;
                *q = Prefs { bars, off, window, maximized, open_files: open, recent: if keep { recent } else { new.recent.clone() }, ..new };
                if q.ppi != ppi {
                    let k = q.ppi / 72.;
                    let now = app.s.ctx.input(|i| i.time);
                    for v in app.tabs.iter_mut().flat_map(|t| &mut t.views) {
                        v.base = k;
                        v.set_zoom(v.zoom, now);
                    }
                }
                true
            }
            x => x.is_some(),
        }
    }
}

impl Settings {
    fn keys(&mut self, ui: &mut Ui, app: &mut App) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("Find a command or a key").desired_width(260.));
            if ui.button("All Back to Standard").clicked() {
                self.p.keys.clear();
            }
            if !self.clash.is_empty() {
                ui.colored_label(egui::Color32::from_rgb(200, 50, 40), &self.clash);
            }
        });
        // The next key that is pressed belongs to the command.
        if let Some(c) = self.record {
            let got = ui.input_mut(|i| {
                let mut got = None;
                i.events.retain(|e| match e {
                    Event::Key { key, pressed: true, modifiers, .. } => {
                        got = Some((*key, *modifiers));
                        false
                    }
                    Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) => false,
                    _ => true,
                });
                got
            });
            if let Some((k, m)) = got {
                self.record = None;
                match k {
                    Key::Escape => {}
                    Key::Backspace | Key::Delete if !m.any() => {
                        self.p.keys.insert(c.name(), String::new());
                    }
                    _ => {
                        let mut t = String::new();
                        for (on, n) in [(m.command, "Cmd+"), (m.ctrl && !m.command, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")] {
                            if on {
                                t += n;
                            }
                        }
                        t += k.name();
                        self.clash.clear();
                        // A key can only do one thing.
                        if let Some(o) = Cmd::all().into_iter().find(|o| *o != c && self.p.key(*o) == t) {
                            self.clash = format!("Taken from “{}”.", o.title().trim_end_matches('…'));
                            self.p.keys.insert(o.name(), String::new());
                        }
                        if read_key(&t).is_some() {
                            self.p.keys.insert(c.name(), t);
                        }
                    }
                }
            }
        }
        ui.add_space(4.);
        let f = self.find.to_lowercase();
        let list: Vec<Cmd> = Cmd::all()
            .into_iter()
            .filter(|c| !matches!(c, Cmd::Recent(_) | Cmd::MyStamp(_) | Cmd::MySign(_) | Cmd::Tab(_)))
            .filter(|c| f.is_empty() || c.title().to_lowercase().contains(&f) || show_key(&self.p.key(*c)).to_lowercase().contains(&f))
            .collect();
        egui::ScrollArea::vertical().max_height(330.).auto_shrink([false, false]).show_rows(ui, 24., list.len(), |ui, r| {
            for c in &list[r] {
                let (q, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
                kit::told(&resp, egui::Role::Button, c.title(), false);
                let p = ui.painter();
                let s = &app.s;
                if resp.hovered() {
                    p.rect_filled(q, 0., s.look.hot.0);
                }
                s.icons.paint(p, c.icon(), egui::Rect::from_center_size(pos2(q.min.x + 12., q.center().y), vec2(16., 16.)), 1.);
                p.text(pos2(q.min.x + 28., q.center().y), Align2::LEFT_CENTER, c.title(), kit::font(12.5), s.look.text);
                let own = self.p.keys.contains_key(&c.name());
                let (t, col) = if self.record == Some(*c) {
                    ("Press a key, or Escape".to_string(), s.look.accent)
                } else {
                    (show_key(&self.p.key(*c)), if own { s.look.accent } else { s.look.text })
                };
                p.text(pos2(q.max.x - 90., q.center().y), Align2::RIGHT_CENTER, t, kit::font(12.5), col);
                if resp.hovered() && self.record.is_none() {
                    p.text(pos2(q.max.x - 6., q.center().y), Align2::RIGHT_CENTER, "Click to change", kit::font(10.5), s.look.weak);
                }
                if resp.clicked() {
                    self.record = Some(*c);
                    self.clash.clear();
                }
                resp.on_hover_text("Click, then press the new key. Delete removes the key.");
            }
        });
    }
}

// ---- Toolbars ----------------------------------------------------------------------------

struct Buttons {
    bars: Vec<Bar>,
    off: Vec<String>,
    at: usize,
}
const ALL: [Bar; 12] = [
    Bar::File, Bar::Navigate, Bar::Select, Bar::Zoom, Bar::Display, Bar::Find, Bar::Comment, Bar::Draw, Bar::Edit, Bar::Forms, Bar::Measure, Bar::Pages,
];

pub fn toolbars(app: &mut App) {
    app.show_dialog(Buttons { bars: app.s.prefs.bars.clone(), off: app.s.prefs.off.clone(), at: 0 });
}

impl Dialog for Buttons {
    fn title(&self) -> String {
        "Customize Toolbars".into()
    }
    fn width(&self) -> f32 {
        560.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(170.);
                for (i, b) in ALL.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut on = self.bars.contains(b);
                        if ui.checkbox(&mut on, "").accessible_name(b.title()).changed() {
                            if on { self.bars.push(*b) } else { self.bars.retain(|x| x != b) }
                        }
                        if ui.selectable_label(self.at == i, b.title()).clicked() {
                            self.at = i;
                        }
                    });
                }
            });
            let (r, _) = ui.allocate_exact_size(vec2(7., 340.), Sense::hover());
            crate::theme::vline(ui.painter(), r.center().x.floor(), r.y_range(), app.s.look.edge.gamma_multiply(0.7));
            ui.vertical(|ui| {
                let b = ALL[self.at];
                kit::heading(ui, &app.s, b.title());
                egui::ScrollArea::vertical().max_height(310.).auto_shrink([false, false]).show(ui, |ui| {
                    for c in bar_items(b).iter() {
                        ui.horizontal(|ui| {
                            let n = c.name();
                            let mut on = !self.off.contains(&n);
                            if ui.checkbox(&mut on, "").accessible_name(c.title()).changed() {
                                if on { self.off.retain(|x| *x != n) } else { self.off.push(n) }
                            }
                            let (r, _) = ui.allocate_exact_size(vec2(18., 18.), Sense::hover());
                            app.s.icons.paint(ui.painter(), c.icon(), r, 1.);
                            ui.label(c.title());
                        });
                    }
                });
            });
        });
        ui.weak("Drag a toolbar by its left end to move it. Right-click any toolbar for this list.");
        match buttons(ui, &["OK", "Cancel", "Standard"], true) {
            Some(0) => {
                app.s.prefs.bars = std::mem::take(&mut self.bars);
                app.s.prefs.off = std::mem::take(&mut self.off);
                app.s.prefs.show_bars = true;
                true
            }
            Some(2) => {
                self.bars = BARS.to_vec();
                self.off.clear();
                false
            }
            x => x.is_some(),
        }
    }
}

// ---- Find a tool -------------------------------------------------------------------------

struct Finder {
    text: String,
    at: usize,
    focus: bool,
    /// Every command with the menu it stands in.
    all: Vec<(Cmd, String)>,
}

/// The commands that fit some words, the best first.
pub fn search(words: &str) -> Vec<Cmd> {
    static ALL: std::sync::LazyLock<Vec<(Cmd, String)>> = std::sync::LazyLock::new(every);
    let w: Vec<String> = words.to_lowercase().split_whitespace().map(String::from).collect();
    let mut v: Vec<(i32, Cmd)> = ALL.iter().filter_map(|(c, p)| fit(*c, p, &w).map(|f| (f, *c))).collect();
    v.sort_by_key(|x| -x.0);
    v.into_iter().map(|x| x.1).collect()
}

pub fn palette(app: &mut App) {
    app.show_dialog(Finder { text: String::new(), at: 0, focus: false, all: every() });
}

/// Every command with the menu it stands in.
fn every() -> Vec<(Cmd, String)> {
    let mut all: Vec<(Cmd, String)> = vec![];
    fn walk(v: &[M], path: &str, out: &mut Vec<(Cmd, String)>) {
        for m in v {
            match m {
                M::C(c) | M::Named(_, c) => out.push((*c, path.to_string())),
                M::Sub(t, v) => walk(v, &format!("{path} ▸ {t}"), out),
                _ => {}
            }
        }
    }
    for (t, v) in menus() {
        walk(&v, t, &mut all);
    }
    for b in ALL {
        for c in bar_items(b).iter() {
            if !all.iter().any(|x| x.0 == *c) {
                all.push((*c, format!("{} toolbar", b.title())));
            }
        }
    }
    all.retain(|c| c.0 != Cmd::Palette && !matches!(c.0, Cmd::ZoomTo(_)));
    all
}

/// Other words people use for the same thing.
const ALSO: &[(&str, &str)] = &[
    ("merge join", "Combine"), ("place my signature sign initials", "MySignature"), ("split separate", "SplitDocument"), ("compress smaller reduce size", "Shrink"),
    ("redact black out hide", "MarkText"), ("encrypt lock protect", "Password"), ("unlock decrypt", "RemovePassword"), ("word docx", "ExportWord"),
    ("excel xlsx table spreadsheet", "ExportExcel"), ("jpg png picture image", "ExportImages"), ("ocr recognise recognize scan text searchable", "Ocr"),
    ("speak voice listen", "ReadAloud"), ("night black", "DarkPages"), ("skin look theme new acrobat", "ModernLook"), ("skin look theme old acrobat", "ClassicLook"), ("two pages facing", "TwoUp"), ("fill type write text", "Tool(Typewriter)"),
    ("tick check mark", "Tool(Tick)"), ("edit change words modify", "EditPage"), ("move delete image", "Tool(EditObject)"), ("page number header", "HeaderFooter"),
    ("title author metadata", "Properties"), ("settings options", "Preferences"), ("fields detect form", "DetectFields"), ("diff difference", "Compare"),
    ("arrange organise organize reorder", "Panel(Pages)"), ("notes list", "CommentsList"), ("scanner paper", "Scan"),
];

/// How well a command fits; higher is better.
fn fit(c: Cmd, path: &str, w: &[String]) -> Option<i32> {
    let t = c.title().to_lowercase();
    let tip = c.info().3.to_lowercase();
    let also = ALSO.iter().find(|a| a.1 == c.name()).map_or("", |a| a.0);
    let mut sum = 0;
    for x in w {
        sum += if t.starts_with(x.as_str()) {
            100
        } else if t.split(' ').any(|y| y.starts_with(x.as_str())) {
            80
        } else if also.split(' ').any(|y| y.starts_with(x.as_str())) {
            70
        } else if t.contains(x.as_str()) {
            40
        } else if tip.split(' ').any(|y| y.starts_with(x.as_str())) {
            20
        } else if path.to_lowercase().contains(x.as_str()) {
            10
        } else {
            return None;
        };
    }
    Some(sum - t.len() as i32 / 4)
}

impl Dialog for Finder {
    fn title(&self) -> String {
        "Find a Tool".into()
    }
    fn width(&self) -> f32 {
        500.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        // The arrows move through the list and not through the words.
        let (up, down, go) = ui.input_mut(|i| {
            let n = egui::Modifiers::NONE;
            (i.consume_key(n, Key::ArrowUp), i.consume_key(n, Key::ArrowDown), i.consume_key(n, Key::Enter))
        });
        let r = ui.add(egui::TextEdit::singleline(&mut self.text).hint_text("What do you want to do?").font(kit::font(15.)).desired_width(f32::INFINITY));
        first(ui, &r, &mut self.focus);
        if r.changed() {
            self.at = 0;
        }
        let w: Vec<String> = self.text.to_lowercase().split_whitespace().map(String::from).collect();
        let mut v: Vec<(i32, Cmd, &str)> = self.all.iter().filter_map(|(c, p)| fit(*c, p, &w).map(|f| (f, *c, p.as_str()))).collect();
        if !w.is_empty() {
            v.sort_by_key(|x| -x.0);
        }
        if down {
            self.at += 1;
        }
        if up {
            self.at = self.at.saturating_sub(1);
        }
        self.at = self.at.min(v.len().saturating_sub(1));
        let mut run = None;
        ui.add_space(6.);
        egui::ScrollArea::vertical().max_height(330.).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            if v.is_empty() {
                ui.weak("Nothing fits those words.");
            }
            for (i, (_, c, path)) in v.iter().enumerate() {
                let (q, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 27.), Sense::click());
                kit::told(&resp, egui::Role::Button, c.title(), i == self.at);
                if i == self.at && (up || down) {
                    ui.scroll_to_rect(q, None);
                }
                if !ui.is_rect_visible(q) {
                    continue;
                }
                let ok = crate::state::can(app.tabs.get(app.now), &app.s, *c);
                let s = &app.s;
                let p = ui.painter();
                if i == self.at {
                    p.rect_filled(q, 0., s.look.pick);
                } else if resp.hovered() {
                    p.rect_filled(q, 0., s.look.hot.0);
                }
                let col = if ok { s.look.text } else { s.look.weak };
                s.icons.paint(p, c.icon(), egui::Rect::from_center_size(pos2(q.min.x + 14., q.center().y), vec2(18., 18.)), if ok { 1. } else { 0.4 });
                let y = (q.center().y + 4.5).round();
                let g = s.piece(p, c.title(), false, 13., 300., col);
                g.stand(p, q.min.x + 32., y);
                let k = s.piece(p, &show_key(&s.prefs.key(*c)), false, 12., 90., s.look.weak);
                k.stand(p, q.max.x - 8. - k.size.x, y);
                let x = q.min.x + 44. + g.size.x;
                s.piece(p, path, false, 11., q.max.x - 24. - k.size.x - x, s.look.weak).stand(p, x, y);
                if resp.clicked() || go && i == self.at {
                    if ok {
                        run = Some(*c);
                    } else {
                        app.s.say("That cannot be used right now.", true);
                    }
                }
            }
        });
        if let Some(c) = run {
            app.s.cmds.push(c);
            return true;
        }
        false
    }
}

// ---- Help --------------------------------------------------------------------------------

struct Help {
    card: usize,
}
pub fn help(app: &mut App) {
    app.show_dialog(Help { card: 0 });
}
const HELP: [(&str, &[(&str, &str)]); 5] = [
    ("Reading", &[
        ("Move about", "Scroll, or use the arrow keys, Page Up and Page Down. The space bar goes on. Hold the space bar and drag to move the page by hand."),
        ("Make it larger", "{ZoomIn} and {ZoomOut}, or pinch, or hold {mod} and scroll. {FitWidth} fits the width and {FitPage} the whole page."),
        ("Take more words", "With words chosen, hold Shift and press an arrow key, or click where the last word is."),
        ("Find words", "{Find} opens the find box. Every hit is marked on the page and beside the scroll bar; {FindNext} goes to the next. {SearchAll} searches all open files or a whole folder."),
        ("Two things at once", "In the Window menu, Split Window shows two places of one document, and Two Documents Side by Side shows two files that scroll together."),
        ("Read aloud", "Read Out Loud in the View menu speaks the page and lights up each word."),
    ]),
    ("Marking", &[
        ("Highlight", "Choose the marker and draw over words. Or mark the words first and then click the marker."),
        ("Keep a tool", "A tool is put away after it was used once. Double-click it to keep it; Escape drops it."),
        ("Notes", "Double-click any mark to write a note on it. All comments are listed at the bottom with {CommentsList}."),
        ("Move and change", "Click a comment to move or resize it. Its color, line and font are in the strip under the toolbars."),
    ]),
    ("Forms and signing", &[
        ("Fill in", "Click a field and type. Tab goes to the next. For paper forms without fields, use the Typewriter and the Tick, or Find Fields on This Form."),
        ("Your signature", "Draw it, type it or take it from a photo once; then drop it wherever it is needed. You can keep as many as you like."),
        ("Digital signature", "Sign Document in the Sign menu seals the file, so that anyone can see whether it was changed afterwards."),
        ("Making a form", "Add a Field in the Forms menu draws the fields. Choose several with Select Fields and Line Up puts them in order."),
    ]),
    ("Changing pages", &[
        ("Edit words", "Choose Edit Text and click into a paragraph. The letters keep their font."),
        ("Move a text box", "In Edit, click the frame around the words, or press Escape while writing in it. Then use the arrow keys, with Shift for larger steps, or drag it. Shift-click others, or drag around them, to move them together."),
        ("Pictures", "Choose Edit Pictures & Shapes to move, resize, replace or delete pictures and drawings."),
        ("Order of pages", "Open the Pages panel and drag. Drag pages over the tab of another document to copy them there, or drop files between pages."),
        ("Black out", "Mark for Redaction, then Apply Redactions. What was under the marks is gone from the file, and Papermoth checks that it is."),
    ]),
    ("Safety", &[
        ("Undo", "{Undo} takes back anything, step by step. The History panel lists the steps."),
        ("Save", "{Save} writes to the same file. The original is kept once, under Preferences, Files."),
        ("After a crash", "Work that was not saved is offered at the next start."),
        ("Private", "Papermoth works without the internet. Nothing is sent anywhere, there is no account, and no part of it runs when it is closed."),
    ]),
];

impl Dialog for Help {
    fn title(&self) -> String {
        "Papermoth Help".into()
    }
    fn width(&self) -> f32 {
        600.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let names: Vec<&str> = HELP.iter().map(|h| h.0).collect();
        let top = ui.cursor().min.y;
        kit::cards(ui, &app.s, &mut self.card, &names);
        for (t, w) in HELP[self.card].1 {
            let mut w = w.replace("{mod}", if cfg!(target_os = "macos") { "Command" } else { "Ctrl" });
            for c in [Cmd::ZoomIn, Cmd::ZoomOut, Cmd::FitWidth, Cmd::FitPage, Cmd::Find, Cmd::FindNext, Cmd::SearchAll, Cmd::CommentsList, Cmd::Undo, Cmd::Save] {
                let k = show_key(&app.s.prefs.key(c));
                w = w.replace(&format!("{{{}}}", c.name()), if k.is_empty() { c.title() } else { k.as_str() });
            }
            ui.label(egui::RichText::new(*t).font(kit::strong(13.)));
            ui.label(w);
            ui.add_space(7.);
        }
        ui.add_space(2.);
        ui.horizontal(|ui| {
            ui.weak("Looking for something?");
            if ui.link("Find a Tool").clicked() {
                app.s.cmds.push(Cmd::Palette);
            }
        });
        if !app.s.cmds.is_empty() {
            return true;
        }
        kit::fill_to(ui, top, 372.);
        buttons(ui, &["Close"], true).is_some()
    }
}

impl crate::app::Shared {
    /// The picture of the program.
    pub fn app_picture(&mut self) -> egui::TextureId {
        let ctx = self.ctx.clone();
        self.app_pic
            .get_or_insert_with(|| {
                let img = egui::ColorImage::from_rgba_unmultiplied([256, 256], &crate::icons::app_icon(256));
                ctx.load_texture("papermoth", img, egui::TextureOptions::LINEAR)
            })
            .id()
    }
}

struct About;
pub fn about(app: &mut App) {
    app.show_dialog(About);
}
impl Dialog for About {
    fn title(&self) -> String {
        "About Papermoth".into()
    }
    fn width(&self) -> f32 {
        440.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.horizontal(|ui| {
            let t = app.s.app_picture();
            ui.image((t, vec2(72., 72.)));
            ui.vertical(|ui| {
                ui.add_space(6.);
                ui.label(egui::RichText::new("Papermoth").font(kit::strong(22.)));
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.weak("Read, edit, sign and combine PDF files.");
            });
        });
        ui.add_space(10.);
        ui.label("Pages are drawn by hayro, by Laurenz Stampfl. The window is made with egui, by Emil Ernerfeldt. Both are free and open source, as are the other libraries Papermoth is built from.");
        ui.add_space(6.);
        ui.weak("Not connected with Adobe. Acrobat is a trademark of Adobe.");
        match buttons(ui, &["OK", "Licenses"], true) {
            Some(1) => {
                let t = papermoth_core::zipped::unpack(include_bytes!("licences.gz"));
                if let Ok(d) = papermoth_core::create::from_file("Licenses.txt", &t) {
                    app.add_tab(d, "Licenses.pdf", None, "");
                }
                true
            }
            x => x.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finding_tools() {
        let best = |t: &str| {
            let w: Vec<String> = t.split(' ').map(String::from).collect();
            Cmd::all().into_iter().filter_map(|c| fit(c, "", &w).map(|f| (f, c))).max_by_key(|x| x.0).map(|x| x.1)
        };
        assert_eq!(best("merge"), Some(Cmd::Combine));
        assert_eq!(best("compress"), Some(Cmd::Shrink));
        assert_eq!(best("highl"), Some(Cmd::Tool(crate::command::Tool::Highlight)));
        for (_, n) in ALSO {
            assert!(Cmd::all().into_iter().any(|c| c.name() == *n), "no command {n}");
        }
    }
}
