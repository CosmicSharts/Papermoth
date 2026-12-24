//! Links: where they lead, and finding addresses in the text.

use crate::app::App;
use crate::command::Cmd;
use crate::dialogs::{Choose, Dialog, buttons, problem};
use crate::kit;
use crate::platform::{self, Ask};
use crate::tab::Touch;
use egui::Ui;
use papermoth_core::Id;
use papermoth_core::annots::{Annot, Kind};
use papermoth_core::outline::{Dest, Target, View};
use papermoth_core::search::{Private, find_private};

struct Link {
    page: Id,
    id: Id,
    kind: usize,
    web: String,
    to: usize,
    file: String,
    file_page: usize,
    line: bool,
    color: Option<[f32; 3]>,
    /// It was only just drawn; cancelling takes it away.
    new: bool,
    was: Option<Target>,
    ok: bool,
    why: String,
}

/// Ask where a link should lead.
pub fn ask(app: &mut App, page: Id, id: Id) {
    let Some(t) = app.tab() else { return };
    let Some(a) = t.note(page, id) else { return };
    let mut l = Link {
        page, id, kind: 0, web: String::new(), to: t.page() + 1, file: String::new(), file_page: 1, line: a.width > 0. && a.color.is_some(),
        color: a.color.or(Some([0.1, 0.35, 0.8])), new: a.target.is_none(), was: a.target.clone(), ok: false, why: String::new(),
    };
    match &a.target {
        Some(Target::Web(u)) => l.web = u.clone(),
        Some(Target::Page(d)) => {
            l.kind = 1;
            l.to = t.places().get(&d.page).map_or(1, |i| i + 1);
        }
        Some(Target::File(f, p)) => {
            l.kind = 2;
            l.file = f.clone();
            l.file_page = p.map_or(1, |p| p + 1);
        }
        _ => {}
    }
    app.show_dialog(l);
}

impl Dialog for Link {
    fn title(&self) -> String {
        "Link".into()
    }
    fn width(&self) -> f32 {
        450.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let n = app.tab().map_or(1, |t| t.doc.page_count());
        ui.radio_value(&mut self.kind, 0, "Open a web page or an email address");
        ui.indent("w", |ui| {
            let r = ui.add_enabled(self.kind == 0, egui::TextEdit::singleline(&mut self.web).hint_text("https://… or name@example.com").desired_width(f32::INFINITY)).accessible_name("Address");
            if self.new && self.web.is_empty() && !r.has_focus() && self.kind == 0 && ui.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
        });
        ui.radio_value(&mut self.kind, 1, "Go to a page of this document");
        ui.indent("p", |ui| {
            ui.horizontal(|ui| {
                ui.add_enabled(self.kind == 1, egui::DragValue::new(&mut self.to).range(1..=n)).accessible_name("Page");
                ui.label(format!("of {n}"));
                let here = app.tab().map_or(1, |t| t.page() + 1);
                if ui.add_enabled(self.kind == 1, egui::Button::new("The Page in View")).clicked() {
                    self.to = here;
                }
            });
        });
        ui.radio_value(&mut self.kind, 2, "Open another file");
        ui.indent("f", |ui| {
            ui.horizontal(|ui| {
                ui.add_enabled(self.kind == 2, egui::TextEdit::singleline(&mut self.file).desired_width(210.)).accessible_name("File");
                if ui.add_enabled(self.kind == 2, egui::Button::new("Choose…")).clicked() {
                    let a = Ask::new("Link to File", &[]).within(&app.s.prefs.last_folder.clone());
                    platform::ask_open(app, a, false, |app, v| {
                        // Kept relative to this document, so that both can move together.
                        let here = app.tab().and_then(|t| t.path.clone()).and_then(|p| p.parent().map(|p| p.to_path_buf()));
                        let Some(p) = v[0].path.clone() else { return };
                        let r = here.and_then(|h| p.strip_prefix(&h).ok().map(|r| r.to_path_buf())).unwrap_or(p);
                        app.s.picked_file = Some(r.to_string_lossy().replace('\\', "/"));
                    });
                }
                ui.label("page");
                ui.add_enabled(self.kind == 2, egui::DragValue::new(&mut self.file_page).range(1..=99999)).accessible_name("Page of that file");
            });
        });
        if let Some(f) = app.s.picked_file.take() {
            self.file = f;
        }
        kit::heading(ui, &app.s, "Look");
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.line, "A thin frame around it");
            if self.line {
                kit::color_button(ui, &app.s, &mut self.color, false, "Color of the frame");
            }
        });
        problem(ui, &self.why);
        match buttons(ui, &["OK", "Cancel"], true) {
            Some(0) => {
                let target = match self.kind {
                    0 => {
                        let w = self.web.trim();
                        if w.is_empty() {
                            self.why = "Type an address.".into();
                            return false;
                        }
                        Target::Web(address(w))
                    }
                    1 => {
                        let Some(t) = app.tab() else { return true };
                        Target::Page(Dest { page: t.page_id(self.to - 1), view: View::Fit })
                    }
                    _ => {
                        if self.file.trim().is_empty() {
                            self.why = "Choose a file.".into();
                            return false;
                        }
                        Target::File(self.file.trim().into(), Some(self.file_page - 1))
                    }
                };
                let Some(t) = app.tab() else { return true };
                let Some(mut a) = t.note(self.page, self.id) else { return true };
                a.target = Some(target);
                a.width = if self.line { 1. } else { 0. };
                a.color = if self.line { self.color } else { None };
                t.change("Link", self.page, |d| d.set_annot(&a));
                self.ok = true;
                app.s.tool_used();
                true
            }
            x => x.is_some(),
        }
    }
    fn closed(self: Box<Self>, app: &mut App) {
        if self.new && !self.ok && self.was.is_none()
            && let Some(t) = app.tab()
        {
            t.step_back();
            t.redo.pop();
        }
    }
}

/// Complete what was typed to a full address.
pub fn address(w: &str) -> String {
    let l = w.to_lowercase();
    if l.contains("://") || l.starts_with("mailto:") || l.starts_with("tel:") {
        w.into()
    } else if l.contains('@') && !l.contains('/') {
        format!("mailto:{w}")
    } else {
        format!("https://{w}")
    }
}

pub fn command(app: &mut App, c: Cmd) {
    app.finish_work();
    let Some((t, s)) = app.both() else { return };
    if c == Cmd::RemoveLinks {
        let n: usize = t.doc.page_ids().iter().map(|p| t.doc.annots(*p).iter().filter(|a| a.kind == Kind::Link).count()).sum();
        if n == 0 {
            return s.say("There are no links in this document.", false);
        }
        app.show_dialog(Choose::new("Remove Links", &format!("Remove all {n} links from this document? The words stay."), &["Remove", "Cancel"], |app, k| {
            if k != 0 {
                return;
            }
            let Some(t) = app.tab() else { return };
            t.change("Remove Links", Touch::All, |d| {
                for p in d.page_ids().to_vec() {
                    let v: Vec<Id> = d.annots(p).iter().filter(|a| a.kind == Kind::Link).map(|a| a.id).collect();
                    if !v.is_empty() {
                        d.delete_annots(p, &v);
                    }
                }
            });
        }));
        return;
    }
    // Addresses in the text become links.
    let doc = t.doc.clone();
    let id = t.id;
    let pages = doc.page_ids();
    let mut k = 0;
    let mut found: Vec<(Id, Annot)> = vec![];
    s.service.task("Looking for addresses", pages.len(), move |painter, prog| {
        if prog.stopped() {
            return crate::service::nothing();
        }
        if let Some(p) = pages.get(k) {
            k += 1;
            prog.step();
            let (x, _) = painter.text(&doc, *p, &Default::default());
            let have: Vec<kurbo::Rect> = doc.annots(*p).iter().filter(|a| a.kind == Kind::Link).map(|a| a.rect).collect();
            for (r, what) in [Private::Web, Private::Email].into_iter().flat_map(|k| find_private(&x, k).into_iter().map(move |r| (r, k))) {
                let w = x.string(r.clone(), true).replace(['\n', ' '], "");
                let to = if what == Private::Email { format!("mailto:{w}") } else { address(&w) };
                for q in x.quads(r) {
                    let b = kurbo::Rect::from_points(q[0], q[2]).union(kurbo::Rect::from_points(q[1], q[3]));
                    if !have.iter().any(|h| h.contains(b.center())) {
                        found.push((*p, Annot { kind: Kind::Link, rect: b, color: None, width: 0., target: Some(Target::Web(to.clone())), ..Default::default() }));
                    }
                }
            }
            return None;
        }
        let v = std::mem::take(&mut found);
        Some(Box::new(move |app: &mut App| {
            let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) else { return };
            let n = v.len();
            if n > 0 {
                t.change("Make Links", Touch::All, |d| {
                    for (p, a) in &v {
                        d.add_annot(*p, a);
                    }
                });
            }
            app.say(&match n {
                0 => "No new addresses were found.".to_string(),
                1 => "Made 1 link.".to_string(),
                n => format!("Made {n} links."),
            }, false);
        }))
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses() {
        assert_eq!(super::address("example.com/a"), "https://example.com/a");
        assert_eq!(super::address("a@b.com"), "mailto:a@b.com");
        assert_eq!(super::address("http://x.y"), "http://x.y");
    }
}
