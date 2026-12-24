//! The same work done to many files.

use crate::app::App;
use crate::dialogs::{Dialog, Say, buttons, problem};
use crate::files::{Opened, plain_error, read, stem, write_doc};
use crate::kit;
use crate::platform::{self, Ask, Picked};
use egui::{Sense, Stroke, StrokeKind, Ui, vec2};
use papermoth_core::redact::Hidden;
use papermoth_core::render::Painter;
use papermoth_core::write::{SaveOptions, Security};
use papermoth_core::{Doc, Id};
use std::path::PathBuf;

/// A list of files to work on.
#[derive(Default)]
pub struct Files {
    pub list: Vec<Picked>,
    at: usize,
}
impl Files {
    pub fn show(&mut self, ui: &mut Ui, app: &mut App, height: f32) {
        app.s.wants_files = true;
        for f in std::mem::take(&mut app.s.picked) {
            // The same file twice would write the same result twice.
            if f.path.is_none() || !self.list.iter().any(|g| g.path == f.path) {
                self.list.push(f);
            }
        }
        ui.horizontal(|ui| {
            if ui.button("Add Files…").clicked() {
                let a = Ask::new("Add Files", &[platform::READABLE]).within(&app.s.prefs.last_folder.clone());
                platform::ask_open(app, a, true, |app, v| app.s.picked.extend(v));
            }
            if !cfg!(target_arch = "wasm32") && ui.button("Add a Folder…").on_hover_text("All PDF files in it, and in the folders inside it").clicked() {
                let a = Ask::new("Add a Folder", &[]).within(&app.s.prefs.last_folder.clone());
                platform::ask_folder(app, a, |app, dir| {
                    let v = inside(&dir);
                    if v.is_empty() {
                        app.say("There are no PDF files in this folder.", true);
                    }
                    app.s.picked.extend(v);
                });
            }
            let n = self.list.len();
            let i = self.at.min(n.saturating_sub(1));
            if ui.add_enabled(n > 0, egui::Button::new("Remove")).clicked() {
                self.list.remove(i);
            }
            if ui.add_enabled(n > 1 && i > 0, egui::Button::new("Up")).clicked() {
                self.list.swap(i, i - 1);
                self.at = i - 1;
            }
            if ui.add_enabled(n > 1 && i + 1 < n, egui::Button::new("Down")).clicked() {
                self.list.swap(i, i + 1);
                self.at = i + 1;
            }
            if n > 0 {
                ui.weak(if n == 1 { "1 file".into() } else { format!("{n} files") });
            }
        });
        ui.add_space(4.);
        let look = &app.s.look;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().rect(area, 0., look.field, Stroke::new(1., look.edge), StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
        if self.list.is_empty() {
            inner.add_space(height / 2. - 12.);
            inner.vertical_centered(|ui| ui.weak("Add files, or drop them here."));
            return;
        }
        let h = 21.;
        crate::kit::rows(&mut inner, egui::ScrollArea::vertical().id_salt("files").auto_shrink([false, false]), h, self.list.len(), |ui, rows| {
            ui.spacing_mut().item_spacing.y = 0.;
            for i in rows {
                let f = &self.list[i];
                let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                kit::told(&r, egui::Role::Button, &f.name, i == self.at);
                let p = ui.painter();
                if i == self.at {
                    p.rect_filled(q, 0., look.pick);
                } else if r.hovered() {
                    p.rect_filled(q, 0., look.hot.0);
                }
                app.s.piece(p, &f.name, false, 12.5, q.width() - 14., look.text).middle(p, q.min.x + 8., q.center().y);
                if let Some(d) = &f.path {
                    kit::tip(r.clone(), &app.s, &d.display().to_string());
                }
                if r.clicked() {
                    self.at = i;
                }
            }
        });
    }
}

/// All PDF files under a folder, in the order of their names.
fn inside(dir: &std::path::Path) -> Vec<Picked> {
    let mut out = vec![];
    let mut todo = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = todo.pop() {
        let Ok(list) = std::fs::read_dir(&d) else { continue };
        for e in list.flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if name.starts_with('.') {
                continue;
            }
            // Links are not followed, so that circles do no harm.
            match e.file_type() {
                Ok(t) if t.is_dir() && depth < 12 => todo.push((p, depth + 1)),
                Ok(t) if t.is_file() && name.to_lowercase().ends_with(".pdf") => out.push(Picked::file(p)),
                _ => {}
            }
        }
        if out.len() > 20_000 {
            break;
        }
    }
    out.sort_by(|a, b| crate::combine::natural(&a.path.as_ref().map_or(String::new(), |p| p.display().to_string()), &b.path.as_ref().map_or(String::new(), |p| p.display().to_string())));
    out
}

/// Told the name of the file as well.
type Work = Box<dyn FnMut(&mut Doc, &mut Painter, &str) -> Result<(), String> + Send>;

/// Do something to each file and save the results into a folder. Originals are never written to.
pub fn run(app: &mut App, title: &str, files: Vec<Picked>, dir: PathBuf, suffix: String, mut what: impl FnMut(&mut Doc, &mut Painter) -> Result<(), String> + Send + 'static) {
    run_with(app, title, files, dir, suffix, String::new(), SaveOptions { rewrite: true, ..Default::default() }, Box::new(move |d, p, _| what(d, p)), None);
}

type Extra = Box<dyn FnMut(&Doc, &mut Painter, &std::path::Path) -> Result<(), String> + Send>;

#[allow(clippy::too_many_arguments)]
fn run_with(app: &mut App, title: &str, files: Vec<Picked>, dir: PathBuf, suffix: String, password: String, o: SaveOptions, mut what: Work, extra: Option<(Extra, &'static str)>) {
    let n = files.len();
    let (mut extra, ending) = extra.map_or((None, "pdf"), |(x, e)| (Some(x), e));
    let (mut k, mut good) = (0, 0);
    let mut bad: Vec<String> = vec![];
    app.s.prefs.last_folder = dir.clone();
    app.s.service.task(title, n, move |painter, prog| {
        if k < n && !prog.stopped() {
            let f = &files[k];
            k += 1;
            if let Ok(mut t) = prog.title.lock() {
                *t = f.name.clone();
            }
            let mut one = || -> Result<(), String> {
                let mut d = match read(f, "") {
                    Opened::Doc(d, _) | Opened::Made(d) => *d,
                    Opened::Password(b) => Doc::open(b, &password).map_err(|_| "It is protected with another password.".to_string())?,
                    Opened::Bad(e) => return Err(e),
                };
                what(&mut d, painter, &stem(&f.name))?;
                let mut p = dir.join(format!("{}{suffix}.{ending}", stem(&f.name)));
                let mut i = 2;
                while p.exists() {
                    p = dir.join(format!("{}{suffix} ({i}).{ending}", stem(&f.name)));
                    i += 1;
                }
                match &mut extra {
                    Some(x) => x(&d, painter, &p),
                    None => write_doc(&d, &p, &o).map(|_| ()).map_err(|e| plain_error(&e, &f.name)),
                }
            };
            // One broken file must not stop the others.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut one)) {
                Ok(Ok(())) => good += 1,
                Ok(Err(e)) => bad.push(format!("{}: {e}", f.name)),
                Err(_) => bad.push(format!("{}: this file could not be read.", f.name)),
            }
            prog.step();
            return None;
        }
        let stopped = prog.stopped() && k < n;
        let (dir, bad) = (dir.clone(), std::mem::take(&mut bad));
        Some(Box::new(move |app: &mut App| {
            let mut t = if stopped { format!("Stopped. {good} of {n} files were saved.") } else { format!("Saved {good} file{}.", if good == 1 { "" } else { "s" }) };
            if bad.is_empty() {
                app.say(&t, stopped);
                platform::open_with_system(&dir);
            } else {
                let more = bad.len().saturating_sub(12);
                t = format!("{t}\n\nThese could not be done:\n{}", bad[..bad.len().min(12)].join("\n"));
                if more > 0 {
                    t += &format!("\nand {more} more.");
                }
                app.show_dialog(Say::new("Finished", &t));
            }
        }))
    });
}

// ---- The dialog --------------------------------------------------------------------------

/// What can be done to each file. Steps run in this order.
#[derive(Clone, Default)]
struct Steps {
    turn: Option<i32>,
    blank: bool,
    flat: bool,
    clean: bool,
    small: bool,
    ocr: bool,
    lock: bool,
    unlock: bool,
    title: bool,
}

struct Many {
    files: Files,
    s: Steps,
    /// Password that opens the files, and the one to set.
    old: String,
    new: String,
    /// Which of `KINDS`.
    save: usize,
    why: String,
}

pub fn ask(app: &mut App) {
    app.show_dialog(Many { files: Files::default(), s: Steps::default(), old: String::new(), new: String::new(), save: 0, why: String::new() });
}

use crate::export::Kind;
const KINDS: [(&str, &str, Kind); 6] = [
    ("PDF", "pdf", Kind::Text),
    ("Word document", "docx", Kind::Word),
    ("Excel workbook", "xlsx", Kind::Excel),
    ("Web page", "html", Kind::Html),
    ("Plain text", "txt", Kind::Text),
    ("Markdown", "md", Kind::Markdown),
];

impl Dialog for Many {
    fn title(&self) -> String {
        "Batch Processing".into()
    }
    fn width(&self) -> f32 {
        620.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        self.files.show(ui, app, 170.);
        kit::heading(ui, &app.s, "Do this to each file");
        let s = &mut self.s;
        egui::Grid::new("steps").num_columns(2).spacing(vec2(24., 5.)).show(ui, |ui| {
            ui.checkbox(&mut s.small, "Reduce the file size");
            ui.horizontal(|ui| {
                let mut on = s.turn.is_some();
                if ui.checkbox(&mut on, "Rotate pages").changed() {
                    s.turn = on.then_some(90);
                }
                if let Some(t) = &mut s.turn {
                    for (n, v) in [("Right", 90), ("Left", -90), ("Upside down", 180)] {
                        ui.radio_value(t, v, n);
                    }
                }
            });
            ui.end_row();
            ui.checkbox(&mut s.ocr, "Make scanned pages searchable");
            ui.checkbox(&mut s.blank, "Take out empty pages");
            ui.end_row();
            ui.checkbox(&mut s.clean, "Take out hidden details").on_hover_text("Author, dates, earlier versions, hidden text, scripts and the like");
            ui.checkbox(&mut s.flat, "Flatten forms and comments");
            ui.end_row();
            ui.checkbox(&mut s.title, "Set the title to the file name");
            ui.checkbox(&mut s.unlock, "Remove the password");
            ui.end_row();
            ui.horizontal(|ui| {
                ui.checkbox(&mut s.lock, "Set a password");
                if s.lock {
                    ui.add(egui::TextEdit::singleline(&mut self.new).password(true).desired_width(130.)).accessible_name("New password");
                }
            });
            ui.end_row();
        });
        ui.add_space(4.);
        ui.horizontal(|ui| {
            ui.label("Save as");
            kit::combo("kind").selected_text(KINDS[self.save].0).width(130.).show_ui(ui, |ui| {
                for (i, k) in KINDS.iter().enumerate() {
                    ui.selectable_value(&mut self.save, i, k.0);
                }
            }).response.accessible_name("Save as");
            ui.add_space(12.);
            ui.label("Password of protected files");
            ui.add(egui::TextEdit::singleline(&mut self.old).password(true).hint_text("if any").desired_width(120.)).accessible_name("Password of protected files");
        });
        ui.weak("Results go into a folder you choose. The files themselves are never changed.");
        problem(ui, &self.why);
        if self.s.lock && self.new.is_empty() {
            self.why = "Type the password to set.".into();
        } else {
            self.why.clear();
        }
        match buttons(ui, &["Choose Folder and Start…", "Cancel"], !self.files.list.is_empty() && !(self.s.lock && self.new.is_empty())) {
            Some(0) => {
                self.go(app);
                true
            }
            x => x.is_some(),
        }
    }
}

impl Many {
    fn go(&mut self, app: &mut App) {
        let files = std::mem::take(&mut self.files.list);
        let s = self.s.clone();
        let (old, new, save) = (self.old.clone(), self.new.clone(), self.save);
        let a = Ask::new("Folder for the Results", &[]).within(&app.s.prefs.last_folder.clone());
        platform::ask_folder(app, a, move |app, dir| {
            let security = if s.lock {
                Security::Lock(papermoth_core::crypt::NewLock { open: new.clone(), owner: new, allowed: Default::default(), strong: true })
            } else if s.unlock {
                Security::Remove
            } else {
                Security::Keep
            };
            let o = SaveOptions { rewrite: true, security, loose: false };
            let work: Work = Box::new(move |d, painter, name| steps(d, painter, &s, name));
            let extra = (save > 0).then(|| {
                let x: Extra = Box::new(move |d: &Doc, painter: &mut Painter, p: &std::path::Path| {
                    let all: Vec<Id> = d.page_ids().to_vec();
                    let b = crate::export::make(d, painter, &all, KINDS[save].2, &mut |_| true)?;
                    platform::write_file(p, &b).map_err(|e| plain_error(&e, "The result"))
                });
                (x, KINDS[save].1)
            });
            run_with(app, "Batch", files, dir, String::new(), old, o, work, extra);
        });
    }
}

fn steps(d: &mut Doc, painter: &mut Painter, s: &Steps, name: &str) -> Result<(), String> {
    if s.blank {
        let v: Vec<Id> = d.page_ids().iter().copied().filter(|p| is_blank(d, painter, *p)).collect();
        if v.len() < d.page_count() && !v.is_empty() {
            d.delete_pages(&v);
        }
    }
    let all: Vec<Id> = d.page_ids().to_vec();
    if let Some(t) = s.turn {
        all.iter().for_each(|p| d.rotate_page(*p, t));
    }
    if s.ocr {
        crate::ocr::whole(d, painter)?;
    }
    if s.flat {
        d.draw_missing_fields();
        use papermoth_core::annots::Kind;
        for p in &all {
            d.flatten(*p, &|a| a.kind != Kind::Link && a.kind != Kind::Redact);
        }
    }
    if s.clean {
        let v: Vec<Hidden> = Hidden::ALL.into_iter().filter(|h| h.usual() && *h != Hidden::Attachments).collect();
        papermoth_core::redact::sanitize(d, painter, &v, &mut |_| true);
    }
    if s.small {
        papermoth_core::optimize::optimize(d, painter, &papermoth_core::optimize::Options::usual(), &mut |_| true);
    }
    if s.title {
        let mut i = d.info();
        i.title = name.to_string();
        d.set_info(&i);
    }
    Ok(())
}

/// A page with nothing on it that can be seen, such as the empty back of a scanned sheet.
pub fn is_blank(d: &Doc, painter: &mut Painter, page: Id) -> bool {
    let (w, h) = d.page_size(page);
    let k = (300. / w.max(h)).min(1.);
    let t = painter.whole(d, page, k, &papermoth_core::render::Paint::default());
    if t.w < 10 || t.h < 10 {
        return false;
    }
    // The very edge of a scan is often dark.
    let (mx, my) = (t.w / 25, t.h / 25);
    let (mut dark, mut n) = (0usize, 0usize);
    for y in my..t.h - my {
        for x in mx..t.w - mx {
            let c = &t.rgba[(y * t.w + x) * 4..][..3];
            n += 1;
            dark += (c.iter().any(|c| *c < 200)) as usize;
        }
    }
    dark * 2000 < n
}
