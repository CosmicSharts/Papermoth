//! What a file says about itself: names, dates, security, fonts, and how it opens.

use crate::app::App;
use crate::dialogs::{Dialog, buttons};
use crate::kit;
use crate::panels::size_text;
use crate::tab::Touch;
use egui::Ui;
use papermoth_core::content::FontInfo;
use papermoth_core::info::Info;
use papermoth_core::outline::{Dest, Target, View};
use papermoth_core::{Dict, Obj, dict, name, text};

pub struct Props {
    card: usize,
    info: Info,
    was: Info,
    own: Vec<(String, String)>,
    own_was: Vec<(String, String)>,
    fonts: Vec<FontInfo>,
    fonts_at: usize,
    start: Start,
    start_was: Start,
}

/// How the file wants to be shown when it is opened.
#[derive(Clone, PartialEq, Default)]
struct Start {
    panel: String,
    layout: String,
    /// `Fit`, `FitH`, a percentage, or empty.
    zoom: String,
    page: usize,
    title: bool,
    fit_window: bool,
    center: bool,
    no_bars: bool,
    no_menu: bool,
    rtl: bool,
}

const STANDARD: [&str; 9] = ["Title", "Author", "Subject", "Keywords", "Creator", "Producer", "CreationDate", "ModDate", "Trapped"];

pub fn ask(app: &mut App) {
    app.finish_work();
    let Some(t) = app.tab() else { return };
    let info = t.doc.info();
    let d = t.doc.dict_of(t.doc.trailer(), "Info");
    let own: Vec<(String, String)> =
        d.iter().map(|(k, _)| k.text()).filter(|k| !STANDARD.contains(&k.as_str())).filter_map(|k| t.doc.text(&d, &k).map(|v| (k, v))).collect();
    let start = read_start(t);
    app.show_dialog(Props { card: 0, was: info.clone(), info, own_was: own.clone(), own, fonts: vec![], fonts_at: 0, start_was: start.clone(), start });
}

fn read_start(t: &mut crate::tab::Tab) -> Start {
    let cat = t.doc.catalog_dict();
    let v = t.doc.dict_of(&cat, "ViewerPreferences");
    let on = |k: &str| t.doc.key(&v, k).as_bool().unwrap_or(false);
    let n = |d: &Dict, k: &str| t.doc.key(d, k).as_name().map(|n| n.text()).unwrap_or_default();
    let mut s = Start {
        panel: n(&cat, "PageMode"),
        layout: n(&cat, "PageLayout"),
        title: on("DisplayDocTitle"),
        fit_window: on("FitWindow"),
        center: on("CenterWindow"),
        no_bars: on("HideToolbar"),
        no_menu: on("HideMenubar"),
        rtl: n(&v, "Direction") == "R2L",
        page: 1,
        zoom: String::new(),
    };
    if let Some(d) = open_dest(t) {
        s.page = t.places().get(&d.page).map_or(1, |i| i + 1);
        s.zoom = match d.view {
            View::Fit => "Fit".into(),
            View::FitWidth(_) => "FitH".into(),
            View::At(_, _, Some(z)) if z > 0. => format!("{}", (z * 100.).round()),
            _ => String::new(),
        };
    }
    s
}
/// The place a file wants to be opened at.
pub fn open_dest(t: &mut crate::tab::Tab) -> Option<Dest> {
    let cat = t.doc.catalog_dict();
    let o = cat.get("OpenAction")?.clone();
    let names = t.names();
    let a = t.doc.res(&o);
    let target = match &*a {
        Obj::Dict(d) => papermoth_core::outline::target_of(&t.doc, &dict! {"A" => d.clone()}, &names)?,
        o => papermoth_core::outline::target_of(&t.doc, &dict! {"Dest" => o.clone()}, &names)?,
    };
    match target {
        Target::Page(d) => Some(d),
        _ => None,
    }
}

const PANELS: [(&str, &str); 6] = [
    ("", "Only the page"), ("UseOutlines", "Bookmarks and page"), ("UseThumbs", "Thumbnails and page"), ("UseAttachments", "Attachments and page"),
    ("UseOC", "Layers and page"), ("FullScreen", "Full screen"),
];
const LAYOUTS: [(&str, &str); 7] = [
    ("", "As the reader likes"), ("SinglePage", "One page"), ("OneColumn", "One column, scrolling"), ("TwoPageLeft", "Two pages"),
    ("TwoColumnLeft", "Two columns, scrolling"), ("TwoPageRight", "Two pages with a cover"), ("TwoColumnRight", "Two columns with a cover"),
];
const ZOOMS: [(&str, &str); 9] = [
    ("", "As the reader likes"), ("Fit", "Whole page"), ("FitH", "Page width"), ("50", "50%"), ("75", "75%"), ("100", "100%"), ("125", "125%"), ("150", "150%"), ("200", "200%"),
];

fn choose(ui: &mut Ui, id: &str, now: &mut String, list: &[(&str, &str)]) {
    let shown = list.iter().find(|x| x.0 == *now).map_or(now.as_str(), |x| x.1).to_string();
    kit::combo(id).selected_text(shown).width(230.).show_ui(ui, |ui| {
        for (k, n) in list {
            ui.selectable_value(now, k.to_string(), *n);
        }
    });
}

impl Dialog for Props {
    fn title(&self) -> String {
        "Document Properties".into()
    }
    fn width(&self) -> f32 {
        560.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let Some(t) = app.tabs.get(app.now) else { return true };
        let s = &app.s;
        let top = ui.cursor().min.y;
        kit::cards(ui, s, &mut self.card, &["Description", "Security", "Fonts", "Initial View", "Custom"]);
        match self.card {
            0 => {
                kit::fact(ui, s, 90., "File", &t.name);
                ui.add_space(4.);
                kit::entry(ui, 90., "Title", &mut self.info.title);
                kit::entry(ui, 90., "Author", &mut self.info.author);
                kit::entry(ui, 90., "Subject", &mut self.info.subject);
                kit::entry(ui, 90., "Keywords", &mut self.info.keywords);
                ui.add_space(6.);
                let when = |d: &str| papermoth_core::read_date(d).map_or(d.to_string(), |t| crate::popup::when(Some(t)));
                kit::fact(ui, s, 90., "Created", &when(&self.info.created));
                kit::fact(ui, s, 90., "Changed", &when(&self.info.modified));
                kit::fact(ui, s, 90., "Made with", &self.info.creator);
                kit::heading(ui, s, "More");
                kit::fact(ui, s, 90., "PDF maker", &self.info.producer);
                kit::fact(ui, s, 90., "PDF version", &t.doc.version());
                if let Some(p) = t.path.as_ref().and_then(|p| p.parent()) {
                    kit::fact(ui, s, 90., "Folder", &p.to_string_lossy());
                }
                kit::fact(ui, s, 90., "File size", &if t.path.is_some() { size_text(t.bytes) } else { "Not saved yet".into() });
                let (w, h) = t.doc.page_size(t.page_id(t.page()));
                let u = s.prefs.unit;
                let name = crate::bars::paper_name(w, h).map_or(String::new(), |n| format!("  ({n})"));
                kit::fact(ui, s, 90., "Page size", &format!("{} × {} {}{name}", u.show(w), u.show(h), u.short()));
                kit::fact(ui, s, 90., "Pages", &t.doc.page_count().to_string());
                let tagged = t.doc.key(&t.doc.dict_of(&t.doc.catalog_dict(), "MarkInfo"), "Marked").as_bool().unwrap_or(false);
                kit::fact(ui, s, 90., "Tagged", if tagged { "Yes, for screen readers" } else { "No" });
                if t.doc.was_repaired() {
                    kit::fact(ui, s, 90., "Condition", "The file was damaged. Papermoth has put it in order; save it to keep that.");
                }
            }
            1 => {
                let a = crate::state::allowed(t);
                match t.doc.crypt() {
                    None => {
                        ui.label("This file has no password. Anyone can open, copy, print and change it.");
                    }
                    Some(c) => {
                        ui.label(if c.owner { "This file is protected, and you opened it as its owner." } else { "This file is protected. Some things may not be allowed." });
                        kit::fact(ui, s, 150., "Method", if c.key.len() > 16 { "256-bit AES" } else { "128-bit or less" });
                    }
                }
                kit::heading(ui, s, "What is allowed");
                for (n, on) in [
                    ("Printing", a.print), ("Changing the pages", a.change), ("Inserting and moving pages", a.assemble || a.change), ("Copying words and pictures", a.copy),
                    ("Commenting", a.comment || a.change), ("Filling in forms", a.fill || a.comment || a.change),
                ] {
                    kit::fact(ui, s, 220., n, if on { "Allowed" } else { "Not allowed" });
                }
                ui.add_space(8.);
                let (locked, change) = (t.doc.crypt().is_some(), a.change);
                let mut go = None;
                ui.horizontal(|ui| {
                    if ui.add_enabled(change, egui::Button::new(if locked { "Change the Password…" } else { "Protect with a Password…" })).clicked() {
                        go = Some(crate::command::Cmd::Password);
                    }
                    if locked && ui.add_enabled(change, egui::Button::new("Remove the Password…")).clicked() {
                        go = Some(crate::command::Cmd::RemovePassword);
                    }
                });
                if let Some(c) = go {
                    self.keep(app);
                    app.s.cmds.push(c);
                    return true;
                }
            }
            2 => {
                let t = &app.tabs[app.now];
                let n = t.doc.page_count();
                // A few pages in every picture, so that the window stays quick.
                let start = web_time::Instant::now();
                while self.fonts_at < n && start.elapsed().as_millis() < 25 {
                    let p = t.page_id(self.fonts_at);
                    for f in app.s.service.painter.scene(&t.doc, p, false, &Default::default()).fonts {
                        if !f.name.is_empty() && !self.fonts.iter().any(|x| x.name == f.name && x.embedded == f.embedded) {
                            self.fonts.push(f);
                        }
                    }
                    self.fonts_at += 1;
                }
                if self.fonts_at < n {
                    ui.ctx().request_repaint();
                    ui.weak(format!("Looking at page {} of {n}…", self.fonts_at));
                } else {
                    self.fonts.sort_by_key(|f| f.name.to_lowercase());
                    ui.weak(match self.fonts.len() {
                        0 => "This document uses no fonts.".to_string(),
                        1 => "One font is used.".to_string(),
                        k => format!("{k} fonts are used."),
                    });
                }
                ui.add_space(4.);
                egui::ScrollArea::vertical().max_height(300.).auto_shrink([false, false]).show(ui, |ui| {
                    for f in &self.fonts {
                        ui.label(egui::RichText::new(&f.name).font(kit::strong(12.5)));
                        ui.indent("f", |ui| {
                            ui.weak(if f.embedded { "Kept inside the file" } else { "Not in the file: another computer may show other letters" });
                        });
                    }
                });
            }
            3 => {
                kit::heading(ui, s, "Layout");
                kit::row(ui, 130., "Show", |ui| choose(ui, "panel", &mut self.start.panel, &PANELS));
                kit::row(ui, 130., "Pages", |ui| choose(ui, "layout", &mut self.start.layout, &LAYOUTS));
                kit::row(ui, 130., "Size", |ui| choose(ui, "zoom", &mut self.start.zoom, &ZOOMS));
                kit::row(ui, 130., "Open at page", |ui| {
                    ui.add(egui::DragValue::new(&mut self.start.page).range(1..=t.doc.page_count()));
                    ui.label(format!("of {}", t.doc.page_count()));
                });
                kit::heading(ui, s, "Window");
                ui.checkbox(&mut self.start.title, "Show the title of the document instead of the file name");
                ui.checkbox(&mut self.start.fit_window, "Fit the window to the first page");
                ui.checkbox(&mut self.start.center, "Put the window in the middle of the screen");
                ui.checkbox(&mut self.start.no_menu, "Hide the menu bar");
                ui.checkbox(&mut self.start.no_bars, "Hide the toolbars");
                ui.checkbox(&mut self.start.rtl, "Pages run from right to left");
                ui.add_space(4.);
                ui.weak("For everybody who opens this file. Papermoth itself remembers where you were.");
            }
            _ => {
                ui.weak("Names and values of your own, kept in the file.");
                ui.add_space(4.);
                let mut gone = None;
                egui::ScrollArea::vertical().max_height(290.).auto_shrink([false, true]).show(ui, |ui| {
                    for (i, (k, v)) in self.own.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(k).hint_text("Name").desired_width(150.));
                            ui.add(egui::TextEdit::singleline(v).hint_text("Value").desired_width(270.));
                            if ui.button("Remove").clicked() {
                                gone = Some(i);
                            }
                        });
                    }
                });
                if let Some(i) = gone {
                    self.own.remove(i);
                }
                if ui.button("Add").clicked() {
                    self.own.push(Default::default());
                }
            }
        }
        kit::fill_to(ui, top, 340.);
        match buttons(ui, &["OK", "Cancel"], true) {
            Some(0) => {
                self.keep(app);
                true
            }
            x => x.is_some(),
        }
    }
}

impl Props {
    fn keep(&mut self, app: &mut App) {
        let Some(t) = app.tab() else { return };
        if !crate::state::allowed(t).change {
            return;
        }
        self.own.retain(|p| !p.0.trim().is_empty() && !STANDARD.contains(&p.0.trim()));
        if self.info != self.was || self.own != self.own_was {
            let (info, own, was) = (self.info.clone(), self.own.clone(), self.own_was.clone());
            t.change("Document Properties", Touch::None, |d| {
                d.set_info(&info);
                let mut i = d.dict_of(d.trailer(), "Info");
                for (k, _) in &was {
                    i.remove(k);
                }
                for (k, v) in &own {
                    i.set(k.trim(), text(v));
                }
                match d.trailer().id("Info") {
                    Some(id) => d.set(id, i),
                    None => {
                        let id = d.add(i);
                        d.set_trailer("Info", id);
                    }
                }
            });
        }
        if self.start != self.start_was {
            let s = self.start.clone();
            let page = t.page_id(s.page.clamp(1, t.doc.page_count()) - 1);
            t.change("Initial View", Touch::None, |d| {
                let root = d.root();
                let mut v = d.dict_of(&d.catalog_dict(), "ViewerPreferences");
                for (k, on) in [("DisplayDocTitle", s.title), ("FitWindow", s.fit_window), ("CenterWindow", s.center), ("HideToolbar", s.no_bars), ("HideMenubar", s.no_menu)] {
                    if on {
                        v.set(k, true);
                    } else {
                        v.remove(k);
                    }
                }
                if s.rtl {
                    v.set("Direction", name("R2L"));
                } else {
                    v.remove("Direction");
                }
                let view = match s.zoom.as_str() {
                    "Fit" => View::Fit,
                    "FitH" => View::FitWidth(None),
                    z => View::At(None, None, z.parse::<f64>().ok().map(|z| z / 100.)),
                };
                let any = s.page > 1 || !s.zoom.is_empty();
                d.edit(root, |c| {
                    for (k, x) in [("PageMode", &s.panel), ("PageLayout", &s.layout)] {
                        if x.is_empty() {
                            c.remove(k);
                        } else {
                            c.set(k, name(x));
                        }
                    }
                    if v.is_empty() {
                        c.remove("ViewerPreferences");
                    } else {
                        c.set("ViewerPreferences", v);
                    }
                    if any {
                        c.set("OpenAction", Dest { page, view }.to_obj());
                    } else {
                        c.remove("OpenAction");
                    }
                });
            });
        }
    }
}

/// Follow what the file says about how it should open.
pub fn start_view(app: &mut App) {
    let Some(t) = app.tab() else { return };
    let s = read_start(t);
    let dest = open_dest(t);
    t.panel = match s.panel.as_str() {
        "UseOutlines" => Some(crate::command::Panel::Bookmarks),
        "UseThumbs" => Some(crate::command::Panel::Pages),
        "UseAttachments" => Some(crate::command::Panel::Attachments),
        "UseOC" => Some(crate::command::Panel::Layers),
        _ => t.panel,
    };
    use crate::view::Mode;
    let v = t.view();
    if let Some((m, cover)) = match s.layout.as_str() {
        "SinglePage" => Some((Mode::Single, false)),
        "OneColumn" => Some((Mode::Continuous, false)),
        "TwoPageLeft" => Some((Mode::Two, false)),
        "TwoColumnLeft" => Some((Mode::TwoContinuous, false)),
        "TwoPageRight" => Some((Mode::Two, true)),
        "TwoColumnRight" => Some((Mode::TwoContinuous, true)),
        _ => None,
    } {
        v.mode = m;
        v.cover = cover;
    }
    let first = t.page_id(0);
    if let Some(d) = dest.filter(|d| d.page != first || d.view != View::Fit)
        && let Some(i) = t.places().get(&d.page).copied()
    {
        let doc = t.doc.clone();
        t.view().show_dest(&doc, i, &d);
        t.view().back.clear();
    }
}
