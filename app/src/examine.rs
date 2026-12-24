//! Looking for hidden things, and whether everyone can read a document.

use crate::app::App;
use crate::command::Cmd;
use crate::dialogs::{Dialog, Say, buttons, show_pages};
use crate::files::stem;
use crate::kit;
use crate::service::{After, nothing};
use crate::tab::Touch;
use egui::{Rect, Sense, Stroke, StrokeKind, Ui, vec2};
use papermoth_core::access::{self, Check, Fix, How, Values};
use papermoth_core::outline::{Dest, Outline, Target, View};
use papermoth_core::redact::{Hidden, examine, sanitize};

/// Look through the document, then show what was found.
pub fn ask(app: &mut App) {
    app.finish_work();
    let Some((t, s)) = app.both() else { return };
    let (id, doc) = (t.id, t.doc.clone());
    s.service.task("Looking for hidden things", doc.page_count(), move |painter, prog| {
        let v = examine(&doc, painter, &mut |_| {
            prog.step();
            !prog.stopped()
        });
        if prog.stopped() {
            return nothing();
        }
        Some(Box::new(move |app: &mut App| {
            if v.is_empty() {
                app.show_dialog(Say::new("Nothing Hidden", "Papermoth found no names, earlier versions, scripts, hidden text or other details in this document."));
            } else {
                let on = v.iter().map(|x| x.0.usual()).collect();
                app.show_dialog(Found { id, v, on });
            }
        }) as After)
    });
}

struct Found {
    id: u64,
    v: Vec<(Hidden, usize, String)>,
    on: Vec<bool>,
}

impl Dialog for Found {
    fn title(&self) -> String {
        "Examine and Clean Document".into()
    }
    fn width(&self) -> f32 {
        520.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.label("This was found. What is ticked will be taken out of the file, not just hidden.");
        ui.add_space(6.);
        const H: f32 = 41.;
        let h = (self.v.len() as f32 * H + 12.).clamp(100., 344.);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        ui.painter().rect(area, 0., app.s.look.field, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(4.)));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut inner, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            for ((what, n, text), on) in self.v.iter().zip(&mut self.on) {
                let t = if *n > 1 && !matches!(what, Hidden::Info) { format!("{} ({n})", what.title()) } else { what.title().to_string() };
                let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::hover());
                let line = Rect::from_min_size(q.min + vec2(4., 2.), vec2(q.width() - 8., 21.));
                ui.new_child(egui::UiBuilder::new().id_salt(what.title()).max_rect(line).layout(egui::Layout::left_to_right(egui::Align::Center))).checkbox(on, t);
                app.s.say_at(ui.painter(), q.min + vec2(24., 21.), text, false, 11.5, q.width() - 32., app.s.look.weak);
                if text.chars().count() > 70 {
                    kit::tip(r, &app.s, text);
                }
            }
        });
        ui.add_space(4.);
        ui.weak("Save the document afterwards, so that the file changes too. The words and pictures you see stay as they are.");
        match buttons(ui, &["Take Out", "Cancel"], self.on.contains(&true)) {
            Some(0) => {
                self.clean(app);
                true
            }
            x => x.is_some(),
        }
    }
}

impl Found {
    fn clean(&self, app: &mut App) {
        let Some(i) = app.tabs.iter().position(|t| t.id == self.id) else { return };
        let (id, doc, rev) = (self.id, app.tabs[i].doc.clone(), app.tabs[i].doc.rev());
        let v: Vec<Hidden> = self.v.iter().zip(&self.on).filter(|x| *x.1).map(|x| x.0.0).collect();
        app.s.service.task("Taking out what is hidden", doc.page_count(), move |painter, prog| {
            let mut d = doc.clone();
            sanitize(&mut d, painter, &v, &mut |_| {
                prog.step();
                !prog.stopped()
            });
            if prog.stopped() {
                return nothing();
            }
            let n = v.len();
            Some(Box::new(move |app: &mut App| {
                let Some(i) = app.tabs.iter().position(|t| t.id == id) else { return };
                let (t, s) = (&mut app.tabs[i], &mut app.s);
                if t.doc.rev() != rev {
                    return s.say("The document was changed in the meantime, so nothing was taken out. Please try again.", true);
                }
                t.change("Take Out Hidden Details", Touch::All, |x| *x = d);
                t.relayer();
                s.say(&format!("Took out {n} kind{} of hidden details. Save the document to keep it that way.", if n == 1 { "" } else { "s" }), false);
            }) as After)
        });
    }
}

// ---- Can everyone read it? ---------------------------------------------------------------

pub fn access(app: &mut App) {
    app.finish_work();
    let Some((t, s)) = app.both() else { return };
    let (id, doc) = (t.id, t.doc.clone());
    let title = stem(&t.name);
    s.service.task("Checking", doc.page_count(), move |painter, prog| {
        let v = access::check(&doc, painter, &mut |_| {
            prog.step();
            !prog.stopped()
        });
        if prog.stopped() {
            return nothing();
        }
        let title = title.clone();
        Some(Box::new(move |app: &mut App| {
            let lang = LANGS.iter().position(|l| l.0 == "en-GB").unwrap_or(0);
            app.show_dialog(Access { id, v, title, lang });
        }) as After)
    });
}

const LANGS: [(&str, &str); 24] = [
    ("ar", "Arabic"), ("zh", "Chinese"), ("cs", "Czech"), ("da", "Danish"), ("nl", "Dutch"), ("en-GB", "English (UK)"), ("en-US", "English (US)"),
    ("fi", "Finnish"), ("fr", "French"), ("de", "German"), ("el", "Greek"), ("he", "Hebrew"), ("hi", "Hindi"), ("it", "Italian"), ("ja", "Japanese"),
    ("ko", "Korean"), ("nb", "Norwegian"), ("fa", "Persian"), ("pl", "Polish"), ("pt", "Portuguese"), ("ru", "Russian"), ("es", "Spanish"), ("tr", "Turkish"), ("ur", "Urdu"),
];

struct Access {
    id: u64,
    v: Vec<Check>,
    title: String,
    lang: usize,
}

impl Dialog for Access {
    fn title(&self) -> String {
        "Accessibility Check".into()
    }
    fn width(&self) -> f32 {
        600.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let bad = self.v.iter().filter(|c| c.how == How::Bad).count();
        let look = self.v.iter().filter(|c| c.how == How::Look).count();
        let t = match (bad, look) {
            (0, 0) => "People who use a screen reader or the keyboard can read this document.".to_string(),
            (0, n) => format!("Nothing is wrong. {n} thing{} should be looked at by a person.", if n == 1 { "" } else { "s" }),
            (b, _) => format!("{b} thing{} make this document hard to read with a screen reader or the keyboard.", if b == 1 { "" } else { "s" }),
        };
        ui.label(t);
        ui.add_space(6.);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 356.), Sense::hover());
        ui.painter().rect(area, 0., app.s.look.field, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(6.)));
        let mut go = None;
        let mut page = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut inner, |ui| {
            for c in &self.v {
                ui.horizontal_top(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(20., 20.), Sense::hover());
                    let (icon, a) = match c.how {
                        How::Good => ("ok", 1.),
                        How::Bad => ("cross", 1.),
                        How::Look => ("help", 1.),
                        How::None => ("ok", 0.3),
                    };
                    app.s.icons.paint(ui.painter(), icon, r, a);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - 8.);
                        ui.label(egui::RichText::new(c.title).font(kit::strong(12.5)));
                        if !c.text.is_empty() {
                            ui.weak(&c.text);
                        }
                        // Nothing to go to and nothing to mend: no empty line either.
                        if c.pages.is_empty() && c.fix.is_none() {
                            ui.add_space(6.);
                            return;
                        }
                        ui.horizontal_wrapped(|ui| {
                            if let Some(p) = c.pages.first() {
                                let l = show_pages(&c.pages);
                                let l = if l.len() > 40 { format!("{} pages", c.pages.len()) } else { format!("Page {l}") };
                                if ui.link(l).clicked() {
                                    page = Some(*p);
                                }
                            }
                            if let Some(f) = c.fix {
                                if f == Fix::Title {
                                    ui.add(egui::TextEdit::singleline(&mut self.title).desired_width(230.)).accessible_name("Title of the document");
                                }
                                if f == Fix::Language {
                                    kit::combo("lang").width(150.).selected_text(LANGS[self.lang].1).show_ui(ui, |ui| {
                                        for (i, l) in LANGS.iter().enumerate() {
                                            ui.selectable_value(&mut self.lang, i, l.1);
                                        }
                                    }).response.accessible_name("Language");
                                }
                                let n = match f {
                                    Fix::Title => "Set the Title",
                                    Fix::Language => "Set the Language",
                                    Fix::Hints => "Make Hints from the Names",
                                    Fix::Order => "Set the Order",
                                    Fix::Ocr => "Recognize Text…",
                                    Fix::Bookmarks => "Make Bookmarks from Headings",
                                };
                                if ui.button(n).clicked() {
                                    go = Some(f);
                                }
                            }
                        });
                        ui.add_space(5.);
                    });
                });
            }
        });
        if let Some(p) = page
            && let Some(t) = app.tab()
        {
            t.view().go_page(p, true);
        }
        match go {
            Some(Fix::Ocr) => {
                app.s.cmds.push(Cmd::Ocr);
                return true;
            }
            Some(Fix::Bookmarks) => {
                bookmarks(app);
                return true;
            }
            Some(f) => {
                let v = Values { title: self.title.trim().into(), lang: LANGS[self.lang].0.into() };
                if let Some(t) = app.tabs.iter_mut().find(|t| t.id == self.id) {
                    t.change("Make Easier to Read", Touch::All, |d| access::fix(d, f, &v));
                }
                for c in self.v.iter_mut().filter(|c| c.fix == Some(f)) {
                    c.how = How::Good;
                    c.fix = None;
                    c.pages.clear();
                    c.text = "Put right.".into();
                }
            }
            None => {}
        }
        buttons(ui, &["Close"], true).is_some()
    }
}

/// Bookmarks made from the headings on the pages.
pub fn bookmarks(app: &mut App) {
    app.finish_work();
    let Some((t, s)) = app.both() else { return };
    let (id, doc) = (t.id, t.doc.clone());
    s.service.task("Looking for headings", doc.page_count(), move |painter, prog| {
        let v = access::headings(&doc, painter, &mut |_| {
            prog.step();
            !prog.stopped()
        });
        if prog.stopped() {
            return nothing();
        }
        let ids = doc.page_ids();
        let sizes: Vec<f64> = v.iter().map(|h| doc.page_size(ids[h.0]).1).collect();
        let mut top: Vec<Outline> = vec![];
        for ((page, level, words, y), tall) in v.iter().zip(sizes) {
            let o = Outline {
                title: words.clone(),
                target: Some(Target::Page(Dest { page: ids[*page], view: View::At(None, Some(tall - y + 8.), None) })),
                ..Default::default()
            };
            // Under the last one of the level above.
            let mut at = &mut top;
            for _ in 0..*level {
                if at.is_empty() {
                    break;
                }
                let n = at.len() - 1;
                at = &mut at[n].kids;
            }
            at.push(o);
        }
        let n = v.len();
        Some(Box::new(move |app: &mut App| {
            let Some(i) = app.tabs.iter().position(|t| t.id == id) else { return };
            if n == 0 {
                return app.say("No headings were found: all words have about the same size.", true);
            }
            let t = &mut app.tabs[i];
            let mut v = t.outline().to_vec();
            v.extend(top);
            t.change("Make Bookmarks from Headings", Touch::None, |d| papermoth_core::outline::write(d, &v));
            t.panel = Some(crate::command::Panel::Bookmarks);
            app.say(&format!("Made {n} bookmark{} from headings.", if n == 1 { "" } else { "s" }), false);
        }) as After)
    });
}
