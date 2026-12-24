//! What changed between two files.
//!
//! The result is a document of its own: old and new side by side on each page, with every change
//! marked and listed as a comment. So it can be read, searched, printed and sent like any other.

use crate::app::App;
use crate::dialogs::{Dialog, Say, buttons, problem};
use crate::files::stem;
use crate::kit;
use crate::service::{After, nothing};
use egui::Ui;
use papermoth_core::Doc;
use papermoth_core::compare::{Options, Report, What, book, compare};

struct Two {
    docs: Vec<(String, Doc)>,
    /// Places in the list; the list's length means that none is chosen yet.
    at: [usize; 2],
    /// Which one a file is being picked for.
    want: Option<usize>,
    o: Options,
    only: bool,
}

pub fn ask(app: &mut App) {
    app.finish_work();
    let docs: Vec<(String, Doc)> = app.tabs.iter().map(|t| (t.name.clone(), t.doc.clone())).collect();
    let n = docs.len();
    // The newest state is usually the one in front, compared with the one opened before it.
    let at = match n {
        0 => [0, 0],
        1 => [1, 0],
        _ => [if app.now == 0 { 1 } else { app.now - 1 }, app.now],
    };
    app.show_dialog(Two { docs, at, want: None, o: Options::default(), only: false });
}

impl Dialog for Two {
    fn title(&self) -> String {
        "Compare Documents".into()
    }
    fn width(&self) -> f32 {
        500.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if let Some(f) = app.s.picked_doc.take()
            && let Some(k) = self.want.take()
        {
            self.at[k] = self.docs.len();
            self.docs.push(f);
        }
        let n = self.docs.len();
        for (k, l) in [(0, "Older file"), (1, "Newer file")] {
            kit::row(ui, 84., l, |ui| {
                let name = self.docs.get(self.at[k]).map_or("Choose a file", |d| &d.0).to_string();
                let w = ui.available_width() - 78. - ui.spacing().item_spacing.x;
                let all: Vec<String> = self.docs.iter().map(|d| d.0.clone()).collect();
                if let Some(i) = kit::choose(ui, &app.s, l, w, &name, &all, Some(self.at[k])) {
                    self.at[k] = i;
                }
                if kit::push(ui, "Browse…").clicked() {
                    self.want = Some(k);
                    crate::marks::pick(app);
                }
            });
            ui.add_space(3.);
        }
        ui.horizontal(|ui| {
            ui.add_space(92.);
            if ui.link("Swap the two").clicked() {
                self.at.swap(0, 1);
            }
        });
        kit::heading(ui, &app.s, "Also look for");
        ui.checkbox(&mut self.o.looks, "Other fonts, sizes and colors");
        ui.checkbox(&mut self.o.pictures, "Other pictures and drawings");
        kit::heading(ui, &app.s, "Leave out");
        ui.checkbox(&mut self.o.running, "Page numbers and lines repeated on every page");
        let mut small = !self.o.case;
        ui.checkbox(&mut small, "Capital and small letters");
        self.o.case = !small;
        kit::heading(ui, &app.s, "The result shows");
        ui.radio_value(&mut self.only, false, "All pages, old and new side by side");
        ui.radio_value(&mut self.only, true, "Only the pages that changed");
        let same = self.at[0] == self.at[1] && self.at[0] < n;
        if same {
            ui.add_space(4.);
            problem(ui, "These are the same document. Choose another one for one of them.");
        }
        let ok = self.at[0] < n && self.at[1] < n && !same;
        match buttons(ui, &["Compare", "Cancel"], ok) {
            Some(0) if ok => {
                let (a, b) = (self.docs[self.at[0]].clone(), self.docs[self.at[1]].clone());
                go(app, a, b, self.o.clone(), self.only);
                true
            }
            Some(0) | None => false,
            Some(_) => true,
        }
    }
}

/// Compare two documents that are at hand.
pub fn start(app: &mut App, old: Doc, old_name: String, new: Doc, new_name: String) {
    go(app, (old_name, old), (new_name, new), Options::default(), false);
}

fn go(app: &mut App, a: (String, Doc), b: (String, Doc), o: Options, only: bool) {
    let n = a.1.page_count() + b.1.page_count();
    app.s.service.task("Comparing", n * 2, move |painter, prog| {
        let mut step = || {
            prog.step();
            !prog.stopped()
        };
        let Some(r) = compare(&a.1, &b.1, painter, &o, &mut step) else { return nothing() };
        if r.changes.is_empty() && r.pairs.iter().all(|p| p.0.is_some() && p.1.is_some()) {
            let t = format!("{} and {} say the same{}.", a.0, b.0, if o.looks && o.pictures { " and look the same" } else { "" });
            return Some(Box::new(move |app: &mut App| app.show_dialog(Say::new("No Differences", &t))) as After);
        }
        let Some(d) = book(&a.1, &b.1, &r, (&a.0, &b.0), only, &mut step) else { return nothing() };
        let name = format!("{} compared.pdf", stem(&b.0));
        let say = told(&r);
        Some(Box::new(move |app: &mut App| {
            let i = app.add_tab(d, &name, None, "");
            app.tabs[i].list = true;
            app.say(&say, false);
        }) as After)
    });
}

/// `3 changed, 1 added. The list below names each one.`
fn told(r: &Report) -> String {
    let mut v: Vec<String> = What::ALL
        .iter()
        .filter_map(|w| {
            let n = r.count(*w);
            (n > 0).then(|| match w {
                What::Replaced => format!("{n} changed"),
                What::Added => format!("{n} added"),
                What::Removed => format!("{n} removed"),
                What::Moved => format!("{n} moved"),
                What::Look => format!("{n} that look different"),
                What::Picture => format!("{n} picture{} or drawing{}", if n == 1 { "" } else { "s" }, if n == 1 { "" } else { "s" }),
            })
        })
        .collect();
    let (gone, new) = (r.pairs.iter().filter(|p| p.1.is_none()).count(), r.pairs.iter().filter(|p| p.0.is_none()).count());
    for (n, t) in [(gone, "taken out"), (new, "put in")] {
        if n > 0 {
            v.push(format!("{n} page{} {t}", if n == 1 { "" } else { "s" }));
        }
    }
    format!("{}. The list below names each one.", v.join(", "))
}
