//! Changing words everywhere in a document.

use crate::app::App;
use crate::dialogs::{Dialog, Pages, Which, buttons, first, problem, show_pages};
use crate::service::{After, nothing};
use crate::tab::Touch;
use egui::Ui;
use papermoth_core::blocks::replace_on_page;
use papermoth_core::search::{Query, find};

struct Change {
    words: String,
    with: String,
    whole: bool,
    case: bool,
    pages: Pages,
    focus: bool,
    why: String,
}

pub fn ask(app: &mut App) {
    app.finish_work();
    let chosen = app.both().map(|(t, s)| crate::act::chosen_words(t, s, true)).unwrap_or_default();
    let chosen = chosen.trim();
    let Some(t) = app.tab() else { return };
    let words = if chosen.is_empty() || chosen.contains('\n') || chosen.chars().count() > 120 { t.find.words.clone() } else { chosen.into() };
    let mut pages = Pages::new(Some(t), Which::All);
    // Words that are chosen on a page are not a choice of pages.
    if pages.which == Which::Now {
        pages.which = Which::All;
    }
    app.show_dialog(Change { words, with: String::new(), whole: false, case: false, pages, focus: false, why: String::new() });
}

impl Dialog for Change {
    fn title(&self) -> String {
        "Find and Replace".into()
    }
    fn width(&self) -> f32 {
        440.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let r = crate::kit::entry(ui, 80., "Find", &mut self.words);
        first(ui, &r, &mut self.focus);
        crate::kit::entry(ui, 80., "Replace with", &mut self.with);
        ui.add_space(4.);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.whole, "Whole words only");
            ui.checkbox(&mut self.case, "Same capitals");
        });
        self.pages.show(ui, &app.s, app.tabs.get(app.now), false);
        ui.add_space(4.);
        ui.weak("The new words keep the look of the old ones, and the lines of a paragraph move up or down to fit.");
        problem(ui, &self.why);
        match buttons(ui, &["Replace All", "Cancel"], !self.words.trim().is_empty()) {
            Some(0) => {
                let pages = app.tabs.get(app.now).map(|t| self.pages.get(t));
                match pages {
                    Some(Ok(p)) => {
                        self.go(app, p);
                        true
                    }
                    Some(Err(e)) => {
                        self.why = e;
                        false
                    }
                    None => true,
                }
            }
            x => x.is_some(),
        }
    }
}

impl Change {
    fn go(&self, app: &mut App, pages: Vec<usize>) {
        let Some((t, s)) = app.both() else { return };
        let (id, rev, off) = (t.id, t.doc.rev(), t.off.clone());
        let mut d = t.doc.clone();
        let ids = d.page_ids();
        let q = Query { words: self.words.trim().into(), whole: self.whole, case: self.case, exact: false };
        let with = self.with.clone();
        let (mut i, mut done, mut left) = (0, 0, 0);
        let mut touched = vec![];
        s.service.task("Replacing words", pages.len(), move |painter, prog| {
            if prog.stopped() {
                return nothing();
            }
            if let Some(p) = pages.get(i) {
                let page = ids[*p];
                let hits = find(&painter.text(&d, page, &off).0, &q).len();
                if hits > 0 {
                    // Words that lie unseen over a scan stand for the picture; they stay.
                    let n = if d.has_unseen(page) { 0 } else { replace_on_page(&mut d, painter, page, &q, &with) };
                    if n > 0 {
                        touched.push(*p);
                    }
                    done += n;
                    left += hits.saturating_sub(n);
                }
                i += 1;
                prog.step();
                return None;
            }
            let (d, touched) = (d.clone(), std::mem::take(&mut touched));
            let words = q.words.clone();
            Some(Box::new(move |app: &mut App| {
                let Some(i) = app.tabs.iter().position(|t| t.id == id) else { return };
                let (t, s) = (&mut app.tabs[i], &mut app.s);
                if t.doc.rev() != rev {
                    return s.say("The document was changed in the meantime, so nothing was replaced. Please try again.", true);
                }
                let times = |n: usize| if n == 1 { "once".to_string() } else { format!("{n} times") };
                let rest = match left {
                    0 => String::new(),
                    n => format!(" {n} could not be changed: scanned words, or words drawn in an unusual way."),
                };
                if done == 0 {
                    let t = if left > 0 { rest.trim().to_string() } else { format!("“{words}” was not found.") };
                    return s.say(&t, true);
                }
                let list = show_pages(&touched);
                let on = if touched.len() == 1 { format!("page {list}") } else if list.len() < 40 { format!("pages {list}") } else { format!("{} pages", touched.len()) };
                let v: Vec<_> = touched.iter().map(|p| t.page_id(*p)).collect();
                t.change("Replace Words", Touch::Pages(v), |x| *x = d);
                t.sel = crate::act::Sel::None;
                s.say(&format!("Replaced {} on {on}.{rest} Undo takes it back.", times(done)), left > 0);
            }) as After)
        });
    }
}
