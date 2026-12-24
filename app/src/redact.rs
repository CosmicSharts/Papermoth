//! Taking things out for good: what to look for, doing it, and showing that it worked.

use crate::act::{Sel, boxed_words, made_by};
use crate::app::{App, Shared};
use crate::command::{Cmd, Tool};
use crate::dialogs::{Dialog, Pages, Say, Which, buttons, lines, problem, show_pages};
use crate::files::stem;
use crate::kit;
use crate::service::Progress;
use crate::tab::{Tab, Touch};
use egui::{Rect, Sense, Stroke, StrokeKind, Ui, vec2};
use kurbo::Point;
use papermoth_core::redact::{Hidden, Removed, marked};
use papermoth_core::render::Painter;
use papermoth_core::search::{Folded, Private, Query, find, find_private};
use papermoth_core::{Doc, Id};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

pub fn command(app: &mut App, c: Cmd) {
    app.finish_work();
    let Some(t) = app.tab() else { return };
    match c {
        Cmd::MarkText => {
            // Words that are chosen on the page are the first to look for.
            let words = match t.sel.words() {
                Some(_) => app.both().map(|(t, s)| crate::act::chosen_words(t, s, true)).unwrap_or_default(),
                None => t.find.words.clone(),
            };
            let words = words.trim().replace('\n', " ");
            app.show_dialog(Search {
                words: if words.chars().count() > 120 { String::new() } else { words },
                whole: false,
                case: false,
                kinds: [false; 7],
                got: Default::default(),
                job: None,
                focus: false,
                why: String::new(),
            });
        }
        Cmd::MarkPages => app.show_dialog(Whole { pages: Pages::new(app.tabs.get(app.now), Which::Now), why: String::new() }),
        Cmd::ApplyRedactions => {
            let (mut n, mut pages) = (0, vec![]);
            for (i, p) in t.doc.page_ids().iter().enumerate() {
                let k = marked(&t.doc, *p).len();
                if k > 0 {
                    n += k;
                    pages.push(i);
                }
            }
            if n == 0 {
                return app.show_dialog(Say::new(
                    "Nothing Is Marked",
                    "Draw boxes with the Redaction tool, or use Search and Redact to find names, numbers and addresses. What you mark is only removed when you apply it.",
                ));
            }
            let files = t.doc.attachments().len();
            app.show_dialog(Apply { n, pages, hidden: true, files, drop_files: files > 0 });
        }
        _ => {}
    }
}

/// A place with words that should go.
#[derive(Clone)]
struct Found {
    page: usize,
    id: Id,
    quads: Vec<[Point; 4]>,
    words: String,
    kind: &'static str,
    on: bool,
}

fn put_marks(t: &mut Tab, s: &mut Shared, v: &[Found]) -> usize {
    if v.is_empty() {
        return 0;
    }
    let base = made_by(Tool::Redact, s);
    let mut p: Vec<Id> = v.iter().map(|f| f.id).collect();
    p.sort_unstable();
    p.dedup();
    t.change("Mark for Redaction", Touch::Pages(p), |d| {
        for f in v {
            let mut a = base.clone();
            a.quads = f.quads.clone();
            a.rect = around(&f.quads);
            d.add_annot(f.id, &a);
        }
    });
    v.len()
}
fn around(q: &[[Point; 4]]) -> kurbo::Rect {
    let mut p = q.iter().flatten();
    let Some(a) = p.next() else { return kurbo::Rect::ZERO };
    p.fold(kurbo::Rect::from_points(*a, *a), |r, p| r.union_pt(*p))
}

// ---- Looking for words -------------------------------------------------------------------

struct Search {
    words: String,
    whole: bool,
    case: bool,
    kinds: [bool; 7],
    got: Arc<Mutex<(Vec<Found>, usize)>>,
    job: Option<Arc<Progress>>,
    focus: bool,
    why: String,
}
impl Search {
    fn start(&mut self, app: &mut App) {
        let Some((t, s)) = app.both() else { return };
        if let Some(j) = self.job.take() {
            j.stop.store(true, Relaxed);
        }
        self.got = Default::default();
        let got = self.got.clone();
        let doc = t.doc.clone();
        let pages = doc.page_ids();
        let q: Vec<Query> = self
            .words
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|w| Query { words: w.into(), whole: self.whole, case: self.case, exact: false })
            .collect();
        let kinds: Vec<(Private, &'static str)> = Private::ALL.iter().zip(self.kinds).filter(|k| k.1).map(|k| *k.0).collect();
        let mut i = 0;
        self.job = Some(s.service.task("Searching", pages.len(), move |painter, prog| {
            if prog.stopped() || i >= pages.len() {
                return crate::service::nothing();
            }
            let id = pages[i];
            let (x, _) = painter.text(&doc, id, &Default::default());
            let mut v: Vec<Found> = vec![];
            let mut add = |r: std::ops::Range<usize>, kind| {
                let quads = x.quads(r.clone());
                if !quads.is_empty() {
                    v.push(Found { page: i, id, quads, words: x.string(r, true).replace('\n', " "), kind, on: true });
                }
            };
            for q in &q {
                find(&x, q).into_iter().for_each(|r| add(r, "Words"));
            }
            for (k, n) in &kinds {
                find_private(&x, *k).into_iter().for_each(|r| add(r, n));
            }
            if let Ok(mut g) = got.lock() {
                g.0.append(&mut v);
                g.1 += x.is_empty() as usize;
            }
            i += 1;
            prog.step();
            None
        }));
    }
}
impl Dialog for Search {
    fn title(&self) -> String {
        "Search and Redact".into()
    }
    fn width(&self) -> f32 {
        560.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.label("Words to look for, one entry to a line:");
        let r = lines(ui, &mut self.words, 3, "Jane Smith").accessible_name("Words to find");
        crate::dialogs::first(ui, &r, &mut self.focus);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.whole, "Whole words only");
            ui.checkbox(&mut self.case, "Same capitals");
        });
        kit::heading(ui, &app.s, "Private details");
        egui::Grid::new("kinds").num_columns(3).spacing(vec2(18., 4.)).show(ui, |ui| {
            for (i, k) in Private::ALL.iter().enumerate() {
                ui.checkbox(&mut self.kinds[i], k.1);
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
        ui.add_space(6.);
        let busy = self.job.as_ref().is_some_and(|j| !j.over.load(Relaxed));
        let ready = !self.words.trim().is_empty() || self.kinds.iter().any(|k| *k);
        ui.horizontal(|ui| {
            if kit::push_if(ui, ready, if self.job.is_some() { "Search Again" } else { "Search" }).clicked() {
                self.start(app);
            }
            if busy && let Some(j) = &self.job {
                ui.label(format!("Page {} of {}", j.done.load(Relaxed), j.total.load(Relaxed)));
            }
        });
        ui.add_space(4.);
        let look = &app.s.look;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 220.), Sense::hover());
        ui.painter().rect(area, 0., look.field, Stroke::new(1., look.edge), StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
        let mut go = None;
        let (mut on, mut n, mut blank) = (0, 0, 0);
        if let Ok(mut g) = self.got.lock() {
            blank = g.1;
            let v = &mut g.0;
            n = v.len();
            if n == 0 && self.job.is_some() && !busy {
                inner.add_space(90.);
                inner.vertical_centered(|ui| ui.weak("Nothing was found."));
            }
            let h = 22.;
            crate::kit::rows(&mut inner, egui::ScrollArea::vertical().auto_shrink([false, false]), h, n, |ui, rows| {
                ui.spacing_mut().item_spacing.y = 0.;
                for i in rows {
                    let f = &mut v[i];
                    let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                    if r.hovered() {
                        ui.painter().rect_filled(q, 0., look.hot.0);
                    }
                    ui.put(Rect::from_min_size(q.min + vec2(4., 1.), vec2(20., h - 2.)), egui::Checkbox::without_text(&mut f.on)).accessible_name(&*f.words);
                    let p = ui.painter();
                    let y = q.center().y;
                    let put = |x: f32, w: f32, t: &str, c| {
                        app.s.piece(p, t, false, 12.5, w, c).middle(p, q.min.x + x, y);
                    };
                    put(30., 60., &format!("Page {}", f.page + 1), look.weak);
                    put(96., 130., f.kind, look.weak);
                    put(232., q.width() - 240., &f.words, look.text);
                    if r.clicked() {
                        go = Some((f.page, f.id, around(&f.quads)));
                    }
                }
            });
        }
        // A click on a line shows the place behind the dialog.
        if let Some((page, id, r)) = go
            && let Some((t, _)) = app.both()
        {
            let m = t.doc.page_matrix(id);
            t.view().reveal(page, m.transform_rect_bbox(r));
        }
        if let Ok(mut g) = self.got.lock() {
            on = g.0.iter().filter(|f| f.on).count();
            if n > 0 {
                ui.horizontal(|ui| {
                    ui.label(format!("{on} of {n} chosen"));
                    if ui.small_button("All").clicked() {
                        g.0.iter_mut().for_each(|f| f.on = true);
                    }
                    if ui.small_button("None").clicked() {
                        g.0.iter_mut().for_each(|f| f.on = false);
                    }
                });
            }
        }
        if blank > 0 {
            problem(ui, &format!("{blank} page{} no text that can be searched, perhaps because of being scanned. Use Recognize Text first, or draw boxes by hand.", if blank == 1 { " has" } else { "s have" }));
        }
        problem(ui, &self.why);
        let name = if on > 0 { format!("Mark {on} for Redaction") } else { "Mark for Redaction".into() };
        match buttons(ui, &[&name, "Close"], on > 0 && !busy) {
            Some(0) => {
                let v: Vec<Found> = self.got.lock().map(|g| g.0.iter().filter(|f| f.on).cloned().collect()).unwrap_or_default();
                if let Some((t, s)) = app.both() {
                    let k = put_marks(t, s, &v);
                    s.say(&format!("{k} place{} marked. Nothing is removed until you choose Apply Redactions.", if k == 1 { " is" } else { "s are" }), false);
                }
                true
            }
            x => x.is_some(),
        }
    }
    fn closed(self: Box<Self>, _: &mut App) {
        if let Some(j) = &self.job {
            j.stop.store(true, Relaxed);
        }
    }
}

struct Whole {
    pages: Pages,
    why: String,
}
impl Dialog for Whole {
    fn title(&self) -> String {
        "Mark Pages to Redact".into()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.label("Marks everything on the pages for removal. The pages themselves stay, empty.");
        self.pages.show(ui, &app.s, app.tabs.get(app.now), true);
        problem(ui, &self.why);
        match buttons(ui, &["Mark", "Cancel"], true) {
            Some(0) => {
                let Some((t, s)) = app.both() else { return true };
                match self.pages.get(t) {
                    Ok(v) => {
                        let base = made_by(Tool::Redact, s);
                        let p: Vec<Id> = v.iter().map(|i| t.page_id(*i)).collect();
                        t.change("Mark for Redaction", Touch::Pages(p.clone()), |d| {
                            for p in &p {
                                let mut a = base.clone();
                                a.rect = d.media_box(*p);
                                d.add_annot(*p, &a);
                            }
                        });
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

// ---- Doing it ----------------------------------------------------------------------------

struct Apply {
    n: usize,
    pages: Vec<usize>,
    hidden: bool,
    files: usize,
    drop_files: bool,
}
impl Dialog for Apply {
    fn title(&self) -> String {
        "Apply Redactions".into()
    }
    fn width(&self) -> f32 {
        470.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let n = self.n;
        let what = if n == 1 { "the 1 mark".into() } else { format!("the {n} marks") };
        let list = show_pages(&self.pages);
        let on = if self.pages.len() == 1 { format!("on page {list}") } else if list.len() < 60 { format!("on pages {list}") } else { format!("on {} pages", self.pages.len()) };
        let c = app.s.look.text;
        let w = ui.available_width();
        app.s.say_wrapped(ui, &format!("This removes everything under {what} {on}: the words, those parts of pictures, and drawings. It is taken out of the file, not just covered."), w, c);
        if app.tabs.get(app.now).is_some_and(|t| t.doc.is_signed()) {
            ui.add_space(4.);
            app.s.say_wrapped(ui, "This document is signed. Its signatures are not valid for the result, which is a new file.", w, c);
        }
        ui.add_space(8.);
        ui.checkbox(&mut self.hidden, "Take out hidden details as well")
            .on_hover_text("The author's name and dates, earlier versions kept in the file, text that cannot be seen, parts cut off by cropping, scripts, and small pictures of the pages");
        if self.files > 0 {
            ui.checkbox(&mut self.drop_files, format!("Take out the {} inside this one", if self.files == 1 { "file".into() } else { format!("{} files", self.files) }));
        }
        match buttons(ui, &["Remove for Good", "Cancel"], true) {
            Some(0) => {
                self.go(app);
                true
            }
            x => x.is_some(),
        }
    }
}
impl Apply {
    fn go(&self, app: &mut App) {
        let Some((t, s)) = app.both() else { return };
        let (id, doc, rev) = (t.id, t.doc.clone(), t.doc.rev());
        let mut hidden: Vec<Hidden> = vec![];
        if self.hidden {
            hidden = Hidden::ALL.into_iter().filter(|h| h.usual() && *h != Hidden::Attachments).collect();
        }
        if self.drop_files {
            hidden.push(Hidden::Attachments);
        }
        let pages = self.pages.len();
        let total = doc.page_count() * (2 + self.hidden as usize);
        s.service.task("Removing", total, move |painter, prog| {
            let mut d = doc.clone();
            let mut step = |_: usize| {
                prog.step();
                !prog.stopped()
            };
            let words = under_marks(&doc, painter);
            let got = papermoth_core::redact::apply(&mut d, painter, &mut step);
            if !hidden.is_empty() {
                papermoth_core::redact::sanitize(&mut d, painter, &hidden, &mut step);
            }
            let (more, other) = again(&d, painter, &words, &mut step);
            if prog.stopped() {
                return Some(Box::new(|app: &mut App| app.say("Stopped. Nothing was removed.", true)));
            }
            Some(Box::new(move |app: &mut App| {
                let Some(i) = app.tabs.iter().position(|t| t.id == id) else { return };
                let s = &mut app.s;
                let t = &mut app.tabs[i];
                if t.doc.rev() != rev {
                    return s.say("The document was changed in the meantime, so nothing was removed. Please apply again.", true);
                }
                t.change("Apply Redactions", Touch::All, |x| *x = d);
                t.sel = Sel::None;
                t.relayer();
                // The old file stays as it is, unless its name is chosen again.
                if let Some(p) = t.path.take().and_then(|p| p.parent().map(|p| p.to_path_buf())) {
                    s.prefs.last_folder = p;
                }
                t.name = stem(&t.name).trim_end_matches(" redacted").to_string() + " redacted.pdf";
                app.title();
                app.show_dialog(Proof { got, pages, more, other, id });
            }))
        });
    }
}

/// The words under all marks: what must not be found anywhere afterwards.
fn under_marks(d: &Doc, painter: &mut Painter) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in d.page_ids().iter() {
        let m = marked(d, *p);
        if m.is_empty() {
            continue;
        }
        let (x, _) = painter.text(d, *p, &Default::default());
        for r in m.iter().flat_map(|m| &m.1) {
            for l in boxed_words(&x, r.inflate(0.5, 0.5)).lines() {
                let l = l.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
                let n = l.chars().count();
                if (4..=80).contains(&n) && !out.contains(&l) && out.len() < 300 {
                    out.push(l);
                }
            }
        }
    }
    out
}

/// The same words in other places of the document.
fn again(d: &Doc, painter: &mut Painter, words: &[String], step: &mut dyn FnMut(usize) -> bool) -> (Vec<Found>, Vec<String>) {
    let mut out = vec![];
    if words.is_empty() {
        return (out, vec![]);
    }
    let q: Vec<Query> = words.iter().map(|w| Query { words: w.clone(), whole: true, case: false, exact: false }).collect();
    for (i, id) in d.page_ids().iter().enumerate() {
        if !step(i) {
            break;
        }
        let (x, _) = painter.text(d, *id, &Default::default());
        let f = Folded::new(&x);
        for q in q.iter().filter(|q| f.count(q) > 0) {
            for r in find(&x, q) {
                out.push(Found { page: i, id: *id, quads: x.quads(r.clone()), words: x.string(r, true), kind: "", on: true });
            }
        }
    }
    // Words that are not on the page itself.
    let low: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let hit = |t: &str| {
        let t = t.to_lowercase();
        low.iter().any(|w| t.contains(w.as_str()))
    };
    let mut other = vec![];
    let mut notes = 0;
    for p in d.page_ids().iter() {
        notes += d.annots(*p).iter().filter(|a| hit(&a.contents)).count();
    }
    if notes > 0 {
        other.push(format!("{notes} comment{}", if notes == 1 { "" } else { "s" }));
    }
    let fields = d.form().fields.iter().filter(|f| f.value.iter().any(|v| hit(v))).count();
    if fields > 0 {
        other.push(format!("{fields} form field{}", if fields == 1 { "" } else { "s" }));
    }
    fn titles(v: &[papermoth_core::outline::Outline], hit: &dyn Fn(&str) -> bool) -> usize {
        v.iter().map(|o| hit(&o.title) as usize + titles(&o.kids, hit)).sum()
    }
    let marks = titles(&papermoth_core::outline::read(d), &hit);
    if marks > 0 {
        other.push(format!("{marks} bookmark{}", if marks == 1 { "" } else { "s" }));
    }
    let i = d.info();
    if [&i.title, &i.author, &i.subject, &i.keywords].iter().any(|t| hit(t)) {
        other.push("the document properties".into());
    }
    if d.attachments().iter().any(|a| hit(&a.name)) {
        other.push("the name of an attached file".into());
    }
    (out, other)
}

struct Proof {
    got: Removed,
    pages: usize,
    more: Vec<Found>,
    other: Vec<String>,
    id: u64,
}
fn count(n: usize, one: &str, many: &str) -> Option<String> {
    (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
}
impl Dialog for Proof {
    fn title(&self) -> String {
        "Redaction Finished".into()
    }
    fn width(&self) -> f32 {
        470.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let g = &self.got;
        let v: Vec<String> = [
            count(g.letters, "letter", "letters"),
            count(g.pictures, "picture", "pictures"),
            count(g.shapes, "drawing", "drawings"),
            count(g.notes, "comment", "comments"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let what = match &v[..] {
            [] => "There was nothing under the marks".into(),
            [a] => format!("Taken out: {a}"),
            [a @ .., b] => format!("Taken out: {} and {b}", a.join(", ")),
        };
        let on = if self.pages == 1 { "1 page".into() } else { format!("{} pages", self.pages) };
        let c = app.s.look.text;
        let w = ui.available_width();
        app.s.say_wrapped(ui, &format!("{what} on {on}."), w, c);
        ui.add_space(4.);
        if g.left == 0 {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(20., 20.), Sense::hover());
                app.s.icons.paint(ui.painter(), "ok", r, 1.);
                ui.label("Papermoth read the pages again: nothing is left under the marks.");
            });
        } else {
            problem(ui, &format!("{} letters could still be read under the marks. Do not share this file.", g.left));
        }
        let mut mark = false;
        if !self.more.is_empty() || !self.other.is_empty() {
            kit::heading(ui, &app.s, "The same words are still elsewhere");
            let mut v: Vec<(String, Vec<usize>)> = vec![];
            for f in &self.more {
                match v.iter_mut().find(|x| x.0.eq_ignore_ascii_case(&f.words)) {
                    Some(x) if x.1.last() != Some(&f.page) => x.1.push(f.page),
                    Some(_) => {}
                    None => v.push((f.words.clone(), vec![f.page])),
                }
            }
            for (t, p) in v.iter().take(6) {
                app.s.say_wrapped(ui, &format!("{t}: page{} {}", if p.len() == 1 { "" } else { "s" }, show_pages(p)), w, c);
            }
            if v.len() > 6 {
                ui.weak(format!("and {} more", v.len() - 6));
            }
            if !self.other.is_empty() {
                app.s.say_wrapped(ui, &format!("Also in {}.", self.other.join(", ")), w, c);
            }
            if !self.more.is_empty() {
                ui.add_space(4.);
                mark = kit::push(ui, "Mark These Too").clicked();
            }
        }
        ui.add_space(6.);
        app.s.say_wrapped(ui, "Save it under a new name. The original file stays as it was.", w, app.s.look.weak);
        if mark && let Some((t, s)) = app.both() {
            let n = put_marks(t, s, &self.more);
            s.say(&format!("{n} more marked. Look at them, then apply again."), false);
            return true;
        }
        match buttons(ui, &["Save As…", "Later"], g.left == 0) {
            Some(0) => {
                if let Some(i) = app.tabs.iter().position(|t| t.id == self.id) {
                    app.save_as(i, None, true, |_, _| {});
                }
                true
            }
            x => x.is_some(),
        }
    }
}
