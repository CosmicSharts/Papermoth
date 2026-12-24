//! Working with whole pages.

use crate::act::Sel;
use crate::app::{App, Shared};
use crate::command::{Cmd, Tool};
use crate::dialogs::{Dialog, Pages, Say, Which, buttons, problem, read_pages, show_pages};
use crate::files::{Opened, read, stem};
use crate::kit;
use crate::platform::{self, Ask, Picked};
use crate::prefs::Unit;
use crate::tab::{Tab, Touch};
use egui::{Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use papermoth_core::info::LabelRange;
use papermoth_core::pages::{Split, split};
use papermoth_core::render::Paint;
use papermoth_core::{Doc, Id, SaveOptions};
use std::path::PathBuf;
use std::sync::Arc;

/// The pages chosen in the thumbnails, or the one in front.
pub fn chosen(t: &Tab) -> Vec<usize> {
    let n = t.doc.page_count();
    if t.picked.is_empty() { vec![t.page()] } else { t.picked.iter().copied().filter(|p| *p < n).collect() }
}
fn ids(t: &Tab, v: &[usize]) -> Vec<Id> {
    let all = t.doc.page_ids();
    v.iter().filter_map(|i| all.get(*i).copied()).collect()
}

pub fn command(app: &mut App, c: Cmd) {
    app.finish_work();
    let Some((t, s)) = app.both() else { return };
    match c {
        Cmd::RotateLeft | Cmd::RotateRight => {
            let v = chosen(t);
            rotate(t, &v, if c == Cmd::RotateLeft { -90 } else { 90 });
        }
        Cmd::InsertBlank => {
            let at = chosen(t).last().map_or(0, |i| i + 1);
            let p = t.page_id(at.saturating_sub(1));
            let (w, h) = t.doc.page_size(p);
            t.change("Insert Page", Touch::Order, |d| d.insert_blank(at, w, h));
            t.picked = [at].into();
            t.view().go_page(at, true);
        }
        Cmd::DuplicatePages => {
            let v = chosen(t);
            let at = v.last().map_or(0, |i| i + 1);
            let p = ids(t, &v);
            t.change("Duplicate Pages", Touch::Order, |d| {
                let from = d.clone();
                d.import_pages(&from, &p, at)
            });
            t.picked = (at..at + v.len()).collect();
            t.thumb_goto = Some(at);
        }
        // The Delete key in the thumbnails.
        Cmd::Delete => {
            let v = chosen(t);
            delete(t, s, &v);
        }
        Cmd::DeletePages if !t.picked.is_empty() => {
            let v = chosen(t);
            delete(t, s, &v);
        }
        Cmd::DeletePages => app.show_dialog(Delete { pages: Pages::new(app.tabs.get(app.now), Which::Now), why: String::new() }),
        Cmd::InsertPages => ask_insert(app),
        Cmd::InsertClipboard => app.s.cmds.push(Cmd::Paste),
        Cmd::ExtractPages => {
            app.show_dialog(Extract { pages: Pages::new(app.tabs.get(app.now), Which::Now), remove: false, single: false, why: String::new() })
        }
        Cmd::ReplacePages => ask_replace(app),
        Cmd::SplitDocument => app.show_dialog(SplitUp { how: 0, every: 1, mb: 10., at: String::new(), why: String::new(), count: None }),
        Cmd::CropPages => {
            // A box drawn with the tool is applied at once.
            if let Sel::Box { page, rect, tool: Tool::Crop } = t.sel.clone() {
                let v = vec![page];
                crop_to(t, &v, rect);
                s.tool_used();
                return;
            }
            let c = Crop::new(t);
            app.show_dialog(c);
        }
        Cmd::RotatePages => app.show_dialog(Rotate { pages: Pages::new(app.tabs.get(app.now), Which::All), how: 0, shape: 0, why: String::new() }),
        Cmd::NumberPages => {
            let r = t.doc.label_ranges();
            let v = chosen(t);
            let from = if t.picked.is_empty() { 0 } else { v[0] };
            let a = r.iter().rev().find(|r| r.from <= from).cloned();
            app.show_dialog(Number {
                pages: Pages::new(app.tabs.get(app.now), Which::All),
                style: a.as_ref().map_or(Some('D'), |a| a.style),
                prefix: a.as_ref().map_or(String::new(), |a| a.prefix.clone()),
                start: 1,
                why: String::new(),
            });
        }
        _ => {}
    }
}

fn rotate(t: &mut Tab, v: &[usize], by: i32) {
    let p = ids(t, v);
    t.change("Rotate Pages", Touch::Shape(p.clone()), |d| p.iter().for_each(|i| d.rotate_page(*i, by)));
}

fn delete(t: &mut Tab, s: &mut Shared, v: &[usize]) {
    if v.len() >= t.doc.page_count() {
        return s.say("A document needs at least one page.", true);
    }
    let p = ids(t, v);
    t.change("Delete Pages", Touch::Order, |d| d.delete_pages(&p));
    t.picked.clear();
    let at = v[0].min(t.doc.page_count() - 1);
    t.pick_from = at;
    let key = crate::command::show_key(&s.prefs.key(Cmd::Undo));
    s.say(&format!("Deleted {}. {key} brings {} back.", if v.len() == 1 { "1 page".into() } else { format!("{} pages", v.len()) }, if v.len() == 1 { "it" } else { "them" }), false);
}

// ---- Dialogs -----------------------------------------------------------------------------

struct Delete {
    pages: Pages,
    why: String,
}
impl Dialog for Delete {
    fn title(&self) -> String {
        "Delete Pages".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        self.pages.show(ui, &app.s, app.tabs.get(app.now), true);
        problem(ui, &self.why);
        match buttons(ui, &["Delete", "Cancel"], true) {
            Some(0) => {
                let Some((t, s)) = app.both() else { return true };
                match self.pages.get(t) {
                    Ok(v) => {
                        delete(t, s, &v);
                        true
                    }
                    Err(e) => {
                        self.why = e;
                        false
                    }
                }
            }
            x => x.is_some(),
        }
    }
}

struct Extract {
    pages: Pages,
    remove: bool,
    single: bool,
    why: String,
}
impl Dialog for Extract {
    fn title(&self) -> String {
        "Extract Pages".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        self.pages.show(ui, &app.s, app.tabs.get(app.now), true);
        ui.add_space(6.);
        ui.checkbox(&mut self.remove, "Delete the pages from this document afterwards");
        ui.checkbox(&mut self.single, "Every page as a file of its own");
        problem(ui, &self.why);
        match buttons(ui, &["Extract", "Cancel"], true) {
            Some(0) => {
                let Some((t, s)) = app.both() else { return true };
                let v = match self.pages.get(t) {
                    Ok(v) => v,
                    Err(e) => {
                        self.why = e;
                        return false;
                    }
                };
                if self.remove && v.len() >= t.doc.page_count() {
                    self.why = "All pages would be gone from this document. Use Save a Copy for that.".into();
                    return false;
                }
                let doc = t.doc.clone();
                let p = ids(t, &v);
                let name = stem(&t.name);
                if self.remove {
                    delete(t, s, &v);
                }
                if self.single {
                    let parts = v.iter().zip(&p).map(|(i, p)| (format!("{name} page {}", i + 1), vec![*p])).collect();
                    save_parts(app, doc, parts);
                } else {
                    let d = doc.extract(&p);
                    app.add_tab(d, &format!("{name} pages {}.pdf", show_pages(&v)), None, "");
                    if let Some(t) = app.tab() {
                        t.mark_new();
                    }
                }
                true
            }
            x => x.is_some(),
        }
    }
}

/// Write several parts of a document into a folder.
pub fn save_parts(app: &mut App, doc: Doc, parts: Vec<(String, Vec<Id>)>) {
    let a = Ask::new("Folder for the Files", &[]).within(&app.s.prefs.last_folder.clone());
    platform::ask_folder(app, a, move |app, dir| {
        let n = parts.len();
        let mut k = 0;
        let mut names = std::collections::HashSet::new();
        app.s.service.task("Splitting", n, move |_, prog| {
            let end = |t: String, bad: bool, dir: PathBuf| -> Option<crate::service::After> {
                Some(Box::new(move |app: &mut App| {
                    app.say(&t, bad);
                    if !bad {
                        platform::open_with_system(&dir);
                    }
                }))
            };
            if prog.stopped() {
                return end(format!("Stopped after {k} files."), true, dir.clone());
            }
            let Some((name, pages)) = parts.get(k) else { return end(format!("Saved {n} files."), false, dir.clone()) };
            // Names must be allowed everywhere and must not replace each other.
            let clean = clean_name(name);
            let mut file = format!("{clean}.pdf");
            let mut i = 2;
            while names.contains(&file.to_lowercase()) || dir.join(&file).exists() {
                file = format!("{clean} ({i}).pdf");
                i += 1;
            }
            names.insert(file.to_lowercase());
            let d = doc.extract(pages);
            if let Err(e) = crate::files::write_doc(&d, &dir.join(&file), &SaveOptions { rewrite: true, ..Default::default() }) {
                return end(crate::files::plain_error(&e, &file), true, dir.clone());
            }
            k += 1;
            prog.step();
            None
        });
    });
}

/// A file name without signs that some systems refuse.
pub fn clean_name(n: &str) -> String {
    let t: String = n.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t: String = t.trim_matches(['.', ' ']).chars().take(100).collect();
    if t.is_empty() { "part".into() } else { t }
}

struct SplitUp {
    how: usize,
    every: usize,
    mb: f64,
    at: String,
    why: String,
    count: Option<(String, usize)>,
}
impl SplitUp {
    fn split(&self, n: usize) -> Result<Split, String> {
        Ok(match self.how {
            0 => Split::Every(self.every),
            1 => Split::Bookmarks,
            2 => Split::Size((self.mb * 1e6) as usize),
            _ => Split::At(read_pages(&self.at, n)?),
        })
    }
}
impl Dialog for SplitUp {
    fn title(&self) -> String {
        "Split Document".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let Some(t) = app.tabs.get(app.now) else { return true };
        let n = t.doc.page_count();
        ui.label("Begin a new file");
        ui.add_space(4.);
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.how, 0, "after every");
            if ui.add(egui::DragValue::new(&mut self.every).range(1..=n)).accessible_name("Pages in each file").changed() {
                self.how = 0;
            }
            ui.label(if self.every == 1 { "page" } else { "pages" });
        });
        ui.radio_value(&mut self.how, 1, "at every main bookmark");
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.how, 2, "when a file reaches");
            if ui.add(egui::DragValue::new(&mut self.mb).range(0.1..=2000.).speed(0.1).suffix(" MB")).accessible_name("Size of each file").changed() {
                self.how = 2;
            }
        });
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.how, 3, "at the pages");
            if ui.add(egui::TextEdit::singleline(&mut self.at).hint_text("5, 9, 20").desired_width(130.)).accessible_name("At the pages").changed() {
                self.how = 3;
            }
        });
        // How many files that makes.
        let key = format!("{}/{}/{}/{}", self.how, self.every, self.mb, self.at);
        if self.count.as_ref().is_none_or(|c| c.0 != key) {
            let k = self.split(n).map(|h| split(&t.doc, &h).len()).unwrap_or(0);
            self.count = Some((key, k));
        }
        let k = self.count.as_ref().map_or(0, |c| c.1);
        ui.add_space(8.);
        ui.weak(match k {
            0 => "Type the pages where a new file begins.".to_string(),
            1 => "That makes only one file.".to_string(),
            k => format!("That makes {k} files."),
        });
        problem(ui, &self.why);
        match buttons(ui, &["Split…", "Cancel"], k > 1) {
            Some(0) => {
                let h = match self.split(n) {
                    Ok(h) => h,
                    Err(e) => {
                        self.why = e;
                        return false;
                    }
                };
                let name = stem(&t.name);
                let doc = t.doc.clone();
                let parts = split(&doc, &h).into_iter().map(|(p, v)| (format!("{name} {p}"), v)).collect();
                save_parts(app, doc, parts);
                true
            }
            x => x.is_some(),
        }
    }
}

struct Rotate {
    pages: Pages,
    how: usize,
    /// 0 any, 1 upright, 2 wide pages only.
    shape: usize,
    why: String,
}
impl Dialog for Rotate {
    fn title(&self) -> String {
        "Rotate Pages".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.horizontal(|ui| {
            for (i, n) in ["Clockwise", "Counterclockwise", "Upside down"].iter().enumerate() {
                ui.radio_value(&mut self.how, i, *n);
            }
        });
        self.pages.show(ui, &app.s, app.tabs.get(app.now), true);
        ui.horizontal(|ui| {
            for (i, n) in ["Any shape", "Upright pages only", "Wide pages only"].iter().enumerate() {
                ui.radio_value(&mut self.shape, i, *n);
            }
        });
        problem(ui, &self.why);
        match buttons(ui, &["Rotate", "Cancel"], true) {
            Some(0) => {
                let Some(t) = app.tab() else { return true };
                match self.pages.get(t) {
                    Ok(v) => {
                        let v: Vec<usize> = v
                            .into_iter()
                            .filter(|i| {
                                let (w, h) = t.doc.page_size(t.page_id(*i));
                                self.shape == 0 || (self.shape == 2) == (w > h)
                            })
                            .collect();
                        rotate(t, &v, [90, -90, 180][self.how]);
                        true
                    }
                    Err(e) => {
                        self.why = e;
                        false
                    }
                }
            }
            x => x.is_some(),
        }
    }
}

struct Number {
    pages: Pages,
    style: Option<char>,
    prefix: String,
    start: usize,
    why: String,
}
impl Dialog for Number {
    fn title(&self) -> String {
        "Number Pages".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.label("Gives pages the names that are shown under the thumbnails and used by Go to Page. Nothing is printed on the pages.");
        self.pages.show(ui, &app.s, app.tabs.get(app.now), false);
        kit::heading(ui, &app.s, "Names");
        const S: [(Option<char>, &str); 6] =
            [(Some('D'), "1, 2, 3"), (Some('r'), "i, ii, iii"), (Some('R'), "I, II, III"), (Some('a'), "a, b, c"), (Some('A'), "A, B, C"), (None, "No number")];
        kit::row(ui, 90., "Style", |ui| {
            let shown = S.iter().find(|x| x.0 == self.style).map_or("", |x| x.1);
            kit::combo("style").selected_text(shown).show_ui(ui, |ui| {
                for (k, n) in S {
                    ui.selectable_value(&mut self.style, k, n);
                }
            });
        });
        kit::row(ui, 90., "Before it", |ui| ui.add(egui::TextEdit::singleline(&mut self.prefix).hint_text("A-").desired_width(100.)).accessible_name("Before it"));
        kit::row(ui, 90., "Start at", |ui| ui.add(egui::DragValue::new(&mut self.start).range(1..=99999)));
        let l = LabelRange { from: 0, style: self.style, prefix: self.prefix.clone(), start: self.start };
        ui.weak(format!("{}, {}, {} …", l.label(0), l.label(1), l.label(2)));
        problem(ui, &self.why);
        match buttons(ui, &["OK", "Cancel"], true) {
            Some(0) => {
                let Some(t) = app.tab() else { return true };
                match self.pages.get(t) {
                    Ok(v) => {
                        let n = t.doc.page_count();
                        let (a, b) = (v[0].min(v[v.len() - 1]), v[0].max(v[v.len() - 1]) + 1);
                        let old = t.doc.label_ranges();
                        let mut r: Vec<LabelRange> = old.iter().filter(|r| r.from < a || r.from >= b).cloned().collect();
                        if r.is_empty() && a > 0 {
                            r.push(LabelRange { from: 0, style: Some('D'), prefix: String::new(), start: 1 });
                        }
                        r.push(LabelRange { from: a, ..l });
                        // What comes after goes on as it was.
                        if b < n && !r.iter().any(|x| x.from == b) {
                            let was = old.iter().rev().find(|x| x.from <= b);
                            let (style, prefix, start) = was.map_or((Some('D'), String::new(), b + 1), |w| (w.style, w.prefix.clone(), w.start + b - w.from));
                            r.push(LabelRange { from: b, style, prefix, start });
                        }
                        r.sort_by_key(|x| x.from);
                        t.change("Number Pages", Touch::None, |d| d.set_label_ranges(&r));
                        true
                    }
                    Err(e) => {
                        self.why = e;
                        false
                    }
                }
            }
            x => x.is_some(),
        }
    }
}

// ---- Inserting and replacing -------------------------------------------------------------

/// Read files one after another in the background, then go on in the window.
pub fn read_all(app: &mut App, v: Vec<Picked>, then: impl FnOnce(&mut App, Vec<(String, Doc)>) + Send + 'static) {
    let n = v.len();
    let mut out: Vec<(String, Doc)> = vec![];
    let mut bad: Vec<String> = vec![];
    let mut k = 0;
    let mut then = Some(then);
    app.s.service.task(if n == 1 { "Reading" } else { "Reading files" }, n, move |_, prog| {
        if prog.stopped() {
            return crate::service::nothing();
        }
        if let Some(f) = v.get(k) {
            match read(f, "") {
                Opened::Doc(d, _) | Opened::Made(d) => out.push((f.name.clone(), *d)),
                Opened::Password(_) => bad.push(format!("{} needs a password. Open it first, then add it from the open documents.", f.name)),
                Opened::Bad(e) => bad.push(format!("{}: {e}", f.name)),
            }
            k += 1;
            prog.step();
            return None;
        }
        let (out, bad, then) = (std::mem::take(&mut out), std::mem::take(&mut bad), then.take()?);
        Some(Box::new(move |app: &mut App| {
            if !out.is_empty() {
                then(app, out);
            }
            if !bad.is_empty() && app.dialog.is_none() {
                app.show_dialog(Say::new("Some Files Were Left Out", &bad.join("\n")));
            } else if !bad.is_empty() {
                app.say(&bad.join("\n"), true);
            }
        }))
    });
}

/// Files dropped between the thumbnails.
pub fn insert_files(app: &mut App, v: Vec<Picked>, at: usize) {
    read_all(app, v, move |app, docs| insert_docs(app, docs, at, true));
}

fn insert_docs(app: &mut App, docs: Vec<(String, Doc)>, at: usize, marks: bool) {
    let Some(t) = app.tab() else { return };
    let mut at = at.min(t.doc.page_count());
    let first = at;
    t.change("Insert Pages", Touch::Order, |d| {
        for (name, x) in &docs {
            let all = x.page_ids();
            let s = stem(name);
            d.import_document(x, &all, at, (marks && docs.len() > 1).then_some(&s));
            at += all.len();
        }
    });
    t.picked = (first..at).collect();
    t.pick_from = first;
    t.thumb_goto = Some(first);
    t.view().go_page(first, true);
    app.say(&format!("Inserted {} pages.", at - first), false);
}

fn ask_insert(app: &mut App) {
    let a = Ask::new("Insert Pages from", &[platform::READABLE]).within(&app.s.prefs.last_folder.clone());
    platform::ask_open(app, a, true, |app, v| {
        read_all(app, v, |app, docs| {
            let Some(t) = app.tab() else { return };
            let at = t.page() + 1;
            app.show_dialog(Insert { docs, after: true, at, text: String::new(), why: String::new() });
        });
    });
}

struct Insert {
    docs: Vec<(String, Doc)>,
    after: bool,
    at: usize,
    text: String,
    why: String,
}
impl Dialog for Insert {
    fn title(&self) -> String {
        "Insert Pages".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let n = app.tab().map_or(0, |t| t.doc.page_count());
        for (f, d) in self.docs.iter().take(8) {
            ui.label(format!("{f}  ({} pages)", d.page_count()));
        }
        if self.docs.len() > 8 {
            ui.label(format!("and {} more files", self.docs.len() - 8));
        }
        if self.docs.len() == 1 {
            kit::row(ui, 90., "Pages", |ui| ui.add(egui::TextEdit::singleline(&mut self.text).hint_text("All").desired_width(150.)).accessible_name("Pages"));
        }
        kit::heading(ui, &app.s, "Place");
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.after, true, "After");
            ui.radio_value(&mut self.after, false, "Before");
            ui.label("page");
            ui.add(egui::DragValue::new(&mut self.at).range(1..=n)).accessible_name("Page");
            ui.label(format!("of {n}"));
        });
        problem(ui, &self.why);
        match buttons(ui, &["Insert", "Cancel"], true) {
            Some(0) => {
                let mut docs = std::mem::take(&mut self.docs);
                if docs.len() == 1 && !self.text.trim().is_empty() {
                    match read_pages(&self.text, docs[0].1.page_count()) {
                        Ok(v) => {
                            let all = docs[0].1.page_ids();
                            let v: Vec<Id> = v.iter().map(|i| all[*i]).collect();
                            docs[0].1 = docs[0].1.extract(&v);
                        }
                        Err(e) => {
                            self.docs = docs;
                            self.why = e;
                            return false;
                        }
                    }
                }
                insert_docs(app, docs, if self.after { self.at } else { self.at - 1 }, true);
                true
            }
            x => x.is_some(),
        }
    }
}

fn ask_replace(app: &mut App) {
    let a = Ask::new("Take the New Pages from", &[platform::READABLE]).within(&app.s.prefs.last_folder.clone());
    platform::ask_open(app, a, false, |app, v| {
        read_all(app, v, |app, mut docs| {
            let Some(t) = app.tab() else { return };
            let v = chosen(t);
            let (name, doc) = docs.remove(0);
            app.show_dialog(Replace { name, doc, which: show_pages(&v), from: 1, why: String::new() });
        });
    });
}

struct Replace {
    name: String,
    doc: Doc,
    which: String,
    from: usize,
    why: String,
}
impl Dialog for Replace {
    fn title(&self) -> String {
        "Replace Pages".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let m = self.doc.page_count();
        ui.label("Comments, links and form fields on the old pages stay where they are.");
        ui.add_space(6.);
        kit::row(ui, 150., "Replace the pages", |ui| ui.add(egui::TextEdit::singleline(&mut self.which).desired_width(110.)));
        kit::row(ui, 150., "with those from page", |ui| {
            ui.add(egui::DragValue::new(&mut self.from).range(1..=m));
            ui.label(format!("of {} ({m} pages)", self.name));
        });
        problem(ui, &self.why);
        match buttons(ui, &["Replace", "Cancel"], true) {
            Some(0) => {
                let Some(t) = app.tab() else { return true };
                let v = match read_pages(&self.which, t.doc.page_count()) {
                    Ok(v) => v,
                    Err(e) => {
                        self.why = e;
                        return false;
                    }
                };
                if self.from - 1 + v.len() > m {
                    self.why = format!("The other file has only {} pages from there on.", m + 1 - self.from);
                    return false;
                }
                let p = ids(t, &v);
                let new = self.doc.page_ids();
                t.change("Replace Pages", Touch::Shape(p.clone()), |d| {
                    for (i, p) in p.iter().enumerate() {
                        d.replace_page(*p, &self.doc, new[self.from - 1 + i]);
                    }
                });
                true
            }
            x => x.is_some(),
        }
    }
}

// ---- Cropping ----------------------------------------------------------------------------

/// Crop pages to a box given on the page in front. Pages of another size keep the same margins.
fn crop_to(t: &mut Tab, pages: &[Id], rect: kurbo::Rect) {
    t.change("Crop Pages", Touch::Shape(pages.to_vec()), |d| pages.iter().for_each(|p| d.crop_page(*p, rect)));
    t.sel = Sel::None;
}

/// Where the ink of a page is, in page space.
pub fn ink_box(s: &mut Shared, doc: &Doc, page: Id) -> Option<kurbo::Rect> {
    let (w, h) = doc.page_size(page);
    let k = 1.5f64.min(1600. / w.max(h));
    let t = s.service.painter.whole(doc, page, k, &Paint::default());
    let (mut x0, mut y0, mut x1, mut y1) = (t.w, t.h, 0, 0);
    for y in 0..t.h {
        for x in 0..t.w {
            let p = &t.rgba[(y * t.w + x) * 4..][..3];
            if p.iter().any(|c| *c < 244) {
                x0 = x0.min(x);
                x1 = x1.max(x + 1);
                y0 = y0.min(y);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 {
        return None;
    }
    let r = kurbo::Rect::new(x0 as f64 / k, y0 as f64 / k, x1 as f64 / k, y1 as f64 / k);
    Some(doc.page_matrix(page).inverse().transform_rect_bbox(r))
}

struct Crop {
    pages: Pages,
    /// Left, top, right, bottom, as seen, in points from the full page.
    m: [f64; 4],
    page: Id,
    size: (f64, f64),
    pic: Option<egui::TextureHandle>,
    white: bool,
    why: String,
}
impl Crop {
    fn new(t: &Tab) -> Self {
        let page = t.page_id(t.page());
        let mut d = t.doc.clone();
        let old = d.crop_box(page);
        d.uncrop_page(page);
        let m = d.page_matrix(page);
        let r = m.transform_rect_bbox(old);
        let (w, h) = d.page_size(page);
        Self { pages: Pages::new(Some(t), Which::Now), m: [r.x0, r.y0, w - r.x1, h - r.y1], page, size: (w, h), pic: None, white: false, why: String::new() }
    }
}
impl Dialog for Crop {
    fn title(&self) -> String {
        "Crop Pages".into()
    }
    fn width(&self) -> f32 {
        620.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let Some((t, s)) = app.both() else { return true };
        let page = self.page;
        if self.pic.is_none() {
            let mut d = t.doc.clone();
            d.uncrop_page(page);
            let k = (250. / self.size.0).min(300. / self.size.1) * s.ctx.pixels_per_point() as f64;
            let img = s.service.painter.whole(&d, page, k, &Paint::default());
            self.pic = Some(s.ctx.load_texture("crop", crate::service::image(img, false), egui::TextureOptions::LINEAR));
        }
        let u = s.prefs.unit;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(300.);
                kit::heading(ui, s, "Cut off");
                for (i, n) in [(1, "Top"), (3, "Bottom"), (0, "Left"), (2, "Right")] {
                    kit::row(ui, 80., n, |ui| {
                        let mut v = self.m[i] / u.points();
                        let max = if i % 2 == 0 { self.size.0 } else { self.size.1 } / u.points();
                        let e = egui::DragValue::new(&mut v).range(0.0..=max).speed(if u == Unit::Inch { 0.02 } else { 0.5 }).max_decimals(2).suffix(format!(" {}", u.short()));
                        if ui.add(e).changed() {
                            self.m[i] = v * u.points();
                            self.white = false;
                        }
                    });
                }
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    if ui.button("White Margins").on_hover_text("Cut to what is printed, on every page by itself").clicked() {
                        let mut d = t.doc.clone();
                        d.uncrop_page(page);
                        if let Some(b) = ink_box(s, &d, page) {
                            let r = d.page_matrix(page).transform_rect_bbox(b).inflate(6., 6.);
                            self.m = [r.x0.max(0.), r.y0.max(0.), (self.size.0 - r.x1).max(0.), (self.size.1 - r.y1).max(0.)];
                            self.white = true;
                        }
                    }
                    if ui.button("Whole Page").on_hover_text("Take back earlier cropping").clicked() {
                        self.m = [0.; 4];
                        self.white = false;
                    }
                });
                if self.white {
                    ui.weak("Each page is cut to its own print.");
                }
                self.pages.show(ui, s, Some(t), true);
            });
            let (r, _) = ui.allocate_exact_size(vec2(272., 312.), Sense::hover());
            if let Some(p) = &self.pic {
                let z = p.resolution_vec2() / ui.ctx().pixels_per_point();
                let q = Rect::from_center_size(r.center(), z);
                ui.painter().image(p.id(), q, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), egui::Color32::WHITE);
                let k = z.x / self.size.0 as f32;
                let c = Rect::from_min_max(q.min + vec2(self.m[0] as f32, self.m[1] as f32) * k, q.max - vec2(self.m[2] as f32, self.m[3] as f32) * k);
                for x in [
                    Rect::from_min_max(q.min, pos2(q.max.x, c.min.y)),
                    Rect::from_min_max(pos2(q.min.x, c.max.y), q.max),
                    Rect::from_min_max(pos2(q.min.x, c.min.y), pos2(c.min.x, c.max.y)),
                    Rect::from_min_max(pos2(c.max.x, c.min.y), pos2(q.max.x, c.max.y)),
                ] {
                    if x.is_positive() {
                        ui.painter().rect_filled(x, 0., egui::Color32::from_black_alpha(110));
                    }
                }
                ui.painter().rect_stroke(c, 0., Stroke::new(1.5, s.look.accent), StrokeKind::Outside);
                ui.painter().rect_stroke(q, 0., Stroke::new(1., s.look.edge), StrokeKind::Outside);
            }
        });
        let ok = self.m[0] + self.m[2] < self.size.0 - 5. && self.m[1] + self.m[3] < self.size.1 - 5.;
        problem(ui, &self.why);
        ui.weak("What is cut off stays in the file and can be brought back. To remove something for good, use redaction.");
        match buttons(ui, &["Crop", "Cancel"], ok) {
            Some(0) => {
                let v = match self.pages.get(t) {
                    Ok(v) => ids(t, &v),
                    Err(e) => {
                        self.why = e;
                        return false;
                    }
                };
                let m = self.m;
                if self.white {
                    let doc = t.doc.clone();
                    let mut boxes = vec![];
                    let tab = t.id;
                    let mut k = 0;
                    s.service.task("Looking at the margins", v.len(), move |painter, prog| {
                        if prog.stopped() {
                            return crate::service::nothing();
                        }
                        let Some(p) = v.get(k) else {
                            let b = std::mem::take(&mut boxes);
                            return Some(Box::new(move |app: &mut App| {
                                let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) else { return };
                                let b: Vec<(Id, kurbo::Rect)> = b;
                                t.change("Crop Pages", Touch::Shape(b.iter().map(|x| x.0).collect()), |d| b.iter().for_each(|(p, r)| d.crop_page(*p, *r)));
                            }));
                        };
                        let mut d = doc.clone();
                        d.uncrop_page(*p);
                        if let Some(b) = ink_of(painter, &d, *p) {
                            boxes.push((*p, b.inflate(6., 6.)));
                        }
                        k += 1;
                        prog.step();
                        None
                    });
                    return true;
                }
                t.change("Crop Pages", Touch::Shape(v.clone()), |d| {
                    for p in &v {
                        d.uncrop_page(*p);
                        let (w, h) = d.page_size(*p);
                        let r = kurbo::Rect::new(m[0], m[1], w - m[2], h - m[3]);
                        if r.width() > 5. && r.height() > 5. {
                            let b = d.page_matrix(*p).inverse().transform_rect_bbox(r);
                            d.crop_page(*p, b);
                        }
                    }
                });
                true
            }
            x => x.is_some(),
        }
    }
}
fn ink_of(painter: &mut papermoth_core::render::Painter, doc: &Doc, page: Id) -> Option<kurbo::Rect> {
    let (w, h) = doc.page_size(page);
    let k = 1.5f64.min(1600. / w.max(h));
    let t = painter.whole(doc, page, k, &Paint::default());
    let mut b: Option<(usize, usize, usize, usize)> = None;
    for (i, p) in t.rgba.chunks_exact(4).enumerate() {
        if p[..3].iter().any(|c| *c < 244) {
            let (x, y) = (i % t.w, i / t.w);
            b = Some(b.map_or((x, y, x + 1, y + 1), |b| (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1))));
        }
    }
    let b = b?;
    let r = kurbo::Rect::new(b.0 as f64 / k, b.1 as f64 / k, b.2 as f64 / k, b.3 as f64 / k);
    Some(doc.page_matrix(page).inverse().transform_rect_bbox(r))
}

/// The strip under the toolbars while a crop box is drawn.
pub fn crop_options(ui: &mut Ui, s: &mut Shared, t: &mut Tab, page: Id, rect: kurbo::Rect) {
    ui.label(egui::RichText::new("Crop").font(kit::strong(12.5)));
    let u = s.prefs.unit;
    let r = t.doc.page_matrix(page).transform_rect_bbox(rect);
    ui.label(format!("{} × {} {}", u.show(r.width()), u.show(r.height()), u.short()));
    ui.add_space(8.);
    let n = t.doc.page_count();
    if ui.button("Crop This Page").on_hover_text("Or press Enter").clicked() {
        crop_to(t, &[page], rect);
        s.tool_used();
        return;
    }
    if t.picked.len() > 1 && ui.button(format!("Chosen Pages ({})", t.picked.len())).clicked() {
        let v = ids(t, &chosen(t));
        crop_to(t, &v, rect);
        s.tool_used();
        return;
    }
    if n > 1 && ui.button(format!("All {n} Pages")).clicked() {
        let v = t.doc.page_ids().to_vec();
        crop_to(t, &v, rect);
        s.tool_used();
        return;
    }
    if ui.button("Cancel").clicked() {
        t.sel = Sel::None;
    }
}

// ---- Making comments and fields part of the page -----------------------------------------

struct Flat {
    pages: Pages,
    notes: bool,
    fields: bool,
    why: String,
}
pub fn flatten(app: &mut App) {
    app.show_dialog(Flat { pages: Pages::new(app.tabs.get(app.now), Which::All), notes: true, fields: true, why: String::new() });
}
impl Dialog for Flat {
    fn title(&self) -> String {
        "Flatten".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.label("Makes these part of the page, so that they look the same everywhere and can no longer be moved or changed.");
        ui.add_space(6.);
        ui.checkbox(&mut self.notes, "Comments, drawings and stamps");
        ui.checkbox(&mut self.fields, "Form fields with what is filled in");
        self.pages.show(ui, &app.s, app.tabs.get(app.now), false);
        problem(ui, &self.why);
        match buttons(ui, &["Flatten", "Cancel"], self.notes || self.fields) {
            Some(0) => {
                let Some((t, s)) = app.both() else { return true };
                let v = match self.pages.get(t) {
                    Ok(v) => ids(t, &v),
                    Err(e) => {
                        self.why = e;
                        return false;
                    }
                };
                let n = flat(t, &v, self.notes, self.fields);
                s.say(&format!("{n} item{} became part of the page.", if n == 1 { "" } else { "s" }), false);
                true
            }
            x => x.is_some(),
        }
    }
}
pub fn flat(t: &mut Tab, v: &[Id], notes: bool, fields: bool) -> usize {
    use papermoth_core::annots::Kind;
    let n = t.change("Flatten", Touch::Pages(v.to_vec()), |d| {
        if fields {
            d.draw_missing_fields();
        }
        v.iter()
            .map(|p| d.flatten(*p, &|a| if a.kind == Kind::Widget { fields } else { notes && a.kind != Kind::Link && a.kind != Kind::Redact }))
            .sum()
    });
    t.sel = Sel::None;
    n
}

/// Used by the dialog that joins files.
pub fn shared_doc(d: &Doc) -> Arc<Doc> {
    Arc::new(d.clone())
}
