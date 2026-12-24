//! Making form fields and setting them up.

use crate::act::Sel;
use crate::app::{App, Shared};
use crate::command::Cmd;
use crate::dialogs::Choose;
use crate::files::stem;
use crate::kit;
use crate::platform::{self, Ask};
use crate::tab::Tab;
use egui::Ui;
use papermoth_core::forms::{Data, Dress, FieldKind, flag};
use papermoth_core::{Id, detect};

pub fn icon(k: FieldKind) -> &'static str {
    match k {
        FieldKind::Text => "textfield",
        FieldKind::Check => "checkbox",
        FieldKind::Radio => "radio",
        FieldKind::Button => "button",
        FieldKind::Combo => "combo",
        FieldKind::List => "listbox",
        FieldKind::Sign => "sigfield",
    }
}

/// Empty the named fields, or all but those; with no names, all of them.
pub fn reset(t: &mut Tab, names: &[String], but: bool) {
    let mut form = (*t.form()).clone();
    let keep: Vec<(usize, Vec<String>)> = form
        .fields
        .iter()
        .enumerate()
        .filter(|(_, f)| !names.is_empty() && names.iter().any(|n| f.name == *n || f.name.starts_with(&format!("{n}."))) == but)
        .map(|(i, f)| (i, f.value.clone()))
        .collect();
    t.change("Clear Form", crate::tab::Touch::All, |d| {
        d.reset_form(&mut form);
        for (i, v) in keep {
            d.fill(&mut form, i, v);
        }
    });
}

pub fn command(app: &mut App, c: Cmd) {
    app.finish_work();
    let Some((t, s)) = app.both() else { return };
    match c {
        Cmd::DetectFields => detect(app),
        Cmd::ClearForm => {
            reset(t, &[], true);
            s.say("The form is empty again. Undo brings back what was filled in.", false);
        }
        Cmd::FlattenForm => {
            let v = t.doc.page_ids().to_vec();
            let n = crate::pages::flat(t, &v, false, true);
            s.say(&format!("{n} field{} became part of the page.", if n == 1 { "" } else { "s" }), false);
        }
        Cmd::FieldProperties => crate::field_box::ask(app),
        Cmd::ImportForm => {
            let a = Ask::new("Import Form Data", &[("Form data", &["fdf", "xfdf", "csv", "txt", "xml", "tsv"])]).within(&s.prefs.last_folder.clone());
            platform::ask_open(app, a, false, |app, v| {
                let (Some(f), Some((t, s))) = (v.into_iter().next(), app.both()) else { return };
                let b = match f.read() {
                    Ok(b) => b,
                    Err(e) => return s.say(&crate::files::plain_error(&e, &f.name), true),
                };
                let mut d = t.doc.clone();
                let mut form = d.form();
                let n = d.import_form(&mut form, &b);
                if n == 0 {
                    return s.say("Nothing in this file belongs to a field of this form.", true);
                }
                t.change("Import Form Data", crate::tab::Touch::All, |x| *x = d);
                s.say(&format!("Filled in {n} field{}.", if n == 1 { "" } else { "s" }), false);
            });
        }
        Cmd::ExportForm => app.show_dialog(Choose::new(
            "Export Form Data",
            "Saves what is filled in, without the form. FDF and XFDF can be filled into the same form again, here or in Acrobat. A table opens in Excel.",
            &["FDF…", "XFDF…", "Table (CSV)…", "Cancel"],
            |app, k| {
                let Some((t, s)) = app.both() else { return };
                let (kind, ext) = match k {
                    0 => (Data::Fdf, "fdf"),
                    1 => (Data::Xfdf, "xfdf"),
                    2 => (Data::Csv, "csv"),
                    _ => return,
                };
                let form = t.form();
                let b = t.doc.export_form(&form, kind);
                let a = Ask::new("Export Form Data", &[(&ext.to_uppercase(), &[ext])]).named(&format!("{} data.{ext}", stem(&t.name))).within(&s.prefs.last_folder.clone());
                platform::ask_save(app, a, move |app, p| match platform::write_file(&p, &b) {
                    Ok(()) => app.say(&format!("Saved {}.", platform::file_name(&p)), false),
                    Err(e) => app.say(&crate::files::plain_error(&e, &platform::file_name(&p)), true),
                });
            },
        )),
        _ => {}
    }
}

/// Look for places to fill in on every page, then make fields of them in one step.
fn detect(app: &mut App) {
    let Some((t, s)) = app.both() else { return };
    let (doc, tab) = (t.doc.clone(), t.id);
    let ids = doc.page_ids();
    let mut found: Vec<(Id, Vec<detect::Found>)> = vec![];
    let mut i = 0;
    s.service.task("Looking for places to fill in", ids.len(), move |painter, prog| {
        if prog.stopped() {
            return crate::service::nothing();
        }
        if let Some(p) = ids.get(i) {
            let v = detect::find(&doc, painter, *p);
            if !v.is_empty() {
                found.push((*p, v));
            }
            i += 1;
            prog.step();
            return None;
        }
        let found = std::mem::take(&mut found);
        Some(Box::new(move |app: &mut App| {
            let Some(k) = app.tabs.iter().position(|t| t.id == tab) else { return };
            let (n, pages) = (found.iter().map(|f| f.1.len()).sum::<usize>(), found.len());
            if n == 0 {
                return app.say("No lines, boxes or empty cells to fill in were found. On a scanned form, use Text Field and Check Box to draw them.", true);
            }
            app.go_tab(k);
            let t = &mut app.tabs[k];
            t.change("Find Form Fields", crate::tab::Touch::Pages(found.iter().map(|f| f.0).collect()), |d| {
                for (p, v) in &found {
                    detect::add(d, *p, v);
                }
            });
            app.s.prefs.shade_fields = true;
            app.say(
                &format!("Made {n} field{} on {}. Look them over with Select Fields; Undo takes them all away.", if n == 1 { "" } else { "s" }, if pages == 1 { "1 page".into() } else { format!("{pages} pages") }),
                false,
            );
        }) as crate::service::After)
    });
}

/// How a new field looks at first.
pub fn fresh_dress(kind: FieldKind) -> Dress {
    let mut d = Dress { border: Some([0.45, 0.5, 0.56]), width: 1., ..Default::default() };
    match kind {
        FieldKind::Button => {
            d.paper = Some([0.87, 0.89, 0.92]);
            d.style = 'B';
            d.caption = "Button".into();
        }
        FieldKind::Sign => d.border = None,
        FieldKind::Radio => d.caption = "l".into(),
        FieldKind::Check => d.caption = "4".into(),
        _ => {}
    }
    d
}

pub fn add(tab: &mut Tab, s: &mut Shared, page: Id, rect: kurbo::Rect, kind: FieldKind) {
    // Radio buttons made one after another belong to one group.
    let name = match (&s.last_radio, kind) {
        (Some((t, n)), FieldKind::Radio) if *t == tab.id && tab.form().find(n).is_some() => n.clone(),
        _ => tab.doc.free_field_name(kind.stem()),
    };
    let mut dress = fresh_dress(kind);
    dress.turn = tab.doc.rotation(page);
    let id = tab.change("Add Field", page, |d| d.add_field(page, rect, kind, &name, &dress));
    if kind == FieldKind::Radio {
        s.last_radio = Some((tab.id, name));
    }
    tab.sel = Sel::Fields { page, ids: vec![id] };
    s.tool_used();
}

pub fn options(ui: &mut Ui, s: &mut Shared, t: &mut Tab, page: Id, ids: &[Id]) {
    let form = t.form();
    let v: Vec<usize> = ids.iter().filter_map(|i| form.of.get(i).map(|x| x.0)).collect();
    let Some(f) = v.first().map(|i| &form.fields[*i]) else { return };
    let title = if v.len() == 1 { f.kind.title().to_string() } else { format!("{} fields", v.len()) };
    ui.label(egui::RichText::new(title).font(kit::strong(12.5)));
    ui.add_space(6.);
    if v.len() == 1 {
        let id = egui::Id::unique(("field name", f.id));
        let mut name = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| f.name.clone());
        ui.label("Name");
        let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(150.)).accessible_name("Name");
        if r.lost_focus() && name != f.name && !name.trim().is_empty() {
            let mut g = f.clone();
            g.name = name.trim().to_string();
            t.change("Rename Field", page, |d| d.set_field(&g));
            ui.data_mut(|d| d.remove::<String>(id));
        } else if r.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, name));
        } else {
            ui.data_mut(|d| d.remove::<String>(id));
        }
        let mut must = f.is(flag::REQUIRED);
        if ui.checkbox(&mut must, "Required").changed() {
            let mut g = f.clone();
            g.flags ^= flag::REQUIRED;
            t.change("Change Field", page, |d| d.set_field(&g));
        }
    }
    if ui.button("Properties…").clicked() {
        s.cmds.push(Cmd::FieldProperties);
    }
    if v.len() > 1 {
        for (n, tip, k) in [("Left", "Line up at the left", 0), ("Top", "Line up at the top", 1), ("Same Size", "As big as the first", 2)] {
            if ui.button(n).on_hover_text(tip).clicked() {
                line_up(t, page, ids, k);
            }
        }
    }
    if ui.button("Delete").clicked() {
        s.cmds.push(Cmd::Delete);
    }
}

fn line_up(t: &mut Tab, page: Id, ids: &[Id], how: u8) {
    let rects: Vec<(Id, kurbo::Rect)> = ids.iter().filter_map(|i| t.note(page, *i).map(|a| (*i, a.rect))).collect();
    let Some(first) = rects.first().map(|r| r.1) else { return };
    t.change("Line Up", page, |d| {
        for (id, r) in &rects {
            match how {
                0 => d.shift_annot(page, *id, kurbo::Vec2::new(first.x0 - r.x0, 0.)),
                1 => d.shift_annot(page, *id, kurbo::Vec2::new(0., first.y1 - r.y1)),
                _ => {
                    let n = kurbo::Rect::new(r.x0, r.y1 - first.height(), r.x0 + first.width(), r.y1);
                    d.edit(*id, |x| {
                        x.set("Rect", n);
                    });
                    let f = d.form();
                    if let Some((i, _)) = f.of.get(id) {
                        d.draw_field(&f.fields[*i]);
                    }
                }
            }
        }
    });
}
