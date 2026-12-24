//! The strip under the toolbars: what the chosen tool does, and how it draws.

use crate::act::{Sel, dash};
use crate::app::Shared;
use crate::command::{Cmd, Tool};
use crate::kit;
use crate::prefs::Style;
use crate::tab::Tab;
use egui::{Ui, Vec2, vec2};
use papermoth_core::annots::{Annot, Kind, NOTE_ICONS};
use papermoth_core::draw::End;
use papermoth_core::fonts;

/// Which settings something has.
#[derive(Clone, Copy, Default)]
struct Has {
    color: Option<&'static str>,
    fill: Option<&'static str>,
    ink: bool,
    width: bool,
    dash: bool,
    ends: bool,
    opacity: bool,
    font: bool,
    size: bool,
    icon: bool,
}

fn of_tool(t: Tool) -> Has {
    let line = Has { color: Some("Color"), width: true, dash: true, opacity: true, ..Default::default() };
    match t {
        Tool::Note => Has { color: Some("Color"), icon: true, opacity: true, ..Default::default() },
        Tool::Highlight | Tool::Underline | Tool::Strike | Tool::Squiggly | Tool::Replace | Tool::Insert => {
            Has { color: Some("Color"), opacity: true, ..Default::default() }
        }
        Tool::TextBox | Tool::Callout => {
            Has { color: Some("Edge"), fill: Some("Paper"), ink: true, width: true, font: true, opacity: true, ends: t == Tool::Callout, ..Default::default() }
        }
        Tool::Typewriter | Tool::AddText => Has { ink: true, font: true, ..Default::default() },
        Tool::Line | Tool::Arrow | Tool::PolyLine => Has { ends: true, ..line },
        Tool::Distance | Tool::Perimeter => Has { dash: false, ..line },
        Tool::Rect | Tool::Oval | Tool::Polygon | Tool::Cloud | Tool::Area => Has { fill: Some("Fill"), ..line },
        Tool::Pencil => Has { dash: false, ..line },
        Tool::Tick | Tool::Cross | Tool::Dot => Has { color: Some("Color"), size: true, ..Default::default() },
        Tool::Stamp | Tool::AttachFile => Has { opacity: true, ..Default::default() },
        _ => Has::default(),
    }
}

fn of_note(a: &Annot) -> Has {
    of_tool(match a.kind {
        Kind::Note => Tool::Note,
        k if k.on_text() => Tool::Highlight,
        Kind::Caret => Tool::Insert,
        Kind::Text if a.intent == "FreeTextTypeWriter" => Tool::Typewriter,
        Kind::Text if !a.callout.is_empty() => Tool::Callout,
        Kind::Text => Tool::TextBox,
        Kind::Line if a.scale.is_none() => Tool::Line,
        Kind::Line => Tool::Distance,
        Kind::PolyLine if a.scale.is_none() => Tool::PolyLine,
        Kind::PolyLine => Tool::Perimeter,
        Kind::Square | Kind::Circle | Kind::Polygon => Tool::Rect,
        Kind::Ink => Tool::Pencil,
        Kind::Stamp | Kind::File => Tool::Stamp,
        _ => Tool::Select,
    })
}

fn dash_kind(d: &[f64], w: f64) -> u8 {
    if d.is_empty() {
        0
    } else if d.len() > 2 {
        3
    } else if d[0] > w.max(1.) * 1.5 {
        1
    } else {
        2
    }
}

/// The settings of a comment, in the form the tools use.
pub fn style_of(a: &Annot) -> Style {
    let text = a.kind == Kind::Text;
    Style {
        color: if text { a.fill.unwrap_or(a.look.color) } else { a.color.unwrap_or([0.; 3]) },
        fill: if text { a.color } else { a.fill },
        opacity: a.opacity,
        width: a.width,
        dash: dash_kind(&a.dash, a.width),
        start: a.ends.0.key().into(),
        end: if text { a.ends.0.key().into() } else { a.ends.1.key().into() },
        family: a.look.family.clone(),
        size: a.look.size,
        bold: a.look.bold,
        italic: a.look.italic,
        ink: a.look.color,
        icon: a.icon.clone(),
    }
}
pub fn put_style(a: &mut Annot, s: &Style) {
    if a.kind == Kind::Text {
        if a.intent != "FreeTextTypeWriter" {
            a.fill = Some(s.color);
            a.color = s.fill;
        }
        a.ends.0 = End::from_name(&s.end);
        a.look.family = s.family.clone();
        a.look.size = s.size;
        a.look.bold = s.bold;
        a.look.italic = s.italic;
        a.look.color = s.ink;
    } else {
        a.color = Some(s.color);
        a.fill = s.fill;
        a.ends = (End::from_name(&s.start), End::from_name(&s.end));
    }
    a.opacity = s.opacity;
    a.width = s.width;
    a.dash = dash(s.dash, s.width);
    if a.kind == Kind::Note {
        a.icon = s.icon.clone();
    }
}

fn label(ui: &mut Ui, s: &Shared, t: &str) {
    ui.label(egui::RichText::new(t).size(12.).color(s.look.weak));
}

/// The controls for a style. True when something was changed.
fn row(ui: &mut Ui, s: &Shared, h: Has, st: &mut Style) -> bool {
    let mut c = false;
    if let Some(n) = h.color {
        label(ui, s, n);
        let mut v = Some(st.color);
        if kit::color_button(ui, s, &mut v, false, n) {
            st.color = v.unwrap_or(st.color);
            c = true;
        }
    }
    if let Some(n) = h.fill {
        label(ui, s, n);
        c |= kit::color_button(ui, s, &mut st.fill, true, n);
    }
    if h.width {
        label(ui, s, "Line");
        c |= ui.add(egui::DragValue::new(&mut st.width).range(0.0..=60.).speed(0.1).max_decimals(2).suffix(" pt")).changed();
    }
    if h.dash {
        let names = ["Solid", "Dashed", "Dotted", "Dash-dot"];
        kit::combo("dash").selected_text(names[st.dash.min(3) as usize]).width(76.).show_ui(ui, |ui| {
            for (i, n) in names.iter().enumerate() {
                c |= ui.selectable_value(&mut st.dash, i as u8, *n).changed();
            }
        }).response.accessible_name("Line style");
    }
    if h.ends {
        for (id, v, tip) in [("start", &mut st.start, "Start of the line"), ("end", &mut st.end, "End of the line")] {
            let shown = End::ALL.iter().find(|e| e.1 == v).map_or("None", |e| e.2);
            let r = kit::combo(id).selected_text(shown).width(94.).show_ui(ui, |ui| {
                for e in End::ALL {
                    c |= ui.selectable_value(v, e.1.to_string(), e.2).changed();
                }
            });
            r.response.accessible_name(tip).on_hover_text(tip);
        }
    }
    if h.font {
        c |= font_picker(ui, s, &mut st.family, 132.);
        c |= ui.add(egui::DragValue::new(&mut st.size).range(2.0..=400.).speed(0.25).max_decimals(1).suffix(" pt")).changed();
        for (n, v, tip) in [("B", &mut st.bold, "Bold"), ("I", &mut st.italic, "Italic")] {
            let t = egui::RichText::new(n).font(if n == "B" { kit::strong(13.) } else { kit::font(13.) });
            let t = if n == "I" { t.italics() } else { t };
            if ui.add(egui::Button::new(t).selected(*v).min_size(vec2(22., 20.))).on_hover_text(tip).clicked() {
                *v = !*v;
                c = true;
            }
        }
    }
    if h.ink {
        label(ui, s, "Text");
        let mut v = Some(st.ink);
        if kit::color_button(ui, s, &mut v, false, "Color of the words") {
            st.ink = v.unwrap_or(st.ink);
            c = true;
        }
    }
    if h.size {
        label(ui, s, "Size");
        c |= ui.add(egui::DragValue::new(&mut st.size).range(4.0..=200.).speed(0.25).max_decimals(1).suffix(" pt")).changed();
    }
    if h.icon {
        let shown = NOTE_ICONS.iter().find(|i| i.0 == st.icon).map_or("Note", |i| i.1);
        kit::combo("icon").selected_text(shown).width(90.).show_ui(ui, |ui| {
            for i in NOTE_ICONS {
                c |= ui.selectable_value(&mut st.icon, i.0.to_string(), i.1).changed();
            }
        }).response.accessible_name("Icon");
    }
    if h.opacity {
        label(ui, s, "Opacity");
        let mut v = (st.opacity * 100.).round();
        if ui.add(egui::DragValue::new(&mut v).range(5.0..=100.).speed(1.).max_decimals(0).suffix("%")).changed() {
            st.opacity = v / 100.;
            c = true;
        }
    }
    c
}

pub fn font_picker(ui: &mut Ui, _: &Shared, family: &mut String, w: f32) -> bool {
    let mut c = false;
    let id = ui.make_persistent_id("font search");
    kit::combo("font").selected_text(family.as_str()).width(w).height(360.).show_ui(ui, |ui| {
        ui.set_min_width(230.);
        let mut q = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
        let r = ui.add(egui::TextEdit::singleline(&mut q).hint_text("Search fonts").desired_width(210.));
        if ui.memory(|m| m.focused().is_none()) {
            r.request_focus();
        }
        ui.data_mut(|d| d.insert_temp(id, q.clone()));
        let low = q.to_lowercase();
        for f in ["Helvetica", "Times", "Courier"] {
            if f.to_lowercase().contains(&low) {
                c |= ui.selectable_value(family, f.to_string(), f).changed();
            }
        }
        if !fonts::library_ready() {
            ui.weak("Looking for fonts…");
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        ui.separator();
        for f in fonts::library().families() {
            if f.to_lowercase().contains(&low) {
                c |= ui.selectable_value(family, f.clone(), &f).changed();
            }
        }
    }).response.accessible_name("Font");
    c
}

pub fn show(ui: &mut Ui, s: &mut Shared, tab: Option<&mut Tab>) {
    let Some(t) = tab else { return };
    s.bar_area = ui.max_rect();
    if let crate::act::Act::Edit(e) = &mut t.act
        && matches!(e.what, crate::edit_box::What::Text(_))
    {
        return crate::content_edit::text_options(ui, s, e, false);
    }
    // What is chosen goes before the tool.
    match t.sel.clone() {
        Sel::Notes { page, ids } => {
            let v: Vec<Annot> = ids.iter().filter_map(|i| t.note(page, *i)).collect();
            if let Some(a) = v.first() {
                notes(ui, s, t, page, &v, a);
                return;
            }
        }
        Sel::Fields { page, ids } => {
            crate::fields::options(ui, s, t, page, &ids);
            return;
        }
        Sel::Items { .. } => {
            crate::content_edit::options(ui, s, t);
            return;
        }
        Sel::Box { tool: Tool::Crop, page, rect } => {
            crate::pages::crop_options(ui, s, t, page, rect);
            return;
        }
        _ => {}
    }
    let tool = s.tool;
    let all = s.edit_all && matches!(tool, Tool::EditText | Tool::EditObject);
    let (title, icon, _, tip) = if all { Cmd::EditPage } else { Cmd::Tool(tool) }.info();
    let (r, _) = ui.allocate_exact_size(vec2(18., 20.), egui::Sense::hover());
    s.icons.paint(ui.painter(), icon, egui::Rect::from_center_size(r.center(), vec2(18., 18.)), 1.);
    ui.label(egui::RichText::new(title).font(kit::strong(12.5)));
    ui.add_space(6.);
    let mut st = s.prefs.style(tool);
    if row(ui, s, of_tool(tool), &mut st) {
        s.prefs.set_style(tool, st);
    }
    if all {
        for (t, c) in [("Add Text", Tool::AddText), ("Add Picture…", Tool::AddImage)] {
            if ui.button(t).clicked() {
                s.cmds.push(Cmd::Tool(c));
            }
        }
        if ui.button("Done").on_hover_text("Back to reading").clicked() {
            s.cmds.push(Cmd::EditPage);
        }
    }
    match tool {
        Tool::Stamp => stamp_choice(ui, s),
        Tool::Redact => {
            let mut st = s.prefs.style(tool);
            label(ui, s, "Cover");
            let mut c = kit::color_button(ui, s, &mut st.fill, true, "Color of the empty place");
            label(ui, s, "Words over it");
            c |= ui.add(egui::TextEdit::singleline(&mut st.icon).hint_text("none").desired_width(110.)).accessible_name("Words over it").changed();
            let mut ink = Some(st.ink);
            if kit::color_button(ui, s, &mut ink, false, "Color of these words") {
                st.ink = ink.unwrap_or(st.ink);
                c = true;
            }
            if c {
                s.prefs.set_style(tool, st);
            }
            kit::sep(ui, s, 20.);
            if ui.button("Search and Redact…").clicked() {
                s.cmds.push(Cmd::MarkText);
            }
            if ui.button("Apply Redactions").clicked() {
                s.cmds.push(Cmd::ApplyRedactions);
            }
        }
        Tool::EditForm => {
            if ui.button("Find Fields…").clicked() {
                s.cmds.push(Cmd::DetectFields);
            }
        }
        Tool::Distance | Tool::Perimeter | Tool::Area => measure(ui, s),
        _ => {}
    }
    ui.add_space(6.);
    let hint = if tool.stays() || s.lock || tool == Tool::PlaceSign { format!("{tip}.") } else { format!("{tip}. Double-click the tool to keep it.") };
    let w = ui.available_width() - 8.;
    if w > 60. {
        let g = kit::cut(ui.painter(), &hint, kit::font(12.), w, s.look.weak);
        let (r, _) = ui.allocate_exact_size(vec2(g.size().x, 20.), egui::Sense::hover());
        ui.painter().galley(egui::pos2(r.min.x, r.center().y - g.size().y / 2.), g, s.look.weak);
    }
}

fn notes(ui: &mut Ui, s: &mut Shared, t: &mut Tab, page: papermoth_core::Id, v: &[Annot], a: &Annot) {
    let title = if v.len() == 1 { a.kind.title().to_string() } else { format!("{} comments", v.len()) };
    ui.label(egui::RichText::new(title).font(kit::strong(12.5)));
    ui.add_space(6.);
    let locked = v.iter().any(|a| a.locked);
    let mut st = style_of(a);
    let mut changed = false;
    ui.add_enabled_ui(!locked, |ui| changed = row(ui, s, of_note(a), &mut st));
    if changed {
        let merge = v.iter().fold(5u64 << 43, |m, a| m ^ a.id.num as u64);
        let was = style_of(a);
        let w: Vec<Annot> = v
            .iter()
            .map(|b| {
                let mut b = b.clone();
                // Only what was changed goes to the others too.
                let mut x = style_of(&b);
                merge_style(&mut x, &was, &st);
                put_style(&mut b, &x);
                b.modified = None;
                b
            })
            .collect();
        t.change_as("Change Look", page, merge, |d| w.iter().for_each(|b| d.set_annot(b)));
    }
    match a.kind {
        Kind::Link => {
            if ui.button("Where It Leads…").clicked() {
                s.new_link = Some((page, a.id));
            }
        }
        Kind::Redact => {
            if ui.button("Apply Redactions").clicked() {
                s.cmds.push(Cmd::ApplyRedactions);
            }
        }
        Kind::File => {
            if ui.button("Open File").clicked() {
                s.open_file = Some((page, a.id));
            }
        }
        _ => {}
    }
    if a.kind.is_comment() && v.len() == 1 && ui.button("Note").on_hover_text("Open the note of this comment").clicked() {
        t.open_popup(page, a.id, true);
    }
    if !changed && of_note(a).color.is_some() && ui.button("Use for New Ones").on_hover_text("The tool will draw like this from now on").clicked() {
        s.prefs.set_style(tool_of(a), st);
        s.say("New ones will look like this.", false);
    }
    if ui.button("Delete").clicked() {
        s.cmds.push(Cmd::Delete);
    }
    if locked {
        ui.weak("Locked");
    }
}

pub fn tool_of(a: &Annot) -> Tool {
    match a.kind {
        Kind::Note => Tool::Note,
        Kind::Highlight => Tool::Highlight,
        Kind::Underline => Tool::Underline,
        Kind::Squiggly => Tool::Squiggly,
        Kind::StrikeOut => Tool::Strike,
        Kind::Caret => Tool::Insert,
        Kind::Text if a.intent == "FreeTextTypeWriter" => Tool::Typewriter,
        Kind::Text if !a.callout.is_empty() => Tool::Callout,
        Kind::Text => Tool::TextBox,
        Kind::Line if a.scale.is_some() => Tool::Distance,
        Kind::Line if a.ends.1 == End::None => Tool::Line,
        Kind::Line => Tool::Arrow,
        Kind::Square => Tool::Rect,
        Kind::Circle => Tool::Oval,
        Kind::Polygon if a.cloud > 0. => Tool::Cloud,
        Kind::Polygon => Tool::Polygon,
        Kind::PolyLine => Tool::PolyLine,
        Kind::Ink => Tool::Pencil,
        _ => Tool::Select,
    }
}

fn merge_style(to: &mut Style, was: &Style, now: &Style) {
    macro_rules! take {
        ($($f:ident)*) => { $(if was.$f != now.$f { to.$f = now.$f.clone(); })* };
    }
    take!(color fill opacity width dash start end family size bold italic ink icon);
}

fn measure(ui: &mut Ui, s: &mut Shared) {
    // So many points on paper stand for so many real units.
    let (mut k, mut unit) = s.prefs.measure.clone();
    let paper = s.prefs.unit;
    let own = !unit.is_empty();
    label(ui, s, "Scale");
    let mut on = own;
    if ui.checkbox(&mut on, "").accessible_name("Scale of a plan").on_hover_text("Measure in the units of a plan").changed() {
        if on {
            k = 1. / paper.points();
            unit = "m".into();
        } else {
            unit.clear();
            k = 1.;
        }
    }
    if on {
        ui.label(format!("1 {} =", paper.short()));
        let mut v = k * paper.points();
        if ui.add(egui::DragValue::new(&mut v).range(1e-6..=1e9).speed(0.01).max_decimals(5)).accessible_name("In reality").changed() {
            k = v / paper.points();
        }
        ui.add(egui::TextEdit::singleline(&mut unit).desired_width(34.)).accessible_name("Unit");
        if unit.is_empty() {
            unit = " ".into();
        }
    }
    s.prefs.measure = (k, unit);
}

fn stamp_choice(ui: &mut Ui, s: &mut Shared) {
    let b = kit::label_button(ui, s, "stamp", &s.stamp_words(), 22., false, true, true);
    egui::Popup::menu(&b).show(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        kit::menu(ui, s, None, &[crate::command::M::Stamps, crate::command::M::Sep, crate::command::M::C(Cmd::AddStamp)]);
    });
}
