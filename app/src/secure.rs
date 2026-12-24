//! Passwords.

use crate::app::App;
use crate::command::Cmd;
use crate::dialogs::{Choose, Dialog, Password as Ask, Say, buttons, problem};
use crate::kit;
use egui::Ui;
use papermoth_core::crypt::{Allowed, NewLock};
use papermoth_core::write::{SaveOptions, Security};

pub fn command(app: &mut App, c: Cmd) {
    app.finish_work();
    let Some(t) = app.tab() else { return };
    if t.doc.is_signed() {
        return app.show_dialog(Say::new("This Document Is Signed", "Setting or removing a password writes the whole file anew, which would break its signatures. Save a copy without the signatures first."));
    }
    if c == Cmd::RemovePassword {
        let owner = t.doc.crypt().is_some_and(|c| c.owner);
        let name = t.name.clone();
        if owner {
            app.show_dialog(Choose::new("Remove Password", "Save the file so that anyone can open and change it?", &["Remove and Save", "Cancel"], |app, k| {
                if k == 0 {
                    remove(app);
                }
            }));
        } else {
            // Only the owner may take the protection away.
            app.show_dialog(Ask::new(&name, |app, p| {
                let Some(t) = app.tab() else { return true };
                if !t.doc.owner_password(p) {
                    return false;
                }
                remove(app);
                true
            }));
        }
        return;
    }
    let old = t.doc.crypt().is_some();
    let a = crate::state::allowed(t);
    app.show_dialog(Lock { open: String::new(), again: String::new(), owner: String::new(), use_open: true, limit: old && !(a.print && a.change && a.copy), a, strong: true, see: false, why: String::new() });
}

fn remove(app: &mut App) {
    let i = app.now;
    app.save(i, Some(SaveOptions { rewrite: true, security: Security::Remove, loose: false }), |_, _| {});
}

struct Lock {
    open: String,
    again: String,
    owner: String,
    use_open: bool,
    limit: bool,
    a: Allowed,
    strong: bool,
    see: bool,
    why: String,
}

/// How hard a password is to guess, from 0 to 4.
fn strength(p: &str) -> usize {
    let n = p.chars().count() as f64;
    let kinds = [
        (p.chars().any(|c| c.is_lowercase()), 26.), (p.chars().any(|c| c.is_uppercase()), 26.), (p.chars().any(|c| c.is_ascii_digit()), 10.),
        (p.chars().any(|c| !c.is_alphanumeric()), 33.),
    ];
    let set: f64 = kinds.iter().filter(|k| k.0).map(|k| k.1).sum::<f64>().max(1.);
    let mut u: Vec<char> = p.chars().collect();
    u.sort_unstable();
    u.dedup();
    let bits = n.min(u.len() as f64 * 2.) * set.log2();
    match bits as usize {
        0..=24 => 0,
        25..=39 => 1,
        40..=59 => 2,
        60..=79 => 3,
        _ => 4,
    }
}

impl Dialog for Lock {
    fn title(&self) -> String {
        "Password".into()
    }
    fn width(&self) -> f32 {
        470.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let s = &app.s;
        ui.checkbox(&mut self.use_open, "A password is needed to open the file");
        ui.add_enabled_ui(self.use_open, |ui| {
            ui.indent("open", |ui| {
                let w = ui.available_width() - 90.;
                kit::row(ui, 80., "Password", |ui| ui.add(egui::TextEdit::singleline(&mut self.open).password(!self.see).desired_width(w)));
                if !self.see {
                    kit::row(ui, 80., "Once more", |ui| ui.add(egui::TextEdit::singleline(&mut self.again).password(true).desired_width(w)));
                }
                if !self.open.is_empty() {
                    let k = strength(&self.open);
                    kit::row(ui, 80., "", |ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(100., 8.), egui::Sense::hover());
                        let c = [[0.8, 0.2, 0.15], [0.9, 0.5, 0.1], [0.85, 0.7, 0.1], [0.3, 0.65, 0.25], [0.1, 0.55, 0.2]][k];
                        ui.painter().rect_filled(r, 0., s.look.strip);
                        ui.painter().rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(20. * (k + 1) as f32, 8.)), 0., kit::color32(c));
                        ui.weak(["Easy to guess", "Weak", "Fair", "Good", "Strong"][k]);
                    });
                }
                ui.checkbox(&mut self.see, "Show what I type");
            });
        });
        ui.add_space(4.);
        ui.checkbox(&mut self.limit, "Limit what others can do with it");
        ui.add_enabled_ui(self.limit, |ui| {
            ui.indent("limit", |ui| {
                kit::row(ui, 172., "Password to lift the limits", |ui| {
                    let w = ui.available_width();
                    ui.add(egui::TextEdit::singleline(&mut self.owner).password(!self.see).desired_width(w))
                });
                ui.columns(2, |c| {
                    c[0].checkbox(&mut self.a.print, "Print");
                    c[0].checkbox(&mut self.a.copy, "Copy words and pictures");
                    c[0].checkbox(&mut self.a.fill, "Fill in forms");
                    c[1].checkbox(&mut self.a.change, "Change the pages");
                    c[1].checkbox(&mut self.a.comment, "Comment");
                    c[1].checkbox(&mut self.a.assemble, "Insert and move pages");
                });
                ui.weak("Most programs respect these limits, but they are a request, not a lock.");
            });
        });
        kit::heading(ui, s, "Strength");
        ui.radio_value(&mut self.strong, true, "256-bit AES, for Acrobat X and everything newer");
        ui.radio_value(&mut self.strong, false, "128-bit AES, for programs as old as Acrobat 7");
        ui.add_space(4.);
        ui.weak("Keep the password safe. Nobody can open the file without it, and it cannot be recovered.");
        problem(ui, &self.why);
        match buttons(ui, &["Save with Password", "Cancel"], self.use_open || self.limit) {
            Some(0) => {
                self.why = if self.use_open && self.open.is_empty() {
                    "Type a password.".into()
                } else if self.use_open && !self.see && self.open != self.again {
                    "The two passwords are not the same.".into()
                } else if self.limit && self.owner.is_empty() {
                    "Type a password that lifts the limits.".into()
                } else if self.limit && self.use_open && self.owner == self.open {
                    "The two passwords must differ, or the limits have no effect.".into()
                } else {
                    String::new()
                };
                if !self.why.is_empty() {
                    return false;
                }
                let l = NewLock {
                    open: if self.use_open { self.open.clone() } else { String::new() },
                    owner: if self.limit { self.owner.clone() } else { String::new() },
                    allowed: if self.limit { self.a } else { Allowed::default() },
                    strong: self.strong,
                };
                let i = app.now;
                app.save(i, Some(SaveOptions { rewrite: true, security: Security::Lock(l), loose: false }), |_, _| {});
                true
            }
            x => x.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn strengths() {
        assert!(super::strength("1234") == 0 && super::strength("aaaaaaaaaaaaaaaa") < 2 && super::strength("Tr4in-station_Rain") == 4);
    }
}
