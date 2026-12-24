//! The line above the pages that says what is special about a document: changed elsewhere, signed, a form,
//! or marks not yet applied.

use crate::app::App;
use crate::command::{Cmd, Panel};
use crate::kit;
use crate::platform;
use crate::theme::{hline, shade};
use egui::{Align, Color32, Layout, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use papermoth_core::forms::{FieldKind, flag};

pub const HEIGHT: f32 = 28.;

pub struct Notice {
    key: &'static str,
    icon: &'static str,
    text: String,
    button: Option<(&'static str, Cmd)>,
    tint: u8,
}

/// What to say about the document in front, the most important thing first.
pub fn find(app: &mut App) -> Option<Notice> {
    let t = app.tabs.get_mut(app.now)?;
    let rev = t.doc.rev();
    if t.outside && !t.hushed.contains("outside") {
        let text = if t.is_dirty() { "Another program has changed this file. Your own changes are only here." } else { "Another program has changed this file. This is how it was before." };
        return Some(Notice { key: "outside", icon: "warn", text: text.into(), button: Some(("Show New Version", Cmd::Revert)), tint: 1 });
    }
    if !t.signs.list.is_empty() && !t.hushed.contains("signed") {
        let (icon, text) = crate::signing::summary(&t.signs.list, t.is_dirty());
        let tint = match icon {
            "cross" => 2,
            "warn" => 1,
            _ => 0,
        };
        return Some(Notice { key: "signed", icon, text, button: Some(("Signature Panel", Cmd::Panel(Panel::Signatures))), tint });
    }
    // Marks for redaction hide nothing yet, and that is easy to forget.
    let about = |s: Option<&crate::tab::Step>| s.is_some_and(|s| s.name.contains("edact"));
    if t.marks.0 == 0 || t.marks.0 != rev && (t.marks.1 > 0 || about(t.undo.last()) || about(t.redo.last())) {
        t.marks.0 = rev;
        let (id, doc) = (t.id, t.doc.clone());
        let send = app.s.service.sender();
        platform::spawn(move || {
            let n = doc.page_ids().iter().map(|p| papermoth_core::redact::marked(&doc, *p).len()).sum();
            send(Box::new(move |app: &mut App| {
                if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                    t.marks.1 = n;
                }
            }));
        });
    }
    let t = app.tabs.get_mut(app.now)?;
    if t.marks.1 > 0 && !t.hushed.contains("marks") {
        let text = if t.marks.1 == 1 { "One place is marked for redaction. What is under it can still be read." } else { "Places are marked for redaction. What is under them can still be read." };
        return Some(Notice { key: "marks", icon: "redact", text: text.into(), button: Some(("Apply Redactions", Cmd::ApplyRedactions)), tint: 1 });
    }
    let form = t.form();
    if form.xfa_only {
        return (!t.hushed.contains("xfa")).then(|| Notice {
            key: "xfa",
            icon: "warn",
            text: "This is an Adobe XFA form, which only Adobe's own programs can show in full and fill in. Ask the sender for an ordinary PDF of it.".into(),
            button: None,
            tint: 1,
        });
    }
    if form.fields.is_empty() {
        return scan(app);
    }
    if t.hushed.contains("form") {
        return None;
    }
    let ok = crate::state::allowed(t);
    if !(ok.fill || ok.change) || !form.fields.iter().any(|f| !matches!(f.kind, FieldKind::Sign | FieldKind::Button) && !f.is(flag::READ_ONLY)) {
        return None;
    }
    Some(Notice {
        key: "form",
        icon: "forms",
        text: "This is a form. Click a field and type; Tab goes to the next one.".into(),
        button: Some(("Highlight Fields", Cmd::HighlightFields)),
        tint: 3,
    })
}

/// Pages that are only pictures cannot be searched, which surprises people.
fn scan(app: &mut App) -> Option<Notice> {
    let t = app.tabs.get_mut(app.now)?;
    if t.scan.is_none() {
        t.scan = Some(false);
        let (id, doc) = (t.id, t.doc.clone());
        let send = app.s.service.sender();
        platform::spawn(move || {
            if is_scan(&doc) {
                send(Box::new(move |app: &mut App| {
                    if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                        t.scan = Some(true);
                    }
                    // Most people press the button next to it.
                    let h = crate::ocr::how();
                    if !h.used {
                        crate::ocr::warm_up(&h.langs);
                    }
                }));
            }
        });
    }
    let t = app.tabs.get(app.now)?;
    (t.scan == Some(true) && !t.hushed.contains("scan") && crate::state::allowed(t).change).then(|| Notice {
        key: "scan",
        icon: "ocr",
        text: "This document is a scan. Its words cannot be searched or copied yet.".into(),
        button: Some(("Recognize Text", Cmd::Ocr)),
        tint: 3,
    })
}

/// A look at a few pages: no words, and a picture that fills the page.
fn is_scan(doc: &papermoth_core::Doc) -> bool {
    let ids = doc.page_ids();
    let n = ids.len();
    let mut at: Vec<usize> = (0..5).map(|k| k * n.saturating_sub(1) / 4).collect();
    at.dedup();
    let mut painter = papermoth_core::render::Painter::new();
    let scans = at.iter().filter(|i| {
        let page = ids[**i];
        let s = painter.scene(doc, page, true, &Default::default());
        let whole = doc.crop_box(page).area();
        s.glyphs.len() < 3 && s.items.iter().any(|i| matches!(i.kind, papermoth_core::content::ItemKind::Image { mask: false, .. }) && i.bbox.area() > whole * 0.6)
    });
    scans.count() * 2 > at.len()
}

pub fn show(ui: &mut Ui, app: &mut App, n: &Notice) {
    let r = ui.available_rect_before_wrap();
    let r = Rect::from_min_size(r.min, vec2(r.width(), HEIGHT));
    let App { tabs, now, s, .. } = app;
    let t = &mut tabs[*now];
    let c = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let pair = match (n.tint, s.look.dark) {
        (0, false) => (c(0xE9F2FC), c(0xCFE0F3)),
        (1, false) => (c(0xFFF8DF), c(0xFBEBB4)),
        (2, false) => (c(0xFCEAE7), c(0xF3CDC7)),
        (_, false) => (c(0xEBEAF8), c(0xD3D1EC)),
        (0, true) => (c(0x33475C), c(0x2B3C4F)),
        (1, true) => (c(0x565031), c(0x484226)),
        (2, true) => (c(0x5E3B37), c(0x4E302C)),
        (_, true) => (c(0x43425F), c(0x383750)),
    };
    shade(ui.painter(), r, pair);
    hline(ui.painter(), r.x_range(), r.max.y - 1., s.look.edge.gamma_multiply(0.8));
    s.icons.paint(ui.painter(), n.icon, Rect::from_center_size(pos2(r.min.x + 18., r.center().y), vec2(20., 20.)), 1.);
    let x = Rect::from_center_size(pos2(r.max.x - 15., r.center().y), vec2(17., 17.));
    let close = ui.interact(x, ui.scope_id().with(("hush", n.key)), Sense::click()).on_hover_text("Do not show this for now");
    if close.hovered() {
        ui.painter().rect(x, 1., s.look.hot.1, Stroke::new(1., s.look.hot_edge), StrokeKind::Inside);
    }
    for v in [vec2(3.2, 3.2), vec2(3.2, -3.2)] {
        ui.painter().line_segment([x.center() - v, x.center() + v], Stroke::new(1.3, s.look.text));
    }
    if close.clicked() {
        t.hushed.insert(n.key);
    }
    let mut right = x.min.x - 6.;
    if let Some((label, cmd)) = n.button {
        let b = Rect::from_min_max(pos2(right - 134., r.min.y + 2.), pos2(right, r.max.y - 3.));
        let on = crate::state::is_on(Some(t), s, cmd);
        ui.scope_builder(UiBuilder::new().max_rect(b).layout(Layout::right_to_left(Align::Center)), |ui| {
            let a = kit::label_button(ui, s, cmd.icon(), label, 23., on, true, false);
            right = a.rect.min.x - 6.;
            if a.clicked() {
                s.cmds.push(cmd);
            }
        });
    }
    let p = ui.painter().clone();
    let c = s.look.text;
    s.say_at(&p, pos2(r.min.x + 34., r.center().y - 8.), &n.text, false, 12.5, right - r.min.x - 40., c);
}
