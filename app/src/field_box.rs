//! The properties of form fields.

use crate::act::Sel;
use crate::app::App;
use crate::dialogs::{self, Dialog, buttons, problem};
use crate::kit;
use crate::tab::Touch;
use egui::{DragValue, Sense, Stroke, StrokeKind, TextEdit, Ui, vec2};
use papermoth_core::Id;
use papermoth_core::fonts::Align;
use papermoth_core::forms::{Dress, Field, FieldKind, flag};
use papermoth_core::obj::{Dict, name};
use papermoth_core::outline::{self, Dest, Target, View};
use papermoth_core::script_calc::{self as calc, Adds, Shape};

/// The longest text is not scrolled.
const NO_SCROLL: u32 = 1 << 23;

pub struct Props {
    page: Id,
    ids: Vec<Id>,
    f: Field,
    was: Field,
    /// Which place of the field was chosen.
    at: usize,
    on: String,
    dress: Dress,
    was_dress: Dress,
    /// 0 shown and printed, 1 hidden, 2 shown but not printed, 3 printed but not shown.
    seen: usize,
    was_seen: usize,
    card: usize,
    shape: Shape,
    adds: Adds,
    least: String,
    most: String,
    act: usize,
    address: String,
    goto: usize,
    was_act: (usize, String, usize),
    item: (String, String),
    row: usize,
    focus: bool,
    wrong: String,
}

pub fn ask(app: &mut App) {
    let Some(t) = app.tab() else { return };
    let (page, ids) = match &t.sel {
        Sel::Fields { page, ids } if !ids.is_empty() => (*page, ids.clone()),
        _ => return app.say("Choose a field first, with the tool Select Fields.", true),
    };
    let form = t.form();
    let Some((i, at)) = ids.iter().find_map(|i| form.of.get(i).copied()) else { return };
    let f = form.fields[i].clone();
    let w = f.widgets[at].clone();
    let dress = t.doc.dress(w.id, &f);
    let o = t.doc.get(w.id);
    let empty = Dict::new();
    let d = o.as_dict().unwrap_or(&empty);
    let bits = t.doc.int(d, "F").unwrap_or(0);
    let seen = match (bits & 2 != 0, bits & 32 != 0, bits & 4 != 0) {
        (true, ..) => 1,
        (_, true, _) => 3,
        (_, _, false) => 2,
        _ => 0,
    };
    let names = t.names();
    let places = t.places();
    let (mut act, mut address, mut goto) = (0, String::new(), 1);
    match outline::target_of(&t.doc, d, &names) {
        Some(Target::Web(u)) => (act, address) = (1, u),
        Some(Target::Page(p)) => (act, goto) = (2, places.get(&p.page).copied().unwrap_or(0) + 1),
        Some(Target::Named(n)) => act = NAMED.iter().position(|x| x.0 == n).map_or(9, |i| i + 5),
        Some(Target::Reset(_)) => act = 3,
        Some(Target::Script(_) | Target::Submit(_) | Target::File(..) | Target::Hide(_) | Target::Layers(_)) => act = 4,
        None => {}
    }
    let (lo, hi) = calc::limits(&f.scripts.check);
    let say = |v: Option<f64>| v.map(calc::plain).unwrap_or_default();
    app.show_dialog(Props {
        page, ids, at, on: w.on.clone(), was_dress: dress.clone(), dress, seen, was_seen: seen, card: 0,
        shape: Shape::read(&f.scripts.format), adds: Adds::read(&f.scripts.calc), least: say(lo), most: say(hi),
        act, address: address.clone(), goto, was_act: (act, address, goto),
        item: Default::default(), row: 0, focus: false, wrong: String::new(), was: f.clone(), f,
    });
}

const NAMED: [(&str, &str); 5] = [("Print", "Print the document"), ("FirstPage", "Go to the first page"), ("PrevPage", "Go to the previous page"), ("NextPage", "Go to the next page"), ("LastPage", "Go to the last page")];
const DATES: [&str; 12] = ["dd/mm/yyyy", "mm/dd/yyyy", "yyyy-mm-dd", "dd.mm.yyyy", "d mmm yyyy", "d mmmm yyyy", "mmm d, yyyy", "mmmm d, yyyy", "dd/mm/yy", "mm/dd/yy", "mm/yyyy", "mmmm yyyy"];

impl Dialog for Props {
    fn title(&self) -> String {
        if self.ids.len() > 1 { format!("Properties of {} Fields", self.ids.len()) } else { format!("{} Properties", self.f.kind.title()) }
    }
    fn width(&self) -> f32 {
        500.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        use FieldKind::*;
        let kind = self.f.kind;
        let mut names = vec!["General", "Look"];
        if kind != Sign {
            names.push(if kind == Button { "Action" } else { "Options" });
        }
        if matches!(kind, Text | Combo) {
            names.extend(["Format", "Limits and Sums"]);
        }
        kit::cards(ui, &app.s, &mut self.card, &names);
        let h = 262.;
        let top = ui.cursor().min.y;
        match names.get(self.card).copied().unwrap_or("General") {
            "General" => self.general(ui, app),
            "Look" => self.look(ui, app),
            "Options" => self.options(ui, app),
            "Action" => self.action(ui, app),
            "Format" => self.format(ui, app),
            _ => self.sums(ui, app),
        }
        // All cards are equally tall, so that the buttons stay where they are.
        let used = ui.cursor().min.y - top;
        ui.add_space((h - used).max(0.));
        problem(ui, &self.wrong);
        match buttons(ui, &["OK", "Cancel"], true) {
            Some(0) => self.done(app),
            Some(_) => true,
            None => false,
        }
    }
}

fn tick(ui: &mut Ui, flags: &mut u32, bit: u32, text: &str) {
    let mut on = *flags & bit != 0;
    if ui.checkbox(&mut on, text).changed() {
        *flags ^= bit;
    }
}

impl Props {
    fn general(&mut self, ui: &mut Ui, _: &mut App) {
        if self.ids.len() == 1 || self.f.kind == FieldKind::Radio {
            let r = kit::entry(ui, 80., if self.f.kind == FieldKind::Radio { "Group" } else { "Name" }, &mut self.f.name);
            dialogs::first(ui, &r, &mut self.focus);
        }
        kit::entry(ui, 80., "Hint", &mut self.f.tip);
        ui.weak("The hint is shown when the pointer rests on the field, and is read out by screen readers.");
        ui.add_space(6.);
        kit::row(ui, 80., "Field is", |ui| {
            const V: [&str; 4] = ["Shown and printed", "Hidden", "Shown but not printed", "Printed but not shown"];
            kit::combo("seen").width(190.).selected_text(V[self.seen]).show_ui(ui, |ui| {
                for (i, n) in V.iter().enumerate() {
                    ui.selectable_value(&mut self.seen, i, *n);
                }
            });
        });
        ui.add_space(6.);
        tick(ui, &mut self.f.flags, flag::READ_ONLY, "Cannot be changed (read only)");
        tick(ui, &mut self.f.flags, flag::REQUIRED, "Must be filled in (required)");
    }

    fn look(&mut self, ui: &mut Ui, app: &mut App) {
        let d = &mut self.dress;
        kit::row(ui, 80., "Border", |ui| {
            kit::color_button(ui, &app.s, &mut d.border, true, "Color of the border");
            ui.add(DragValue::new(&mut d.width).range(0.0..=12.0).speed(0.05).max_decimals(1).suffix(" pt"));
            const V: [(char, &str); 5] = [('S', "Solid"), ('D', "Dashed"), ('B', "Raised"), ('I', "Sunken"), ('U', "Underlined")];
            kit::combo("edge").width(110.).selected_text(V.iter().find(|v| v.0 == d.style).map_or("Solid", |v| v.1)).show_ui(ui, |ui| {
                for (c, n) in V {
                    ui.selectable_value(&mut d.style, c, n);
                }
            });
        });
        kit::row(ui, 80., "Fill", |ui| {
            kit::color_button(ui, &app.s, &mut d.paper, true, "Color of the field");
        });
        if self.f.kind == FieldKind::Sign {
            return;
        }
        ui.add_space(4.);
        let tickbox = matches!(self.f.kind, FieldKind::Check | FieldKind::Radio);
        kit::row(ui, 80., if tickbox { "Mark" } else { "Text" }, |ui| {
            let mut c = Some(d.color);
            if kit::color_button(ui, &app.s, &mut c, false, "Color") {
                d.color = c.unwrap_or(d.color);
            }
            if !tickbox {
                crate::options::font_picker(ui, &app.s, &mut d.family, 150.);
                for (n, v) in [("B", &mut d.bold), ("I", &mut d.italic)] {
                    if ui.add(egui::Button::new(n).selected(*v).min_size(vec2(22., 20.))).clicked() {
                        *v = !*v;
                    }
                }
            }
        });
        kit::row(ui, 80., "Size", |ui| {
            let mut fit = d.size <= 0.;
            if ui.checkbox(&mut fit, "As large as fits").changed() {
                d.size = if fit { 0. } else { 12. };
            }
            if !fit {
                ui.add(DragValue::new(&mut d.size).range(2.0..=300.0).speed(0.2).max_decimals(1).suffix(" pt"));
            }
        });
        if matches!(self.f.kind, FieldKind::Text | FieldKind::Combo) {
            kit::row(ui, 80., "Aligned", |ui| {
                ui.radio_value(&mut self.f.align, Align::Left, "Left");
                ui.radio_value(&mut self.f.align, Align::Center, "Middle");
                ui.radio_value(&mut self.f.align, Align::Right, "Right");
            });
        }
        if self.ids.len() == 1 {
            kit::row(ui, 80., "Turned", |ui| {
                for a in [0, 90, 180, 270] {
                    ui.radio_value(&mut d.turn, a, format!("{a}°"));
                }
            });
        }
    }

    fn options(&mut self, ui: &mut Ui, app: &mut App) {
        let f = &mut self.f;
        match f.kind {
            FieldKind::Text => {
                let mut v = f.default.first().cloned().unwrap_or_default();
                if kit::entry(ui, 110., "Filled in at first", &mut v).changed() {
                    f.default = if v.is_empty() { vec![] } else { vec![v] };
                }
                ui.add_space(4.);
                tick(ui, &mut f.flags, flag::MULTILINE, "Several lines");
                tick(ui, &mut f.flags, NO_SCROLL, "No more text than fits");
                tick(ui, &mut f.flags, flag::PASSWORD, "Password: show stars instead of letters");
                let mut some = f.max_len.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut some, "At most").changed() {
                        f.max_len = some.then_some(20);
                        f.flags &= !flag::COMB;
                    }
                    if let Some(n) = &mut f.max_len {
                        ui.add(DragValue::new(n).range(1..=9999).suffix(" letters"));
                    }
                });
                ui.add_enabled_ui(f.max_len.is_some() && !f.is(flag::MULTILINE | flag::PASSWORD), |ui| {
                    tick(ui, &mut f.flags, flag::COMB, "One box for each letter");
                });
            }
            FieldKind::Check | FieldKind::Radio => {
                kit::row(ui, 110., "Mark", |ui| {
                    const V: [(&str, &str); 6] = [("4", "Tick"), ("l", "Circle"), ("8", "Cross"), ("u", "Diamond"), ("n", "Square"), ("H", "Star")];
                    let now = V.iter().find(|v| self.dress.caption.starts_with(v.0)).map_or("Tick", |v| v.1);
                    kit::combo("mark").width(120.).selected_text(now).show_ui(ui, |ui| {
                        for (c, n) in V {
                            if ui.selectable_label(now == n, n).clicked() {
                                self.dress.caption = c.into();
                            }
                        }
                    });
                });
                if self.ids.len() == 1 {
                    kit::entry(ui, 110., "Stands for", &mut self.on);
                    ui.weak(if f.kind == FieldKind::Radio { "This is stored when the button is chosen. Buttons of one group need different words here." } else { "This is stored when the box is ticked." });
                    ui.add_space(4.);
                    let mut first = f.default.first().is_some_and(|d| *d == f.widgets[self.at].on);
                    if ui.checkbox(&mut first, if f.kind == FieldKind::Radio { "Chosen at first" } else { "Ticked at first" }).changed() {
                        f.default = if first { vec![f.widgets[self.at].on.clone()] } else { vec![] };
                    }
                }
                if f.kind == FieldKind::Radio {
                    tick(ui, &mut f.flags, flag::IN_UNISON, "Buttons that stand for the same are chosen together");
                    let mut off = !f.is(flag::NO_TOGGLE_OFF);
                    if ui.checkbox(&mut off, "A second click takes the choice back").changed() {
                        f.flags ^= flag::NO_TOGGLE_OFF;
                    }
                }
            }
            FieldKind::Combo | FieldKind::List => {
                ui.horizontal(|ui| {
                    ui.label("Item");
                    let a = ui.add(TextEdit::singleline(&mut self.item.0).desired_width(150.)).accessible_name("Item");
                    ui.label("stored as");
                    let b = ui.add(TextEdit::singleline(&mut self.item.1).desired_width(110.).hint_text("the same")).accessible_name("Stored as");
                    let enter = (a.lost_focus() || b.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.add_enabled(!self.item.0.trim().is_empty(), egui::Button::new("Add")).clicked() || enter) && !self.item.0.trim().is_empty() {
                        let (shown, kept) = (self.item.0.trim().to_string(), self.item.1.trim().to_string());
                        f.options.push((if kept.is_empty() { shown.clone() } else { kept }, shown));
                        self.row = f.options.len() - 1;
                        self.item = Default::default();
                        a.request_focus();
                    }
                });
                ui.horizontal_top(|ui| {
                    let (area, _) = ui.allocate_exact_size(vec2(360., 134.), Sense::hover());
                    ui.painter().rect(area, 0., app.s.look.field, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
                    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
                    crate::kit::rows(&mut inner, egui::ScrollArea::vertical().auto_shrink([false, false]), 20., f.options.len(), |ui, rows| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        for i in rows {
                            let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.), Sense::click());
                            kit::told(&r, egui::Role::Button, &f.options[i].1, i == self.row);
                            if i == self.row {
                                ui.painter().rect_filled(q, 0., app.s.look.pick);
                            }
                            let (kept, shown) = &f.options[i];
                            let t = if kept == shown { shown.clone() } else { format!("{shown}   ({kept})") };
                            app.s.piece(ui.painter(), &t, false, 12.5, q.width() - 14., app.s.look.text).middle(ui.painter(), q.min.x + 7., q.center().y);
                            if r.clicked() {
                                self.row = i;
                            }
                        }
                    });
                    ui.vertical(|ui| {
                        let n = f.options.len();
                        let some = self.row < n;
                        if kit::push_if(ui, some, "Delete").clicked() {
                            f.options.remove(self.row);
                            self.row = self.row.min(n.saturating_sub(2));
                        }
                        if kit::push_if(ui, some && self.row > 0, "Up").clicked() {
                            f.options.swap(self.row, self.row - 1);
                            self.row -= 1;
                        }
                        if kit::push_if(ui, some && self.row + 1 < n, "Down").clicked() {
                            f.options.swap(self.row, self.row + 1);
                            self.row += 1;
                        }
                        if kit::push_if(ui, n > 1, "Sort").clicked() {
                            f.options.sort_by_key(|o| o.1.to_lowercase());
                        }
                    });
                });
                if f.kind == FieldKind::Combo {
                    tick(ui, &mut f.flags, flag::EDIT, "Something else can be typed too");
                } else {
                    tick(ui, &mut f.flags, flag::MULTI_SELECT, "Several items can be chosen");
                }
                kit::row(ui, 110., "Chosen at first", |ui| {
                    let now = f.default.first().cloned().unwrap_or_default();
                    let shown = f.options.iter().find(|o| o.0 == now).map_or("Nothing".to_string(), |o| o.1.clone());
                    let mut all = vec!["Nothing".to_string()];
                    all.extend(f.options.iter().map(|o| o.1.clone()));
                    let at = if now.is_empty() { Some(0) } else { f.options.iter().position(|o| o.0 == now).map(|i| i + 1) };
                    if let Some(i) = kit::choose(ui, &app.s, "Chosen at first", 200., &shown, &all, at) {
                        f.default = if i == 0 { vec![] } else { vec![f.options[i - 1].0.clone()] };
                    }
                });
            }
            _ => {}
        }
    }

    fn action(&mut self, ui: &mut Ui, app: &mut App) {
        kit::entry(ui, 90., "Words on it", &mut self.dress.caption);
        kit::heading(ui, &app.s, "When it is pressed");
        ui.radio_value(&mut self.act, 0, "Nothing happens");
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.act, 1, "Open a web page");
            if ui.add(TextEdit::singleline(&mut self.address).desired_width(290.).hint_text("https://")).accessible_name("Address of the web page").has_focus() {
                self.act = 1;
            }
        });
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.act, 2, "Go to page");
            let n = app.tab().map_or(1, |t| t.doc.page_count());
            if ui.add(DragValue::new(&mut self.goto).range(1..=n)).accessible_name("Page").changed() {
                self.act = 2;
            }
        });
        ui.radio_value(&mut self.act, 3, "Empty the form");
        for (i, (_, n)) in NAMED.iter().enumerate() {
            ui.radio_value(&mut self.act, i + 5, *n);
        }
        if self.was_act.0 == 4 {
            ui.radio_value(&mut self.act, 4, "What it does now (made in another program)");
        }
    }

    fn format(&mut self, ui: &mut Ui, _: &mut App) {
        let now = match &self.shape {
            Shape::Plain => 0,
            Shape::Number { .. } => 1,
            Shape::Percent { .. } => 2,
            Shape::Date(_) => 3,
            Shape::Special(_) => 4,
            Shape::Own => 5,
        };
        const V: [&str; 6] = ["Any text", "Number", "Percentage", "Date", "American code or number", "Made by hand in another program"];
        kit::row(ui, 90., "Takes", |ui| {
            kit::combo("shape").width(230.).selected_text(V[now]).show_ui(ui, |ui| {
                for (i, n) in V.iter().enumerate().take(if now == 5 { 6 } else { 5 }) {
                    if ui.selectable_label(i == now, *n).clicked() && i != now {
                        self.shape = match i {
                            1 => Shape::Number { dec: 2, style: 0, minus: 0, unit: String::new(), before: true },
                            2 => Shape::Percent { dec: 0, style: 0 },
                            3 => Shape::Date("dd/mm/yyyy".into()),
                            4 => Shape::Special(2),
                            _ => Shape::Plain,
                        };
                    }
                }
            });
        });
        let marks = |ui: &mut Ui, dec: &mut u8, style: &mut u8| {
            kit::row(ui, 90., "Decimals", |ui| {
                ui.add(DragValue::new(dec).range(0..=10));
            });
            kit::row(ui, 90., "Written", |ui| {
                const S: [&str; 5] = ["1,234.56", "1234.56", "1.234,56", "1234,56", "1'234.56"];
                kit::combo("marks").width(120.).selected_text(S[(*style as usize).min(4)]).show_ui(ui, |ui| {
                    for (i, n) in S.iter().enumerate() {
                        ui.selectable_value(style, i as u8, *n);
                    }
                });
            });
        };
        match &mut self.shape {
            Shape::Number { dec, style, minus, unit, before } => {
                marks(ui, dec, style);
                kit::row(ui, 90., "Unit", |ui| {
                    ui.add(TextEdit::singleline(unit).desired_width(70.));
                    for u in ["AED ", "$", "€", "£"] {
                        if ui.small_button(u.trim()).clicked() {
                            *unit = u.into();
                        }
                    }
                    ui.radio_value(before, true, "in front");
                    ui.radio_value(before, false, "behind");
                });
                kit::row(ui, 90., "Below zero", |ui| {
                    const S: [&str; 4] = ["With a minus", "In red", "In brackets", "Red, in brackets"];
                    kit::combo("minus").width(150.).selected_text(S[(*minus as usize).min(3)]).show_ui(ui, |ui| {
                        for (i, n) in S.iter().enumerate() {
                            ui.selectable_value(minus, i as u8, *n);
                        }
                    });
                });
            }
            Shape::Percent { dec, style } => marks(ui, dec, style),
            Shape::Date(f) => {
                kit::row(ui, 90., "Written", |ui| {
                    kit::combo("date").width(170.).selected_text(f.clone()).show_ui(ui, |ui| {
                        for d in DATES {
                            ui.selectable_value(f, d.to_string(), d);
                        }
                    });
                    ui.add(TextEdit::singleline(f).desired_width(110.));
                });
                ui.weak("d day, m month, y year. A date typed in any usual way is written like this.");
            }
            Shape::Special(k) => {
                kit::row(ui, 90., "Kind", |ui| {
                    const S: [&str; 4] = ["Zip code", "Zip code + 4", "Telephone number", "Social security number"];
                    kit::combo("special").width(190.).selected_text(S[(*k as usize).min(3)]).show_ui(ui, |ui| {
                        for (i, n) in S.iter().enumerate() {
                            ui.selectable_value(k, i as u8, *n);
                        }
                    });
                });
            }
            Shape::Own => {
                ui.weak("The small program of this field is kept as it is.");
            }
            Shape::Plain => {}
        }
        let mut s = papermoth_core::forms::Scripts::default();
        self.shape.write(&mut s);
        let sample = match &self.shape {
            Shape::Number { .. } => "-1234.5",
            Shape::Percent { .. } => "0.125",
            Shape::Date(_) => "24/12/2026",
            Shape::Special(0) => "90210",
            Shape::Special(2) => "2125550100",
            Shape::Special(_) => "902101234",
            _ => "",
        };
        if !sample.is_empty() {
            ui.add_space(6.);
            let sample = if let Shape::Date(f) = &self.shape { calc::show_day((2026, 12, 24), f) } else { sample.into() };
            kit::row(ui, 90., "Example", |ui| ui.strong(calc::format(&s.format, &sample).0));
        }
    }

    fn sums(&mut self, ui: &mut Ui, app: &mut App) {
        kit::heading(ui, &app.s, "Limits");
        ui.horizontal(|ui| {
            ui.label("Not less than");
            ui.add(TextEdit::singleline(&mut self.least).desired_width(80.)).accessible_name("Not less than");
            ui.label("and not more than");
            ui.add(TextEdit::singleline(&mut self.most).desired_width(80.)).accessible_name("Not more than");
        });
        kit::heading(ui, &app.s, "Worked out by itself");
        let now = match &self.adds {
            Adds::Nothing => 0,
            Adds::Of(..) => 1,
            Adds::Sum(_) => 2,
            Adds::Own => 3,
        };
        ui.horizontal(|ui| {
            if ui.radio(now == 0, "No, it is typed in").clicked() {
                self.adds = Adds::Nothing;
            }
            if ui.radio(now == 1, "From these fields").clicked() && now != 1 {
                self.adds = Adds::Of("SUM".into(), vec![]);
            }
            if ui.radio(now == 2, "By a sum").clicked() && now != 2 {
                self.adds = Adds::Sum(String::new());
            }
            if now == 3 {
                let _ = ui.radio(true, "By its own program");
            }
        });
        let Some(t) = app.tab() else { return };
        let form = t.form();
        let own = self.was.name.clone();
        let names: Vec<&str> = form.fields.iter().filter(|f| matches!(f.kind, FieldKind::Text | FieldKind::Combo) && f.name != own).map(|f| f.name.as_str()).collect();
        match &mut self.adds {
            Adds::Of(kind, v) => {
                kit::row(ui, 60., "It is the", |ui| {
                    const V: [(&str, &str); 5] = [("SUM", "sum"), ("PRD", "product"), ("AVG", "average"), ("MIN", "smallest"), ("MAX", "largest")];
                    kit::combo("kind").width(110.).selected_text(V.iter().find(|x| x.0 == kind).map_or("sum", |x| x.1)).show_ui(ui, |ui| {
                        for (k, n) in V {
                            ui.selectable_value(kind, k.to_string(), n);
                        }
                    });
                    ui.label(format!("of {} fields", v.len()));
                });
                egui::ScrollArea::vertical().max_height(96.).auto_shrink([false, false]).show_rows(ui, 18., names.len(), |ui, rows| {
                    for i in rows {
                        let mut on = v.iter().any(|n| n == names[i]);
                        if ui.checkbox(&mut on, names[i]).changed() {
                            if on { v.push(names[i].into()) } else { v.retain(|n| n != names[i]) }
                        }
                    }
                });
            }
            Adds::Sum(t) => {
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(t).desired_width(300.).hint_text("Net * 0.05 + Fee")).accessible_name("Sum");
                    let all: Vec<String> = names.iter().map(|n| n.to_string()).collect();
                    if let Some(i) = kit::choose(ui, &app.s, "Add a field", 140., "Add a field", &all, None) {
                        if !t.is_empty() && !t.ends_with(' ') {
                            t.push(' ');
                        }
                        *t += &calc::in_sum(names[i]);
                    }
                });
                if !t.trim().is_empty() {
                    match calc::try_sum(t, &form) {
                        Ok(v) => ui.weak(format!("With what is filled in now this gives {v}.")),
                        Err(e) => ui.weak(e),
                    };
                }
            }
            _ => {}
        }
    }

    fn done(&mut self, app: &mut App) -> bool {
        let Some(t) = app.tab() else { return true };
        let form = t.form();
        let name_now = self.f.name.trim().to_string();
        if name_now.is_empty() {
            self.wrong = "The field needs a name.".into();
            return false;
        }
        if name_now != self.was.name && form.find(&name_now).is_some() {
            self.wrong = format!("There is another field called “{name_now}”.");
            return false;
        }
        self.f.name = name_now;
        let num = |s: &str| if s.trim().is_empty() { Some(None) } else { calc::number(s).map(Some) };
        let (Some(lo), Some(hi)) = (num(&self.least), num(&self.most)) else {
            self.wrong = "The limits must be numbers.".into();
            return false;
        };
        if let Adds::Sum(s) = &self.adds
            && !s.trim().is_empty()
            && let Err(e) = calc::try_sum(s, &form)
        {
            self.wrong = e;
            return false;
        }
        self.shape.write(&mut self.f.scripts);
        self.adds.write(&mut self.f.scripts);
        if (lo, hi) != calc::limits(&self.was.scripts.check) {
            self.f.scripts.check = calc::write_limits((lo, hi));
        }
        let act = (self.act, self.address.clone(), self.goto);
        let target = (act != self.was_act).then(|| match self.act {
            1 => Some(Target::Web(crate::links::address(&self.address))),
            2 => t.doc.page_ids().get(self.goto - 1).map(|p| Target::Page(Dest { page: *p, view: View::Fit })),
            3 => Some(Target::Reset(Dict::new().with("S", name("ResetForm")))),
            k @ 5..=9 => Some(Target::Named(NAMED[k - 5].0.into())),
            _ => None,
        });
        let on = (self.ids.len() == 1 && self.on.trim() != self.was.widgets[self.at].on).then(|| self.on.trim().to_string());
        let (f, was, dress, was_dress, seen) = (&self.f, &self.was, &self.dress, &self.was_dress, (self.seen != self.was_seen).then_some(self.seen));
        let ids = self.ids.clone();
        t.change("Field Properties", Touch::All, |d| {
            let mut done: Vec<Id> = vec![];
            for id in &ids {
                let form = d.form();
                let Some((i, k)) = form.of.get(id).copied() else { continue };
                let mut g = form.fields[i].clone();
                let place = g.widgets[k].clone();
                if !done.contains(&g.id) {
                    done.push(g.id);
                    if g.id == was.id {
                        g.name = f.name.clone();
                    }
                    // Only what was changed is passed on to the others.
                    macro_rules! same { ($($n:ident)*) => { $(if f.$n != was.$n { g.$n = f.$n.clone(); })* } }
                    same!(tip options max_len align);
                    if f.default != was.default && (g.kind == f.kind) {
                        g.default = f.default.clone();
                    }
                    let bits = f.flags ^ was.flags;
                    g.flags = g.flags & !bits | f.flags & bits;
                    if matches!(g.kind, FieldKind::Text | FieldKind::Combo) {
                        macro_rules! prog { ($($n:ident)*) => { $(if f.scripts.$n != was.scripts.$n { g.scripts.$n = f.scripts.$n.clone(); })* } }
                        prog!(key format check calc);
                    }
                    d.set_field(&g);
                }
                if let Some(on) = &on {
                    d.set_on_value(&place, on);
                }
                let mut look = d.dress(*id, &g);
                macro_rules! worn { ($($n:ident)*) => { $(if dress.$n != was_dress.$n { look.$n = dress.$n.clone(); })* } }
                let before = look.clone();
                worn!(paper border width style family bold italic size color caption turn);
                if look != before {
                    d.redress(*id, &look);
                }
                if let Some(s) = seen {
                    d.edit(*id, |x| {
                        x.set("F", [4, 2, 0, 36][s]);
                    });
                }
                if let Some(a) = &target {
                    d.edit(*id, |x| {
                        match a {
                            Some(a) => x.set("A", outline::action(a)),
                            None => return drop(x.remove("A")),
                        };
                    });
                }
            }
            // What is worked out is worked out at once.
            let mut form = d.form();
            if let Some(i) = form.fields.iter().position(|x| x.id == was.id)
                && !f.scripts.calc.is_empty()
                && let Some(v) = calc::run(&f.scripts.calc, &form)
            {
                d.fill(&mut form, i, if v.is_empty() { vec![] } else { vec![v] });
            }
        });
        t.sel = Sel::Fields { page: self.page, ids: self.ids.clone() };
        true
    }
}
