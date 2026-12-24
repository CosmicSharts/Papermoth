//! Comments to and from other files, and as a list to print.

use crate::act::Sel;
use crate::app::App;
use crate::command::Cmd;
use crate::dialogs::{Dialog, buttons, problem};
use crate::files::{plain_error, stem};
use crate::kit;
use crate::platform::{self, Ask};
use crate::popup::when;
use crate::service::{After, nothing};
use crate::tab::Touch;
use egui::Ui;
use papermoth_core::Id;
use papermoth_core::annots::Annot;
use papermoth_core::share::{self, Sort, Taken};
use rustc_hash::FxHashSet;

pub fn command(app: &mut App, c: Cmd) {
    app.finish_work();
    let Some(t) = app.tab() else { return };
    match c {
        Cmd::ImportComments => {
            let a = Ask::new("Import Comments", &[("Comments and PDF files", &["fdf", "xfdf", "xml", "pdf"])]).within(&app.s.prefs.last_folder.clone());
            platform::ask_open(app, a, true, take_in);
        }
        _ => {
            let who = names(t);
            if who.is_empty() {
                return app.say("There are no comments in this document.", true);
            }
            let some = matches!(&t.sel, Sel::Notes { ids, .. } if !ids.is_empty());
            app.show_dialog(Out { list: c == Cmd::SummarizeComments, form: 0, which: if some { 3 } else { 0 }, some, who, by: 0, sort: 0, beside: true, wrong: None });
        }
    }
}

/// Everyone who wrote a comment.
fn names(t: &mut crate::tab::Tab) -> Vec<String> {
    let mut v = vec![];
    for p in t.doc.page_ids().iter() {
        for a in t.notes(*p).iter().filter(|a| a.kind.is_comment()) {
            if !v.contains(&a.author) {
                v.push(a.author.clone());
            }
        }
    }
    v.sort_by_key(|n| n.to_lowercase());
    v
}

fn take_in(app: &mut App, files: Vec<platform::Picked>) {
    let Some((t, s)) = app.both() else { return };
    let mut sum = Taken::default();
    let mut bad = vec![];
    for f in files {
        let b = match f.read() {
            Ok(b) => b,
            Err(e) => {
                bad.push(plain_error(&e, &f.name));
                continue;
            }
        };
        // Tried on a copy first, so that a file without comments leaves no step behind.
        let mut d = t.doc.clone();
        match share::take_in(&mut d, &b) {
            Ok(k) => {
                if k.added + k.renewed > 0 {
                    t.change("Import Comments", Touch::All, |x| *x = d);
                }
                sum.added += k.added;
                sum.renewed += k.renewed;
                sum.known += k.known;
                sum.lost += k.lost;
            }
            Err(e) => bad.push(format!("{}: {e}", f.name)),
        }
    }
    if !bad.is_empty() {
        return s.say(&bad.join(" "), true);
    }
    let n = |n: usize| if n == 1 { "1 comment".to_string() } else { format!("{n} comments") };
    let mut say = match (sum.added, sum.renewed) {
        (0, 0) => "Nothing new: these comments are all here already.".to_string(),
        (a, 0) => format!("Added {}.", n(a)),
        (0, r) => format!("Updated {}.", n(r)),
        (a, r) => format!("Added {} and updated {r}.", n(a)),
    };
    if sum.lost > 0 {
        say += &format!(" {} belong to pages this document does not have.", sum.lost);
    }
    if sum.added + sum.renewed > 0 {
        t.list = true;
    }
    s.say(&say, false);
}

/// Asks which comments go into a file of their own, or on a list.
struct Out {
    list: bool,
    form: usize,
    which: usize,
    some: bool,
    who: Vec<String>,
    by: usize,
    sort: usize,
    beside: bool,
    wrong: Option<String>,
}

impl Dialog for Out {
    fn title(&self) -> String {
        if self.list { "Summary of Comments" } else { "Export Comments" }.into()
    }
    fn width(&self) -> f32 {
        430.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        kit::heading(ui, &app.s, "Which comments");
        ui.radio_value(&mut self.which, 0, "All");
        ui.radio_value(&mut self.which, 1, "Those not ticked off yet");
        if self.who.len() > 1 {
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.which, 2, "Those of");
                let name = |n: &str| if n.is_empty() { "Unknown".to_string() } else { n.to_string() };
                let all: Vec<String> = self.who.iter().map(|w| name(w)).collect();
                if let Some(i) = kit::choose(ui, &app.s, "Author", 200., &all[self.by], &all, Some(self.by)) {
                    self.by = i;
                    self.which = 2;
                }
            });
        }
        if self.some {
            ui.radio_value(&mut self.which, 3, "The chosen ones");
        }
        if self.list {
            kit::heading(ui, &app.s, "How");
            ui.radio_value(&mut self.beside, true, "Beside a picture of each page, with numbers that show the places");
            ui.radio_value(&mut self.beside, false, "Only the comments, one after another");
            if !self.beside {
                ui.horizontal(|ui| {
                    ui.add_space(20.);
                    for (i, n) in ["By page", "By author", "By date", "By kind"].iter().enumerate() {
                        ui.radio_value(&mut self.sort, i, *n);
                    }
                });
            }
            ui.add_space(4.);
            ui.weak("The list opens as a new document that you can save or print.");
        } else {
            kit::heading(ui, &app.s, "File");
            ui.radio_value(&mut self.form, 0, "FDF: everything, for Papermoth and Acrobat");
            ui.radio_value(&mut self.form, 1, "XFDF: for programs that read XML");
            ui.radio_value(&mut self.form, 2, "A table for Excel (CSV): page, author, date, comment, marked words, answers");
        }
        problem(ui, self.wrong.as_deref().unwrap_or(""));
        match buttons(ui, &[if self.list { "Create" } else { "Export…" }, "Cancel"], true) {
            Some(0) => {
                let n = self.count(app);
                if n == 0 {
                    self.wrong = Some("There are no such comments.".into());
                    return false;
                }
                if self.list { self.summary(app, n) } else { self.export(app) }
                true
            }
            Some(_) => true,
            None => false,
        }
    }
}

type Test = Box<dyn Fn(&Annot) -> bool + Send>;

impl Out {
    /// Tells of a comment whether it was asked for.
    fn test(&self, app: &mut App) -> Test {
        let Some(t) = app.tab() else { return Box::new(|_| false) };
        match self.which {
            1 => {
                let mut done: FxHashSet<Id> = FxHashSet::default();
                for p in t.doc.page_ids().iter() {
                    let v = t.notes(*p);
                    for a in v.iter() {
                        if Annot::last_state(a.id, &v, true).is_some_and(|s| s.state.as_deref() == Some("Marked")) {
                            done.insert(a.id);
                        }
                    }
                }
                Box::new(move |a| !done.contains(&a.id) && !a.reply_to.is_some_and(|r| done.contains(&r)))
            }
            2 => {
                let w = self.who[self.by].clone();
                Box::new(move |a| a.author == w)
            }
            3 => {
                let ids: Vec<Id> = match &t.sel {
                    Sel::Notes { ids, .. } => ids.clone(),
                    _ => vec![],
                };
                Box::new(move |a| ids.contains(&a.id) || a.reply_to.is_some_and(|r| ids.contains(&r)))
            }
            _ => Box::new(|_| true),
        }
    }
    fn count(&self, app: &mut App) -> usize {
        let f = self.test(app);
        let Some(t) = app.tab() else { return 0 };
        let ids = t.doc.page_ids();
        ids.iter().map(|p| t.notes(*p).iter().filter(|a| a.kind.is_comment() && f(a)).count()).sum()
    }
    fn export(&self, app: &mut App) {
        let f = self.test(app);
        let Some((t, s)) = app.both() else { return };
        let name = stem(&t.name);
        let (b, ext) = match self.form {
            0 => (share::to_fdf(&t.doc, &t.name, &f), "fdf"),
            1 => (share::to_xfdf(&t.doc, &t.name, &f).into_bytes(), "xfdf"),
            _ => (share::to_csv(&share::collect(&t.doc, &mut s.service.painter, Sort::Page, &f), &when).into_bytes(), "csv"),
        };
        let a = Ask::new("Export Comments", &[(&ext.to_uppercase(), &[ext])]).named(&format!("{name} comments.{ext}")).within(&s.prefs.last_folder.clone());
        platform::ask_save(app, a, move |app, p| match platform::write_file(&p, &b) {
            Ok(()) => app.say(&format!("Saved {}.", platform::file_name(&p)), false),
            Err(e) => app.say(&plain_error(&e, &platform::file_name(&p)), true),
        });
    }
    fn summary(&self, app: &mut App, n: usize) {
        let f = self.test(app);
        let Some((t, s)) = app.both() else { return };
        let (doc, name, beside) = (t.doc.clone(), t.name.clone(), self.beside);
        let sort = [Sort::Page, Sort::Author, Sort::Date, Sort::Kind][if beside { 0 } else { self.sort }];
        s.service.task("Listing the comments", n, move |painter, prog| {
            let v = share::collect(&doc, painter, sort, &f);
            let d = share::summary(&doc, painter, &v, beside, &name, &when, &mut || {
                prog.step();
                !prog.stopped()
            });
            let Some(d) = d else { return nothing() };
            let title = format!("Comments on {}.pdf", stem(&name));
            Some(Box::new(move |app: &mut App| {
                let i = app.add_tab(d, &title, None, "");
                app.tabs[i].mark_new();
            }) as After)
        });
    }
}
