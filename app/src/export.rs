//! Saving as something else: Word, Excel, web page, Markdown, plain text and pictures.

use crate::app::App;
use crate::command::Cmd;
use crate::dialogs::{Dialog, Pages, Which, buttons, problem};
use crate::files::{plain_error, stem};
use crate::kit;
use crate::platform::{self, Ask};
use crate::service::{After, Progress, nothing};
use egui::Ui;
use papermoth_core::export::{self, Book, Sheets};
use papermoth_core::images::{self, Pixels};
use papermoth_core::layout::{self, Taste};
use papermoth_core::render::{Paint, Painter};
use papermoth_core::{Doc, Id};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// What a document can be turned into.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Text,
    Markdown,
    Html,
    Word,
    Excel,
}

/// The settings used last.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Set {
    /// Every page begins on a new page.
    breaks: bool,
    pictures: bool,
    open_tables: bool,
    sheets: u8,
    csv: bool,
    stands: bool,
    /// 0 JPEG, 1 PNG, 2 TIFF.
    format: u8,
    dpi: f64,
    quality: u8,
    /// 0 color, 1 gray, 2 black and white.
    ink: u8,
    notes: bool,
    least: u32,
    open: bool,
}
impl Default for Set {
    fn default() -> Self {
        Self { breaks: false, pictures: true, open_tables: true, sheets: 0, csv: false, stands: false, format: 0, dpi: 150., quality: 85, ink: 0, notes: true, least: 64, open: true }
    }
}

struct Export {
    what: Cmd,
    pages: Pages,
    set: Set,
    wrong: Option<String>,
}

pub fn ask(app: &mut App, c: Cmd) {
    let Some(t) = app.tab() else { return };
    if !crate::state::allowed(t).copy {
        app.say("The author of this document does not allow its contents to be copied. The password that controls this lifts it.", true);
        return;
    }
    let pages = Pages::new(Some(t), Which::All);
    let set = platform::read_setting("export.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    app.show_dialog(Export { what: c, pages, set, wrong: None });
}

impl Dialog for Export {
    fn title(&self) -> String {
        match self.what {
            Cmd::ExportWord => "Export as Word Document",
            Cmd::ExportExcel => "Export Tables",
            Cmd::ExportText => "Export as Plain Text",
            Cmd::ExportHtml => "Export as Web Page",
            Cmd::ExportMarkdown => "Export as Markdown",
            Cmd::ExportImages => "Save Pages as Pictures",
            _ => "Save the Pictures in This Document",
        }
        .into()
    }
    fn width(&self) -> f32 {
        440.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        self.pages.show(ui, &app.s, app.tabs.get(app.now), false);
        kit::heading(ui, &app.s, "How");
        let s = &mut self.set;
        match self.what {
            Cmd::ExportWord => {
                ui.radio_value(&mut s.breaks, false, "As one text that flows, easiest to go on writing in");
                ui.radio_value(&mut s.breaks, true, "Page by page: each page begins on a new one");
                ui.add_space(4.);
                ui.checkbox(&mut s.pictures, "With pictures and drawings");
                ui.checkbox(&mut s.open_tables, "Find tables without lines too");
            }
            Cmd::ExportExcel => {
                for (i, n) in ["Every table on a sheet of its own", "All tables on one sheet", "Everything on one sheet, the text between the tables too"].iter().enumerate() {
                    ui.radio_value(&mut s.sheets, i as u8, *n);
                }
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    ui.label("File");
                    ui.radio_value(&mut s.csv, false, "Excel workbook");
                    ui.radio_value(&mut s.csv, true, "Values with commas (CSV)");
                });
                ui.checkbox(&mut s.open_tables, "Find tables without lines too");
                ui.weak("Numbers, dates and percentages stay numbers you can count with.");
            }
            Cmd::ExportText => {
                ui.radio_value(&mut s.stands, false, "As a text that flows, with paragraphs put back together");
                ui.radio_value(&mut s.stands, true, "Every line where it stands on the page");
            }
            Cmd::ExportHtml | Cmd::ExportMarkdown => {
                let t = if self.what == Cmd::ExportHtml { "With pictures, inside the same file" } else { "With pictures, in a folder beside the file" };
                ui.checkbox(&mut s.pictures, t);
                ui.checkbox(&mut s.open_tables, "Find tables without lines too");
            }
            Cmd::ExportImages => {
                kit::row(ui, 90., "File", |ui| {
                    for (i, n) in ["JPEG", "PNG", "TIFF"].iter().enumerate() {
                        ui.radio_value(&mut s.format, i as u8, *n);
                    }
                });
                kit::row(ui, 90., "Resolution", |ui| {
                    ui.add(egui::DragValue::new(&mut s.dpi).range(18.0..=1200.0).max_decimals(0).suffix(" dots per inch"));
                    for d in [96., 150., 300., 600.] {
                        if ui.small_button(format!("{d}")).clicked() {
                            s.dpi = d;
                        }
                    }
                });
                if s.format == 0 {
                    kit::row(ui, 90., "Quality", |ui| {
                        kit::slider(ui, egui::Slider::new(&mut s.quality, 20..=100));
                    });
                }
                kit::row(ui, 90., "Colors", |ui| {
                    for (i, n) in ["Color", "Gray", "Black and white"].iter().enumerate() {
                        ui.radio_value(&mut s.ink, i as u8, *n);
                    }
                });
                ui.checkbox(&mut s.notes, "With comments and filled in fields");
                if let Some(t) = app.tabs.get(app.now) {
                    let (w, h) = t.doc.page_size(t.page_id(t.page()));
                    let k = scale(w, h, s.dpi);
                    ui.weak(format!("This page will have {:.0} × {:.0} dots.{}", w * k, h * k, if k < s.dpi / 72. * 0.999 { " It is too large for more." } else { "" }));
                }
            }
            _ => {
                kit::row(ui, 160., "Leave out smaller than", |ui| {
                    ui.add(egui::DragValue::new(&mut s.least).range(1..=4000).suffix(" dots"));
                });
                ui.weak("Pictures are saved as they are inside the document, at their full size.");
            }
        }
        if !cfg!(target_arch = "wasm32") {
            ui.add_space(4.);
            ui.checkbox(&mut s.open, "Open it afterwards");
        }
        problem(ui, self.wrong.as_deref().unwrap_or(""));
        match buttons(ui, &["Export…", "Cancel"], true) {
            Some(0) => {
                let Some(t) = app.tabs.get(app.now) else { return true };
                let nums = match self.pages.get(t) {
                    Ok(v) => v,
                    Err(e) => {
                        self.wrong = Some(e);
                        return false;
                    }
                };
                if let Ok(b) = serde_json::to_vec(&self.set) {
                    platform::write_setting("export.json", &b);
                }
                let all = t.doc.page_ids();
                let ids: Vec<(usize, Id)> = nums.into_iter().map(|n| (n, all[n])).collect();
                let (doc, name) = (t.doc.clone(), stem(&t.name).to_string());
                match self.what {
                    Cmd::ExportImages | Cmd::ExtractImages => pictures(app, self.what, doc, name, ids, self.set.clone()),
                    _ => words(app, self.what, doc, name, ids, self.set.clone()),
                }
                true
            }
            Some(_) => true,
            None => false,
        }
    }
}

fn taste(s: &Set) -> Taste {
    Taste { pictures: s.pictures, open_tables: s.open_tables }
}

fn words(app: &mut App, what: Cmd, doc: Doc, name: String, ids: Vec<(usize, Id)>, set: Set) {
    let (title, ext): (&str, &str) = match what {
        Cmd::ExportWord => ("Word Document", "docx"),
        Cmd::ExportExcel if set.csv => ("Values with Commas", "csv"),
        Cmd::ExportExcel => ("Excel Workbook", "xlsx"),
        Cmd::ExportHtml => ("Web Page", "html"),
        Cmd::ExportMarkdown => ("Markdown", "md"),
        _ => ("Plain Text", "txt"),
    };
    let a = Ask::new("Export", &[(title, &[ext])]).named(&format!("{name}.{ext}")).within(&app.s.prefs.last_folder.clone());
    platform::ask_save(app, a, move |app, p| {
        let mut pages: Vec<layout::Page> = vec![];
        let mut texts: Vec<String> = vec![];
        let mut i = 0;
        let mut taste = taste(&set);
        if matches!(what, Cmd::ExportExcel | Cmd::ExportText) {
            taste.pictures = false;
        }
        app.s.service.task("Exporting", ids.len(), move |painter, prog| {
            if prog.stopped() {
                return nothing();
            }
            if let Some((_, id)) = ids.get(i) {
                if what == Cmd::ExportText && set.stands {
                    texts.push(export::as_it_stands(&doc, painter, *id));
                } else {
                    pages.push(layout::read_page(&doc, painter, *id, &taste));
                }
                i += 1;
                prog.step();
                return None;
            }
            let b = Book::from_pages(&doc, std::mem::take(&mut pages), set.breaks && what == Cmd::ExportWord, what == Cmd::ExportWord);
            let mut more: Vec<(String, Vec<u8>)> = vec![];
            let mut note = String::new();
            let main = match what {
                Cmd::ExportWord => export::word(&b),
                Cmd::ExportExcel if set.csv => export::csv(&b).into_bytes(),
                Cmd::ExportExcel => {
                    let n = b.tables();
                    note = match n {
                        0 => " No tables were found, so every paragraph is a row.".into(),
                        1 => " It has 1 table.".into(),
                        n => format!(" It has {n} tables."),
                    };
                    export::workbook(&b, if n == 0 { Sheets::All } else { [Sheets::Tables, Sheets::One, Sheets::All][set.sheets.min(2) as usize] })
                }
                Cmd::ExportHtml => export::html(&b, &name).into_bytes(),
                Cmd::ExportMarkdown => {
                    let folder = format!("{} files", stem(&platform::file_name(&p)));
                    let (t, f) = export::markdown(&b, if set.pictures && !cfg!(target_arch = "wasm32") { &folder } else { "" });
                    more = f;
                    t.into_bytes()
                }
                _ if set.stands => texts.join("\u{c}\n").into_bytes(),
                _ => export::text(&b).into_bytes(),
            };
            let empty = main.len() < 4 || what != Cmd::ExportText && b.blocks().next().is_none();
            let (p, open) = (p.clone(), set.open);
            let done = (|| -> std::io::Result<()> {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(dir) = p.parent() {
                    for (n, b) in &more {
                        let f = dir.join(n);
                        if let Some(d) = f.parent() {
                            std::fs::create_dir_all(d)?;
                        }
                        platform::write_file(&f, b)?;
                    }
                }
                platform::write_file(&p, &main)
            })();
            let _ = &more;
            Some(Box::new(move |app: &mut App| {
                let n = platform::file_name(&p);
                match done {
                    Err(e) => app.say(&plain_error(&e, &n), true),
                    Ok(()) if empty => app.say("There are no words on these pages. If they are pictures of a page, make them searchable first (Document, Recognize Text).", true),
                    Ok(()) => {
                        app.say(&format!("Saved {n}.{note}"), false);
                        if open {
                            platform::open_with_system(&p);
                        }
                    }
                }
            }) as After)
        });
    });
}

/// Pictures can only be so large before nothing can open them.
fn scale(w: f64, h: f64, dpi: f64) -> f64 {
    let k = dpi / 72.;
    k.min(30_000. / w.max(h)).min((120e6 / (w * h)).sqrt())
}

/// A page as a picture.
fn page_picture(doc: &Doc, painter: &mut Painter, id: Id, dpi: f64, ink: u8, notes: bool) -> (Pixels, f64) {
    let (w, h) = doc.page_size(id);
    let k = scale(w, h, dpi);
    let t = painter.whole(doc, id, k, &Paint { notes, ..Paint::default() });
    let p = Pixels { w: t.w as u32, h: t.h as u32, n: 3, data: t.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect() };
    let p = match ink {
        1 => images::gray(&p),
        2 => images::two_tone(&p),
        _ => p,
    };
    (p, k * 72.)
}

fn pictures(app: &mut App, what: Cmd, doc: Doc, name: String, ids: Vec<(usize, Id)>, set: Set) {
    let ext = ["jpg", "png", "tif"][set.format.min(2) as usize];
    let one = what == Cmd::ExportImages && (ids.len() == 1 || set.format == 2);
    if one || cfg!(target_arch = "wasm32") {
        let ext = if one { ext } else { "zip" };
        let a = Ask::new("Export", &[(&ext.to_uppercase(), &[ext])]).named(&format!("{name}.{ext}")).within(&app.s.prefs.last_folder.clone());
        platform::ask_save(app, a, move |app, p| go(app, what, doc, name, ids, set, p, !one));
        return;
    }
    let a = Ask::new("Folder for the Pictures", &[]).within(&app.s.prefs.last_folder.clone());
    platform::ask_folder(app, a, move |app, dir| go(app, what, doc, name, ids, set, dir, false));
}

fn go(app: &mut App, what: Cmd, doc: Doc, name: String, ids: Vec<(usize, Id)>, set: Set, to: PathBuf, zip: bool) {
    let digits = ids.iter().map(|i| i.0 + 1).max().unwrap_or(1).to_string().len();
    let one = what == Cmd::ExportImages && (ids.len() == 1 || set.format == 2) && !zip;
    let doc = Arc::new(doc);
    let mut i = 0;
    let mut n = 0;
    let mut seen = std::collections::HashSet::new();
    let mut sheets: Vec<Pixels> = vec![];
    let mut kept: Vec<(String, Vec<u8>)> = vec![];
    let mut dots = set.dpi;
    app.s.service.task(if what == Cmd::ExportImages { "Saving pages as pictures" } else { "Saving pictures" }, ids.len(), move |painter, prog: &Progress| {
        let end = |r: Result<String, String>, open: Option<PathBuf>| -> Option<After> {
            Some(Box::new(move |app: &mut App| match r {
                Ok(t) => {
                    app.say(&t, false);
                    if let Some(p) = open {
                        platform::open_with_system(&p);
                    }
                }
                Err(e) => app.say(&e, true),
            }))
        };
        if prog.stopped() {
            return end(Err(format!("Stopped after {n} pictures.")), None);
        }
        let mut save = |file: String, b: Vec<u8>| -> Result<(), String> {
            if zip {
                kept.push((file, b));
                return Ok(());
            }
            let p = if one { to.clone() } else { free(&to, &file) };
            platform::write_file(&p, &b).map_err(|e| plain_error(&e, &platform::file_name(&p)))
        };
        let Some((k, id)) = ids.get(i) else {
            if !sheets.is_empty()
                && let Err(e) = save(format!("{name}.tif"), images::to_tiff(&sheets, dots))
            {
                return end(Err(e), None);
            }
            if zip {
                let v: Vec<(&str, &[u8])> = kept.iter().map(|k| (k.0.as_str(), &k.1[..])).collect();
                if let Err(e) = platform::write_file(&to, &papermoth_core::zipped::write(&v)) {
                    return end(Err(plain_error(&e, &platform::file_name(&to))), None);
                }
            }
            let t = match (what, n) {
                (Cmd::ExportImages, _) if one => format!("Saved {}.", platform::file_name(&to)),
                (_, 0) => return end(Err("There are no pictures of this size on these pages.".into()), None),
                (_, 1) => "Saved 1 picture.".to_string(),
                (_, n) => format!("Saved {n} pictures."),
            };
            return end(Ok(t), set.open.then(|| to.clone()));
        };
        i += 1;
        if what == Cmd::ExportImages {
            let (p, d) = page_picture(&doc, painter, *id, set.dpi, set.ink, set.notes);
            n += 1;
            if set.format == 2 {
                dots = d;
                sheets.push(p);
            } else {
                let mut b = if set.format == 0 { images::to_jpeg(&p, set.quality) } else { images::to_png(&p) };
                images::set_dpi(&mut b, d);
                if let Err(e) = save(format!("{name} {:0digits$}.{}", k + 1, ["jpg", "png"][set.format as usize]), b) {
                    return end(Err(e), None);
                }
            }
        } else {
            let scene = painter.scene(&doc, *id, true, &Default::default());
            let mut here = 0;
            for it in &scene.items {
                let papermoth_core::content::ItemKind::Image { id: Some(x), w, h, .. } = it.kind else { continue };
                if w.max(h) < set.least || !seen.insert(x) {
                    continue;
                }
                if let Some(b) = layout::picture_file(&doc, painter, x) {
                    here += 1;
                    n += 1;
                    let ext = if b.starts_with(&[0xff, 0xd8]) { "jpg" } else { "png" };
                    if let Err(e) = save(format!("{name} page {:0digits$} picture {here}.{ext}", k + 1), b) {
                        return end(Err(e), None);
                    }
                }
            }
        }
        prog.step();
        None
    });
}

/// A name in a folder that nothing has yet.
fn free(dir: &std::path::Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (a, e) = name.rsplit_once('.').unwrap_or((name, ""));
    (2..).map(|i| dir.join(format!("{a} ({i}).{e}"))).find(|p| !p.exists()).unwrap_or(p)
}

/// Turn pages into something else, in one go.
pub fn make(doc: &Doc, painter: &mut Painter, pages: &[Id], kind: Kind, step: &mut dyn FnMut(usize) -> bool) -> Result<Vec<u8>, String> {
    let taste = Taste { pictures: matches!(kind, Kind::Word | Kind::Html), open_tables: true };
    let b = Book::read(doc, painter, pages, &taste, false, kind == Kind::Word, step).ok_or("Stopped.")?;
    if b.blocks().next().is_none() {
        return Err("There are no words in it.".into());
    }
    Ok(match kind {
        Kind::Text => export::text(&b).into_bytes(),
        Kind::Markdown => export::markdown(&b, "").0.into_bytes(),
        Kind::Html => export::html(&b, "").into_bytes(),
        Kind::Word => export::word(&b),
        Kind::Excel => export::workbook(&b, if b.tables() == 0 { Sheets::All } else { Sheets::Tables }),
    })
}
