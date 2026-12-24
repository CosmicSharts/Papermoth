//! Joining files into one.

use crate::app::App;
use crate::dialogs::{Dialog, Password, buttons, problem, read_pages};
use crate::files::{Opened, read, stem};
use crate::kit;
use crate::platform::{self, Ask, Picked};
use egui::{Align2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use papermoth_core::render::Paint;
use papermoth_core::{Doc, Id};
use std::sync::Arc;

struct Part {
    name: String,
    doc: Arc<Doc>,
    pages: String,
    pic: Option<egui::TextureHandle>,
}

struct Join {
    parts: Vec<Part>,
    at: usize,
    marks: bool,
    same: bool,
    why: String,
    drag: Option<usize>,
}

pub fn ask(app: &mut App) {
    // Documents that are open come first; it is easy to take them out again.
    let parts = app
        .tabs
        .iter()
        .filter(|t| crate::state::allowed(t).copy)
        .map(|t| Part { name: t.name.clone(), doc: Arc::new(t.doc.clone()), pages: String::new(), pic: None })
        .collect();
    app.show_dialog(Join { parts, at: 0, marks: true, same: false, why: String::new(), drag: None });
}
pub fn with(app: &mut App, v: Vec<Picked>) {
    app.show_dialog(Join { parts: vec![], at: 0, marks: true, same: false, why: String::new(), drag: None });
    add(app, v);
}

/// Read files in the background; they appear in the list as they come.
fn add(app: &mut App, v: Vec<Picked>) {
    let n = v.len();
    let mut k = 0;
    let send = app.s.service.sender();
    app.s.service.task("Reading files", n, move |_, prog| {
        if prog.stopped() || k >= v.len() {
            return crate::service::nothing();
        }
        let f = v[k].clone();
        k += 1;
        prog.step();
        let r = read(&f, "");
        let last = k >= v.len();
        send(Box::new(move |app: &mut App| match r {
            Opened::Doc(d, _) | Opened::Made(d) => app.waiting.push((f.name.clone(), *d)),
            Opened::Password(_) => {
                let g = f.clone();
                app.show_dialog(Password::new(&f.name, move |app, p| match read(&g, p) {
                    Opened::Doc(d, _) => {
                        app.waiting.push((g.name.clone(), *d));
                        true
                    }
                    _ => false,
                }));
            }
            Opened::Bad(e) => app.say(&format!("{}: {e}", f.name), true),
        }));
        if last { crate::service::nothing() } else { None }
    });
}

impl Dialog for Join {
    fn title(&self) -> String {
        "Combine Files".into()
    }
    fn width(&self) -> f32 {
        620.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        app.s.wants_files = true;
        let v = std::mem::take(&mut app.s.picked);
        if !v.is_empty() {
            add(app, v);
        }
        for (name, d) in std::mem::take(&mut app.waiting) {
            self.parts.push(Part { name, doc: Arc::new(d), pages: String::new(), pic: None });
            self.at = self.parts.len() - 1;
        }
        ui.horizontal(|ui| {
            if ui.button("Add Files…").clicked() {
                let a = Ask::new("Add Files", &[platform::READABLE]).within(&app.s.prefs.last_folder.clone());
                platform::ask_open(app, a, true, add);
            }
            let n = self.parts.len();
            let i = self.at.min(n.saturating_sub(1));
            if ui.add_enabled(n > 0, egui::Button::new("Remove")).clicked() {
                self.parts.remove(i);
            }
            if ui.add_enabled(n > 1 && i > 0, egui::Button::new("Up")).clicked() {
                self.parts.swap(i, i - 1);
                self.at = i - 1;
            }
            if ui.add_enabled(n > 1 && i + 1 < n, egui::Button::new("Down")).clicked() {
                self.parts.swap(i, i + 1);
                self.at = i + 1;
            }
            if ui.add_enabled(n > 1, egui::Button::new("By Name")).on_hover_text("Put the files in the order of their names").clicked() {
                self.parts.sort_by(|a, b| natural(&a.name, &b.name));
            }
        });
        ui.add_space(6.);
        let look = app.s.look.clone();
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 290.), Sense::hover());
        ui.painter().rect(area, 0., look.field, Stroke::new(1., look.edge), StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
        let mut moved = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut inner, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            if self.parts.is_empty() {
                ui.add_space(110.);
                ui.vertical_centered(|ui| {
                    ui.weak("Add PDF files, pictures, Word files, text or web pages.\nYou can also drop them onto this window.");
                });
            }
            let h = 58.;
            let mut rows = vec![];
            for (i, p) in self.parts.iter_mut().enumerate() {
                let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
                kit::told(&r, egui::Role::Button, &p.name, i == self.at);
                rows.push(q);
                if p.pic.is_none() {
                    let id = p.doc.page_ids()[0];
                    let (w, ph) = p.doc.page_size(id);
                    let k = (40. / w).min(48. / ph) * app.s.ctx.pixels_per_point() as f64;
                    let img = app.s.service.painter.whole(&p.doc, id, k, &Paint::default());
                    p.pic = Some(app.s.ctx.load_texture("part", crate::service::image(img, false), egui::TextureOptions::LINEAR));
                }
                let pt = ui.painter().clone();
                if i == self.at {
                    pt.rect_filled(q, 0., look.pick);
                } else if r.hovered() {
                    pt.rect_filled(q, 0., look.hot.0);
                }
                if let Some(t) = &p.pic {
                    let z = t.resolution_vec2() / ui.ctx().pixels_per_point();
                    let b = Rect::from_center_size(pos2(q.min.x + 32., q.center().y), z);
                    pt.image(t.id(), b, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), egui::Color32::WHITE);
                    pt.rect_stroke(b, 0., Stroke::new(1., look.edge), StrokeKind::Outside);
                }
                app.s.say_at(&pt, pos2(q.min.x + 64., q.min.y + 12.), &p.name, true, 12.5, q.width() - 260., look.text);
                let n = p.doc.page_count();
                pt.text(pos2(q.min.x + 64., q.min.y + 31.), Align2::LEFT_TOP, if n == 1 { "1 page".into() } else { format!("{n} pages") }, kit::font(11.5), look.weak);
                if n > 1 {
                    let f = Rect::from_min_size(pos2(q.max.x - 170., q.center().y - 11.), vec2(155., 22.));
                    let r = ui.put(f, egui::TextEdit::singleline(&mut p.pages).hint_text("All pages")).accessible_name("Pages to take");
                    if r.gained_focus() {
                        self.at = i;
                    }
                }
                if r.clicked() || r.drag_started() {
                    self.at = i;
                }
                if r.drag_started() {
                    self.drag = Some(i);
                }
                crate::theme::hline(&pt, q.x_range(), q.max.y - 1., look.edge.gamma_multiply(0.4));
            }
            // Dragging a file to another place in the list.
            if let Some(from) = self.drag {
                if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
                    let to = rows.iter().position(|q| p.y < q.center().y).unwrap_or(rows.len());
                    let y = rows.get(to).map_or_else(|| rows.last().map_or(area.min.y, |q| q.max.y), |q| q.min.y);
                    if to != from && to != from + 1 {
                        ui.painter().rect_filled(Rect::from_min_max(pos2(area.min.x, y - 1.5), pos2(area.max.x, y + 1.5)), 0., look.accent);
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        moved = Some((from, to));
                    }
                }
                if !ui.input(|i| i.pointer.any_down()) {
                    self.drag = None;
                }
            }
        });
        if let Some((from, to)) = moved {
            let p = self.parts.remove(from);
            let to = if to > from { to - 1 } else { to };
            self.parts.insert(to, p);
            self.at = to;
        }
        ui.add_space(4.);
        ui.checkbox(&mut self.marks, "A bookmark for each file");
        ui.checkbox(&mut self.same, "Make all pages the size of the first one").on_hover_text("Pages of another size are fitted, never cut");
        let n: usize = self.parts.iter().map(|p| if p.pages.trim().is_empty() { p.doc.page_count() } else { read_pages(&p.pages, p.doc.page_count()).map_or(0, |v| v.len()) }).sum();
        problem(ui, &self.why);
        let name = if n > 0 { format!("Combine {n} Pages") } else { "Combine".into() };
        match buttons(ui, &[&name, "Cancel"], n > 0 && !self.parts.is_empty()) {
            Some(0) => {
                let mut v: Vec<(Arc<Doc>, Vec<Id>, String)> = vec![];
                for p in &self.parts {
                    let all = p.doc.page_ids();
                    let pages = if p.pages.trim().is_empty() {
                        all.to_vec()
                    } else {
                        match read_pages(&p.pages, all.len()) {
                            Ok(v) => v.iter().map(|i| all[*i]).collect(),
                            Err(e) => {
                                self.why = format!("{}: {e}", p.name);
                                return false;
                            }
                        }
                    };
                    v.push((p.doc.clone(), pages, stem(&p.name)));
                }
                let (marks, same) = (self.marks, self.same);
                app.s.service.task("Combining", 0, move |_, _| {
                    let mut d = papermoth_core::pages::combine(&v, marks);
                    if same {
                        let first = d.page_ids()[0];
                        let (w, h) = d.page_size(first);
                        for p in d.page_ids().to_vec() {
                            d.fit_page(p, w, h);
                        }
                    }
                    Some(Box::new(move |app: &mut App| {
                        app.add_tab(d, "Combined.pdf", None, "");
                        if let Some(t) = app.tab() {
                            t.mark_new();
                        }
                    }))
                });
                true
            }
            x => x.is_some(),
        }
    }
}

/// Orders “page 9” before “page 10”.
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let take = |i: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = i.peek().filter(|c| c.is_ascii_digit()) {
                        s.push(*c);
                        i.next();
                    }
                    let t = s.trim_start_matches('0').to_string();
                    (t.len(), t)
                };
                let o = take(&mut x).cmp(&take(&mut y));
                if o.is_ne() {
                    return o;
                }
            }
            (Some(p), Some(q)) => {
                if p != q {
                    return p.cmp(&q);
                }
                x.next();
                y.next();
            }
            (p, q) => return p.is_some().cmp(&q.is_some()),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn order_of_names() {
        let mut v = vec!["Page 10.pdf", "page 9.pdf", "a.pdf", "Page 10b.pdf", "page 09a.pdf"];
        v.sort_by(|a, b| super::natural(a, b));
        assert_eq!(v, ["a.pdf", "page 9.pdf", "page 09a.pdf", "Page 10.pdf", "Page 10b.pdf"]);
    }
}
