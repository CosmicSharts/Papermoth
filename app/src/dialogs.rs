//! Questions in a window of their own, and the pieces they are made of.

use crate::app::{App, Shared};
use crate::kit;
use crate::tab::Tab;
use egui::{Align, Key, Layout, Ui, vec2};

pub trait Dialog {
    fn title(&self) -> String;
    fn width(&self) -> f32 {
        420.
    }
    fn can_escape(&self) -> bool {
        true
    }
    /// Draw it. True when it should close.
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool;
    fn closed(self: Box<Self>, _: &mut App) {}
}

/// The row of buttons at the bottom. The first is the one that Enter presses.
pub fn buttons(ui: &mut Ui, names: &[&str], ready: bool) -> Option<usize> {
    let mut out = None;
    ui.add_space(12.);
    // On a Mac the main button stands at the far right, elsewhere it comes first.
    let mac = cfg!(target_os = "macos");
    let enter = ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.any()) && !ui.ctx().data(|d| d.get_temp::<bool>(many_lines()).unwrap_or(false));
    // Of a fixed height: otherwise the row fills what an earlier, higher dialog left over.
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 24.), Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let n = names.len();
        let order: Vec<usize> = if mac { (0..n).collect() } else { (0..n).rev().collect() };
        for i in order {
            let mut b = egui::Button::new(names[i]).min_size(vec2(82., 24.));
            if i == 0 {
                let c = ui.visuals().selection.stroke.color;
                b = b.stroke(egui::Stroke::new(1.6, c));
            }
            if ui.add_enabled(i > 0 || ready, b).clicked() {
                out = Some(i);
            }
        }
    });
    if enter && ready && out.is_none() {
        out = Some(0);
    }
    out
}
/// Set while a field of several lines has the keyboard, so that Enter stays there.
fn many_lines() -> egui::Id {
    egui::Id::unique("many lines")
}
pub fn lines(ui: &mut Ui, text: &mut String, rows: usize, hint: &str) -> egui::Response {
    let r = ui.add(egui::TextEdit::multiline(text).desired_rows(rows).desired_width(f32::INFINITY).hint_text(hint));
    // Asked before: inside `data_mut` it would wait for itself.
    let on = r.has_focus();
    ui.ctx().data_mut(|d| d.insert_temp(many_lines(), on));
    r
}

/// Give the keyboard to a field when the dialog opens.
pub fn first(ui: &Ui, r: &egui::Response, done: &mut bool) {
    if !*done {
        *done = true;
        r.request_focus();
        ui.ctx().request_repaint();
    }
}

/// A message.
pub struct Say {
    title: String,
    text: String,
}
impl Say {
    pub fn new(title: &str, text: &str) -> Self {
        Self { title: title.into(), text: text.into() }
    }
}
impl Dialog for Say {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let c = app.s.look.text;
        let w = ui.available_width();
        app.s.say_wrapped(ui, &self.text, w, c);
        buttons(ui, &["OK"], true).is_some()
    }
}

type Pick = Box<dyn FnOnce(&mut App, usize)>;

/// A question with a few answers. Closing it counts as the last one.
pub struct Choose {
    title: String,
    text: String,
    names: Vec<String>,
    then: Option<Pick>,
    got: Option<usize>,
}
impl Choose {
    pub fn new(title: &str, text: &str, names: &[&str], then: impl FnOnce(&mut App, usize) + 'static) -> Self {
        Self { title: title.into(), text: text.into(), names: names.iter().map(|n| n.to_string()).collect(), then: Some(Box::new(then)), got: None }
    }
}
impl Dialog for Choose {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let c = app.s.look.text;
        let w = ui.available_width();
        app.s.say_wrapped(ui, &self.text, w, c);
        let n: Vec<&str> = self.names.iter().map(String::as_str).collect();
        self.got = buttons(ui, &n, true);
        self.got.is_some()
    }
    fn closed(mut self: Box<Self>, app: &mut App) {
        let k = self.got.unwrap_or(self.names.len() - 1);
        if let Some(f) = self.then.take() {
            f(app, k);
        }
    }
}

type Try = Box<dyn FnMut(&mut App, &str) -> bool>;

/// Asks for the password of a file until it is right.
pub struct Password {
    name: String,
    text: String,
    wrong: bool,
    focus: bool,
    see: bool,
    then: Try,
}
impl Password {
    pub fn new(name: &str, then: impl FnMut(&mut App, &str) -> bool + 'static) -> Self {
        Self { name: name.into(), text: String::new(), wrong: false, focus: false, see: false, then: Box::new(then) }
    }
}
impl Dialog for Password {
    fn title(&self) -> String {
        "Password".into()
    }
    fn width(&self) -> f32 {
        400.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let c = app.s.look.text;
        let w = ui.available_width();
        app.s.say_wrapped(ui, &format!("“{}” is protected. Type its password to open it.", self.name), w, c);
        ui.add_space(8.);
        let r = ui.add(egui::TextEdit::singleline(&mut self.text).password(!self.see).desired_width(f32::INFINITY)).accessible_name("Password");
        first(ui, &r, &mut self.focus);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.see, "Show what I type");
            if self.wrong {
                ui.colored_label(egui::Color32::from_rgb(200, 50, 40), "That is not the password.");
            }
        });
        match buttons(ui, &["Open", "Cancel"], !self.text.is_empty()) {
            Some(0) => {
                let t = self.text.clone();
                if (self.then)(app, &t) {
                    return true;
                }
                self.wrong = true;
                self.text.clear();
                self.focus = false;
                false
            }
            Some(_) => true,
            None => false,
        }
    }
}

/// Go to a page by its number or name.
pub struct GoTo {
    text: String,
    focus: bool,
}
impl GoTo {
    pub fn new() -> Self {
        Self { text: String::new(), focus: false }
    }
}
impl Dialog for GoTo {
    fn title(&self) -> String {
        "Go to Page".into()
    }
    fn width(&self) -> f32 {
        300.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let n = app.tab().map_or(0, |t| t.doc.page_count());
        ui.horizontal(|ui| {
            ui.label("Page");
            let r = ui.add(egui::TextEdit::singleline(&mut self.text).desired_width(90.)).accessible_name("Page");
            first(ui, &r, &mut self.focus);
            ui.label(format!("of {n}"));
        });
        match buttons(ui, &["OK", "Cancel"], !self.text.trim().is_empty()) {
            Some(0) => {
                app.s.go_page = Some(self.text.trim().to_string());
                true
            }
            Some(_) => true,
            None => false,
        }
    }
}

/// Which pages something is done to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Which {
    All,
    Now,
    Picked,
    Some,
}
#[derive(Clone, Debug)]
pub struct Pages {
    pub which: Which,
    pub text: String,
    /// 0 all, 1 odd, 2 even.
    pub parity: u8,
}
impl Pages {
    /// The pages chosen in the thumbnails when there are any, otherwise the given start.
    pub fn new(t: Option<&Tab>, or: Which) -> Self {
        let picked = t.is_some_and(|t| !t.picked.is_empty());
        Self { which: if picked { Which::Picked } else { or }, text: String::new(), parity: 0 }
    }
    pub fn show(&mut self, ui: &mut Ui, s: &Shared, t: Option<&Tab>, parity: bool) {
        kit::heading(ui, s, "Pages");
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut self.which, Which::All, "All");
            if let Some(t) = t {
                ui.radio_value(&mut self.which, Which::Now, format!("This page ({})", t.page() + 1));
                if !t.picked.is_empty() {
                    ui.radio_value(&mut self.which, Which::Picked, format!("Chosen pages ({})", t.picked.len()));
                }
            }
            let some = ui.radio_value(&mut self.which, Which::Some, "Pages").clicked();
            let r = ui.add(egui::TextEdit::singleline(&mut self.text).hint_text("1-3, 8, 12-").desired_width(110.)).accessible_name("Page numbers");
            if some {
                r.request_focus();
            }
            if r.gained_focus() || r.changed() {
                self.which = Which::Some;
            }
        });
        if parity {
            ui.horizontal(|ui| {
                for (i, n) in ["Odd and even", "Odd only", "Even only"].iter().enumerate() {
                    ui.radio_value(&mut self.parity, i as u8, *n);
                }
            });
        }
    }
    /// Page numbers counted from 0.
    pub fn get(&self, t: &Tab) -> Result<Vec<usize>, String> {
        let n = t.doc.page_count();
        let v: Vec<usize> = match self.which {
            Which::All => (0..n).collect(),
            Which::Now => vec![t.page()],
            Which::Picked => t.picked.iter().copied().filter(|p| *p < n).collect(),
            Which::Some => read_pages(&self.text, n)?,
        };
        let v: Vec<usize> = v
            .into_iter()
            .filter(|p| match self.parity {
                1 => p % 2 == 0,
                2 => p % 2 == 1,
                _ => true,
            })
            .collect();
        if v.is_empty() { Err("No pages are chosen.".into()) } else { Ok(v) }
    }
}

pub use papermoth_core::pages::{read_pages, show_pages};

/// Red words under the controls when something is wrong.
pub fn problem(ui: &mut Ui, t: &str) {
    if !t.is_empty() {
        ui.add_space(4.);
        ui.colored_label(egui::Color32::from_rgb(200, 50, 40), t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_lists() {
        assert_eq!(read_pages("1-3, 8,9-", 10).unwrap(), [0, 1, 2, 7, 8, 9]);
        assert_eq!(read_pages("3-1", 5).unwrap(), [2, 1, 0]);
        assert!(read_pages("0", 5).is_err() && read_pages("6", 5).is_err() && read_pages("x", 5).is_err() && read_pages(" ", 5).is_err());
        assert_eq!(show_pages(&[0, 1, 2, 7, 9, 10]), "1-3, 8, 10-11");
    }
}
