//! Earlier versions kept in a file.

use crate::app::App;
use crate::dialogs::{Dialog, Say, buttons};
use crate::files::stem;
use crate::kit;
use crate::popup::when;
use egui::{Align2, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use papermoth_core::Doc;
use papermoth_core::versions::{Version, list, open};

struct Earlier {
    /// The file as it is on the disk now: more may have been saved since it was opened.
    file: Doc,
    v: Vec<Version>,
    at: usize,
}

pub fn ask(app: &mut App) {
    let Some((t, s)) = app.both() else { return };
    let (doc, pw, path) = (t.doc.clone(), t.password.clone(), t.path.clone());
    s.service.task("Looking for earlier versions", 0, move |_, _| {
        let saved = path.as_ref().and_then(|p| crate::platform::load(p).ok()).and_then(|d| Doc::open(d, &pw).ok());
        let file = saved.unwrap_or_else(|| doc.clone());
        let v = list(&file, &pw);
        Some(Box::new(move |app: &mut App| {
            if v.len() < 2 {
                return app.show_dialog(Say::new(
                    "Earlier Versions",
                    "This file holds only one version. Programs that add changes to the end of a file leave the older ones inside it; this one was written in one piece.",
                ));
            }
            let at = v.len() - 1;
            app.show_dialog(Earlier { file, v, at });
        }))
    });
}

impl Dialog for Earlier {
    fn title(&self) -> String {
        "Earlier Versions in This File".into()
    }
    fn width(&self) -> f32 {
        480.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.label("Every time a file is saved by adding to its end, the state before it stays inside. Anyone can open these.");
        ui.add_space(6.);
        let look = &app.s.look;
        let h = 34.;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 240.), Sense::hover());
        ui.painter().rect(area, 0., look.field, Stroke::new(1., look.edge), StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
        let n = self.v.len();
        let mut opened = None;
        crate::kit::rows(&mut inner, egui::ScrollArea::vertical().auto_shrink([false, false]), h, n, |ui, rows| {
            ui.spacing_mut().item_spacing.y = 0.;
            for i in rows {
                // The newest on top.
                let k = n - 1 - i;
                let v = &self.v[k];
                let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                let p = ui.painter();
                if k == self.at {
                    p.rect_filled(q, 0., look.pick);
                } else if r.hovered() {
                    p.rect_filled(q, 0., look.hot.0);
                }
                let name = if k == n - 1 { "As it is now".to_string() } else { format!("Version {}", k + 1) };
                kit::told(&r, egui::Role::Button, &name, k == self.at);
                p.text(pos2(q.min.x + 8., q.min.y + 3.), Align2::LEFT_TOP, name, kit::strong(12.5), look.text);
                let mut t = format!("{}, {}", if v.pages == 1 { "1 page".into() } else { format!("{} pages", v.pages) }, crate::panels::size_text(v.len));
                if v.when.is_some() {
                    t = format!("{}, {t}", when(v.when));
                }
                if !v.signed.is_empty() {
                    t += &format!(", signed by {}", v.signed.join(", "));
                }
                app.s.say_at(p, pos2(q.min.x + 8., q.min.y + 18.), &t, false, 11.5, q.width() - 16., look.weak);
                if r.clicked() {
                    self.at = k;
                }
                if r.double_clicked() {
                    opened = Some(k);
                }
            }
        });
        let ok = self.at + 1 < n;
        match buttons(ui, &["Open", "Compare with Now", "Close"], ok) {
            Some(0) => opened = Some(self.at),
            Some(1) if ok => {
                if let Some(t) = app.tab()
                    && let Some(d) = open(&self.file, &self.v[self.at], &t.password)
                {
                    let (now, name) = (t.doc.clone(), t.name.clone());
                    crate::compare::start(app, d, format!("Version {}", self.at + 1), now, name);
                }
                return true;
            }
            Some(1) => {}
            Some(_) => return true,
            None => {}
        }
        if let Some(k) = opened.filter(|k| k + 1 < n)
            && let Some(t) = app.tab()
        {
            let name = format!("{} version {}.pdf", stem(&t.name), k + 1);
            match open(&self.file, &self.v[k], &t.password) {
                Some(d) => {
                    app.add_tab(d, &name, None, "");
                    return true;
                }
                None => app.say("This version cannot be opened.", true),
            }
        }
        false
    }
}
