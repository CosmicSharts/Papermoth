//! Stamps: the ready-made ones, those made by the user, and pictures of signatures.

use crate::act::{Sel, made_by};
use crate::app::{App, Shared};
use crate::command::{Cmd, Tool};
use crate::dialogs::{self, Dialog};
use crate::kit;
use crate::prefs::MyStamp;
use crate::tab::Tab;
use egui::{Sense, Stroke, StrokeKind, Ui, vec2};
use papermoth_core::annots::{Annot, Kind, STAMPS, stamp_size};
use papermoth_core::{Doc, Id};
use std::hash::{Hash, Hasher};

/// Which stamp the tool will place.
#[derive(Clone, PartialEq, Debug)]
pub enum Which {
    Ready(usize),
    Mine(usize),
    Sign(usize),
}

impl Shared {
    pub fn stamp_ready(&self) -> bool {
        true
    }
    pub fn stamp_words(&self) -> String {
        match &self.stamp {
            Which::Ready(i) => STAMPS.get(*i).map_or(String::new(), |s| s.1.into()),
            Which::Mine(i) => self.prefs.stamps.get(*i).map_or(String::new(), |s| if s.file.is_empty() { s.words.clone() } else { s.name.clone() }),
            Which::Sign(i) => self.prefs.signs.get(*i).map_or(String::new(), |s| s.name.clone()),
        }
    }
    /// Size in points at which the stamp is placed by a click.
    pub fn stamp_size(&mut self) -> (f64, f64) {
        match self.stamp.clone() {
            Which::Ready(i) => STAMPS.get(i).map_or((120., 36.), |s| stamp_size(s.1, s.3)),
            Which::Mine(i) => match self.prefs.stamps.get(i).cloned() {
                Some(m) if m.file.is_empty() => stamp_size(&m.words, false),
                Some(m) => self.stamp_file(&m.file).map_or((150., 60.), |d| fit(d.page_size(d.page_ids()[0]), 170., 110.)),
                None => (120., 36.),
            },
            Which::Sign(i) => match self.prefs.signs.get(i).cloned() {
                Some(m) => self.stamp_file(&m.file).map_or((150., 50.), |d| {
                    fit(d.page_size(d.page_ids()[0]), if m.initials { 60. } else { 160. }, if m.initials { 40. } else { 54. })
                }),
                None => (150., 50.),
            },
        }
    }
    /// The one-page file that holds the picture of a stamp or signature.
    pub fn stamp_file(&mut self, name: &str) -> Option<Doc> {
        if let Some(d) = self.stamp_files.get(name) {
            return Some(d.clone());
        }
        let b = crate::platform::read_setting(name)?;
        let d = Doc::open(b, "").ok().filter(|d| d.page_count() > 0)?;
        self.stamp_files.insert(name.into(), d.clone());
        Some(d)
    }
}

fn fit((w, h): (f64, f64), mw: f64, mh: f64) -> (f64, f64) {
    let k = (mw / w.max(1.)).min(mh / h.max(1.));
    (w * k, h * k)
}

pub fn place(tab: &mut Tab, s: &mut Shared, page: Id, rect: kurbo::Rect, turn: f64) {
    let mut a = made_by(Tool::Stamp, s);
    a.kind = Kind::Stamp;
    a.rect = rect;
    a.turn = turn;
    a.color = None;
    a.width = 1.;
    let file = match s.stamp.clone() {
        Which::Ready(i) => {
            let Some(st) = STAMPS.get(i) else { return };
            a.icon = st.0.into();
            a.subject = "Stamp".into();
            if st.3 {
                a.contents = format!("By {}, {}", s.prefs.author, crate::popup::when(Some(papermoth_core::unix_time())).replace("Today, ", &today()));
            }
            None
        }
        Which::Mine(i) => {
            let Some(m) = s.prefs.stamps.get(i).cloned() else { return };
            a.icon = format!("Papermoth{}", m.name.replace(' ', ""));
            a.subject = if m.file.is_empty() { m.words.clone() } else { m.name.clone() };
            a.color = Some(m.color);
            (!m.file.is_empty()).then_some(m.file)
        }
        Which::Sign(i) => {
            let Some(m) = s.prefs.signs.get(i).cloned() else { return };
            a.icon = "PapermothSignature".into();
            a.subject = if m.initials { "Initials".into() } else { "Signature".into() };
            Some(m.file)
        }
    };
    let pic = file.and_then(|f| s.stamp_file(&f));
    let title = if matches!(s.stamp, Which::Sign(_)) { "Place Signature" } else { "Stamp" };
    let id = tab.change(title, page, |d| {
        let id = d.add_annot(page, &a);
        if let Some(p) = &pic {
            let form = d.import_page_form(p, p.page_ids()[0]);
            let form = if turn != 0. { d.turned_form(form, turn) } else { form };
            d.set_annot_form(id, form);
        }
        id
    });
    tab.sel = Sel::Notes { page, ids: vec![id] };
    s.tool_used();
}

/// Put a picture on a page as a comment that can be moved and resized.
pub fn place_picture(tab: &mut Tab, s: &mut Shared, page: Id, rect: kurbo::Rect, pic: &Doc, what: &str) {
    let mut a = made_by(Tool::Stamp, s);
    a.kind = Kind::Stamp;
    a.rect = rect;
    a.color = None;
    a.width = 1.;
    a.turn = (tab.doc.rotation(page) as f64).rem_euclid(360.);
    a.icon = "PapermothPicture".into();
    a.subject = what.into();
    let turn = a.turn;
    let id = tab.change(what, page, |d| {
        let id = d.add_annot(page, &a);
        let form = d.import_page_form(pic, pic.page_ids()[0]);
        let form = if turn != 0. { d.turned_form(form, turn) } else { form };
        d.set_annot_form(id, form);
        id
    });
    tab.sel = Sel::Notes { page, ids: vec![id] };
}

pub fn make(app: &mut App) {
    let list = app.s.prefs.stamps.clone();
    let at = list.len();
    let mut d = Make { list, at, files: vec![], tex: None, focus: false };
    d.add("");
    app.show_dialog(d);
}

/// The stamps of the user: making, changing and throwing them away.
struct Make {
    list: Vec<MyStamp>,
    at: usize,
    /// Pictures chosen here, not yet kept.
    files: Vec<(String, Doc)>,
    tex: Option<(u64, egui::TextureHandle, egui::Vec2)>,
    focus: bool,
}

impl Make {
    fn add(&mut self, file: &str) {
        self.list.push(MyStamp { color: [0.72, 0.1, 0.1], file: file.into(), ..Default::default() });
        self.at = self.list.len() - 1;
        self.focus = false;
    }
    /// The stamp as it will look, on a page of its own.
    fn face(&self, app: &mut App, m: &MyStamp) -> Option<Doc> {
        if !m.file.is_empty() {
            return self.files.iter().find(|f| f.0 == m.file).map(|f| f.1.clone()).or_else(|| app.s.stamp_file(&m.file));
        }
        let words = if m.words.trim().is_empty() { "YOUR WORDS" } else { m.words.trim() };
        let (w, h) = stamp_size(words, false);
        let mut d = Doc::blank();
        let p = d.insert_blank(0, w + 4., h + 4.);
        let r = kurbo::Rect::new(2., 2., w + 2., h + 2.);
        d.add_annot(p, &Annot { kind: Kind::Stamp, rect: r, icon: "PapermothMine".into(), subject: words.into(), color: Some(m.color), ..Annot::default() });
        Some(d)
    }
}

impl Dialog for Make {
    fn title(&self) -> String {
        "My Stamps".into()
    }
    fn width(&self) -> f32 {
        560.
    }
    fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        if let Some((name, d)) = app.s.picked_doc.take() {
            let key = format!("stamp-{:016x}.pdf", u64::from_le_bytes(papermoth_core::crypt::random::<8>()));
            let d = d.extract(&d.page_ids()[..1]);
            self.files.push((key.clone(), d));
            // An empty new one is used first.
            if self.list.get(self.at).is_some_and(|m| m.words.trim().is_empty() && m.file.is_empty() || !m.file.is_empty() && m.name.is_empty()) {
                self.list[self.at].file = key;
            } else {
                self.add(&key);
            }
            self.list[self.at].name = crate::files::stem(&name);
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(180.);
                let (area, _) = ui.allocate_exact_size(vec2(180., 210.), Sense::hover());
                ui.painter().rect(area, 0., app.s.look.field, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
                let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.)));
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut inner, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.;
                    for (i, m) in self.list.iter().enumerate() {
                        let (q, r) = ui.allocate_exact_size(vec2(ui.available_width(), 23.), Sense::click());
                        let t = title(m);
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == self.at, &t));
                        if i == self.at {
                            ui.painter().rect_filled(q, 0., app.s.look.pick);
                        } else if r.hovered() {
                            ui.painter().rect_filled(q, 0., app.s.look.hot.0);
                        }
                        app.s.piece(ui.painter(), &t, false, 12.5, q.width() - 14., app.s.look.text).middle(ui.painter(), q.min.x + 8., q.center().y);
                        if r.clicked() {
                            self.at = i;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("New").clicked() {
                        self.add("");
                    }
                    if ui.add_enabled(self.at < self.list.len(), egui::Button::new("Delete")).clicked() {
                        self.list.remove(self.at);
                        self.at = self.at.min(self.list.len().saturating_sub(1));
                    }
                });
            });
            ui.add_space(10.);
            ui.vertical(|ui| {
                ui.set_width(330.);
                let Some(mut m) = self.list.get(self.at).cloned() else {
                    ui.weak("You have no stamps of your own yet. Press New to make one.");
                    return;
                };
                let mut pic = !m.file.is_empty();
                ui.horizontal(|ui| {
                    if ui.radio(!pic, "Words").clicked() {
                        pic = false;
                        m.file.clear();
                    }
                    if ui.radio(pic, "Picture or PDF page").clicked() && !pic || pic && ui.button("Choose…").clicked() {
                        crate::marks::pick(app);
                    }
                });
                ui.add_space(4.);
                if pic {
                    kit::entry(ui, 60., "Name", &mut m.name);
                } else {
                    let r = kit::entry(ui, 60., "Words", &mut m.words);
                    dialogs::first(ui, &r, &mut self.focus);
                    kit::row(ui, 60., "Color", |ui| {
                        let mut c = Some(m.color);
                        if kit::color_button(ui, &app.s, &mut c, false, "Color of the stamp") {
                            m.color = c.unwrap_or(m.color);
                        }
                    });
                }
                self.list[self.at] = m.clone();
                ui.add_space(8.);
                let (area, _) = ui.allocate_exact_size(vec2(330., 112.), Sense::hover());
                let mut h = rustc_hash::FxHasher::default();
                format!("{m:?}").hash(&mut h);
                let h = h.finish();
                if self.tex.as_ref().is_none_or(|t| t.0 != h)
                    && let Some(d) = self.face(app, &m)
                {
                    let id = d.page_ids()[0];
                    let (w, t) = d.page_size(id);
                    let k = (300. / w).min(90. / t).min(2.5);
                    let g = app.s.service.painter.whole(&d, id, k * app.s.ctx.pixels_per_point() as f64, &papermoth_core::render::Paint { paper: false, ..Default::default() });
                    let t2 = app.s.ctx.load_texture("stamp", crate::service::image(g, false), egui::TextureOptions::LINEAR);
                    self.tex = Some((h, t2, vec2((w * k) as f32, (t * k) as f32)));
                }
                ui.painter().rect(area, 0., egui::Color32::WHITE, Stroke::new(1., app.s.look.edge), StrokeKind::Inside);
                if let Some((_, t, z)) = &self.tex {
                    ui.painter().image(t.id(), egui::Rect::from_center_size(area.center(), *z), egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)), egui::Color32::WHITE);
                }
            });
        });
        match dialogs::buttons(ui, &["OK", "Cancel"], true) {
            Some(0) => {
                let now = self.list.get(self.at).cloned();
                self.list.retain(|m| !m.words.trim().is_empty() || !m.file.is_empty());
                for (key, d) in &self.files {
                    if self.list.iter().any(|m| m.file == *key) {
                        crate::platform::write_setting(key, &d.to_bytes(&Default::default()));
                    }
                }
                for m in &mut self.list {
                    m.words = m.words.trim().to_string();
                    if m.name.trim().is_empty() || m.file.is_empty() {
                        m.name = title(m);
                    }
                }
                let new = self.list != app.s.prefs.stamps;
                app.s.prefs.stamps = std::mem::take(&mut self.list);
                app.s.stamp_files.clear();
                // The one just made is at hand at once.
                if new
                    && let Some(i) = now.and_then(|n| app.s.prefs.stamps.iter().position(|m| m.words == n.words.trim() && m.file == n.file))
                    && app.tab().is_some()
                {
                    app.s.stamp = Which::Mine(i);
                    app.s.cmds.push(Cmd::MyStamp(i as u8));
                }
                true
            }
            Some(_) => true,
            None => false,
        }
    }
}

fn title(m: &MyStamp) -> String {
    match (m.file.is_empty(), m.words.trim()) {
        (true, "") => "New stamp".into(),
        (true, w) => w.into(),
        _ if m.name.trim().is_empty() => "Picture".into(),
        _ => m.name.trim().into(),
    }
}

fn today() -> String {
    let z = papermoth_core::ZONE.load(std::sync::atomic::Ordering::Relaxed) as i64 * 60;
    let (y, m, d, ..) = papermoth_core::civil(papermoth_core::unix_time() + z);
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{d} {} {y}, ", M[(m as usize - 1).min(11)])
}
