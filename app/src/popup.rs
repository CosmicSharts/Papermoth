//! The small yellow window of a comment: who, when, what, and the answers to it.

use crate::app::Shared;
use crate::kit;
use crate::tab::Tab;
use crate::theme::shade;
use crate::view::PageAt;
use crate::words::{self, Out};
use egui::{Align, Color32, Id as Eid, Key, Layout, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};
use papermoth_core::Id;
use papermoth_core::annots::{Annot, Kind};

pub struct NoteBox {
    pub page: Id,
    pub id: Id,
    pub text: String,
    was: String,
    pub reply: Option<String>,
    write: bool,
    /// How far it has been dragged from its place.
    off: Vec2,
}

impl NoteBox {
    pub fn new(page: Id, id: Id, text: String, write: bool) -> Self {
        Self { page, id, was: text.clone(), text, reply: None, write, off: Vec2::ZERO }
    }
}

/// `24 Dec 2026, 14:05`, or shorter for today.
pub fn when(t: Option<i64>) -> String {
    let Some(t) = t else { return String::new() };
    let z = papermoth_core::ZONE.load(std::sync::atomic::Ordering::Relaxed) as i64 * 60;
    let (y, m, d, h, mi, _) = papermoth_core::civil(t + z);
    let now = papermoth_core::civil(papermoth_core::unix_time() + z);
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let clock = format!("{h:02}:{mi:02}");
    if (y, m, d) == (now.0, now.1, now.2) {
        format!("Today, {clock}")
    } else {
        format!("{d} {} {y}, {clock}", M[(m as usize - 1).min(11)])
    }
}

/// Write the text of the open note into the document.
pub fn store(tab: &mut Tab, s: &Shared) {
    let Some(p) = &mut tab.popup else { return };
    let (page, id) = (p.page, p.id);
    if p.text != p.was {
        p.was = p.text.clone();
        let t = p.text.clone();
        if let Some(mut a) = tab.note(page, id) {
            a.contents = t;
            a.modified = None;
            tab.change("Change Note", page, |d| d.set_annot(&a));
        }
    }
    if let Some(p) = &mut tab.popup
        && let Some(r) = p.reply.take().filter(|r| !r.trim().is_empty())
    {
        answer(tab, s, page, id, &r);
    }
}

pub fn answer(tab: &mut Tab, s: &Shared, page: Id, to: Id, words: &str) -> Id {
    let rect = tab.note(page, to).map_or(kurbo::Rect::ZERO, |a| a.rect);
    let now = papermoth_core::unix_time();
    let a = Annot {
        kind: Kind::Note,
        contents: words.into(),
        author: s.prefs.author.clone(),
        reply_to: Some(to),
        icon: "Comment".into(),
        rect: kurbo::Rect::new(rect.x0, rect.y1 - 20., rect.x0 + 20., rect.y1),
        // Seen only in the list and in the note it answers.
        flags: 4 | 2 | 8 | 16,
        created: Some(now),
        modified: Some(now),
        ..Default::default()
    };
    tab.change("Reply", page, |d| d.add_annot(page, &a))
}

/// Give a comment a status such as `Accepted`, or a tick.
pub fn set_state(tab: &mut Tab, s: &Shared, page: Id, id: Id, state: &str) {
    let now = papermoth_core::unix_time();
    let rect = tab.note(page, id).map_or(kurbo::Rect::ZERO, |a| a.rect);
    let a = Annot {
        kind: Kind::Note,
        contents: format!("{state} set by {}", s.prefs.author),
        author: s.prefs.author.clone(),
        reply_to: Some(id),
        state: Some(state.into()),
        rect: kurbo::Rect::new(rect.x0, rect.y1 - 20., rect.x0 + 20., rect.y1),
        flags: 4 | 2 | 8 | 16,
        created: Some(now),
        modified: Some(now),
        ..Default::default()
    };
    tab.change("Set Status", page, |d| d.add_annot(page, &a));
}

pub const STATES: [(&str, &str); 5] =
    [("None", "None"), ("Accepted", "Accepted"), ("Rejected", "Rejected"), ("Cancelled", "Cancelled"), ("Completed", "Completed")];

pub fn show(ui: &mut Ui, tab: &mut Tab, s: &mut Shared, pages: &[PageAt], area: Rect) {
    let Some((page, id, off)) = tab.popup.as_ref().map(|p| (p.page, p.id, p.off)) else { return };
    let Some(a) = tab.note(page, id) else {
        tab.popup = None;
        return;
    };
    let Some(at) = pages.iter().find(|q| q.id == page) else { return };
    const W: f32 = 250.;
    let r = at.out_rect(a.rect);
    // Beside the comment, on the side with more room.
    let mut pos = pos2(r.max.x + 10., r.min.y);
    if pos.x + W > area.max.x - 4. {
        pos.x = (r.min.x - W - 10.).max(area.min.x + 4.);
    }
    pos += off;
    pos = pos2(pos.x.clamp(area.min.x + 2., (area.max.x - W - 2.).max(area.min.x + 2.)), pos.y.clamp(area.min.y + 2., (area.max.y - 60.).max(area.min.y + 2.)));
    let notes = tab.notes(page);
    let answers: Vec<Annot> = notes.iter().filter(|x| x.reply_to == Some(id) && x.state.is_none() && !x.grouped).cloned().collect();
    let state = Annot::last_state(id, &notes, false).and_then(|x| x.state.clone()).unwrap_or_default();
    let tick = Annot::last_state(id, &notes, true).and_then(|x| x.state.clone()).is_some_and(|x| x == "Marked");
    let locked = a.locked || !crate::state::allowed(tab).comment && !crate::state::allowed(tab).change;
    let mut close = false;
    let mut todo: Vec<(&str, String)> = vec![];
    let base = a.color.unwrap_or([1., 0.86, 0.3]);
    let mix = |c: f32, k: f32| c + (1. - c) * k;
    let (head, body) = if s.look.dark {
        (kit::color32(base.map(|c| c * 0.55)), kit::color32(base.map(|c| c * 0.1 + 0.16)))
    } else {
        (kit::color32(base.map(|c| mix(c, 0.35))), kit::color32(base.map(|c| mix(c, 0.86))))
    };
    let mut p = tab.popup.take().unwrap();
    egui::Area::new(Eid::unique(("note box", id))).order(egui::Order::Middle).fixed_pos(pos).constrain(false).show(ui.ctx(), |ui| {
        let f = egui::Frame::NONE.fill(body).stroke(Stroke::new(1., s.look.edge)).shadow(egui::Shadow {
            offset: [2, 3],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(70),
        });
        f.show(ui, |ui| {
            ui.set_width(W);
            ui.spacing_mut().item_spacing = vec2(4., 3.);
            // Title with who and when; it can be dragged.
            let (h, drag) = ui.allocate_exact_size(vec2(W, 36.), Sense::click_and_drag());
            shade(ui.painter(), h, (head, head.gamma_multiply(0.92)));
            p.off += drag.drag_delta();
            let ink = if s.look.dark { Color32::WHITE } else { Color32::from_rgb(35, 35, 35) };
            let who = if a.author.is_empty() { a.kind.title().to_string() } else { a.author.clone() };
            s.say_at(ui.painter(), h.min + vec2(7., 3.), &who, true, 12., W - 40., ink);
            let line = format!("{}{}{}", if a.subject.is_empty() { a.kind.title() } else { &a.subject }, if a.modified.is_some() { "  ·  " } else { "" }, when(a.modified));
            s.say_at(ui.painter(), h.min + vec2(7., 19.), &line, false, 10.5, W - 40., ink.gamma_multiply(0.8));
            let c = Rect::from_center_size(pos2(h.max.x - 13., h.min.y + 12.), vec2(17., 17.));
            let x = ui.interact(c, Eid::unique(("close note", id)), Sense::click());
            crate::kit::told(&x, egui::Role::Button, "Close Note", false);
            if x.hovered() {
                ui.painter().rect_stroke(c, 1., Stroke::new(1., ink), StrokeKind::Inside);
            }
            let m = c.center();
            for d in [vec2(3.5, 3.5), vec2(3.5, -3.5)] {
                ui.painter().line_segment([m - d, m + d], Stroke::new(1.5, ink));
            }
            close |= x.clicked();
            ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(pos2(h.min.x + 6., h.max.y + 5.), vec2(W - 12., 2000.))), |ui| {
                let fid = Eid::unique(("note words", id));
                if locked {
                    s.say_wrapped(ui, &p.text, W - 14., s.look.text);
                } else {
                    let (r, out) = words::field(ui, s, fid, &mut p.text, W - 12., 5, "Write here", false);
                    if p.write {
                        // The click that made the note still ends beside this field, which takes
                        // the keyboard away again: ask until the button is up.
                        p.write = ui.input(|i| i.pointer.any_down());
                        r.request_focus();
                    }
                    if matches!(out, Out::Cancel | Out::Done) {
                        close = true;
                    }
                }
                for x in &answers {
                    ui.add_space(2.);
                    let q = ui.available_rect_before_wrap();
                    crate::theme::hline(ui.painter(), q.x_range(), q.min.y, s.look.edge.gamma_multiply(0.6));
                    ui.add_space(3.);
                    let t = format!("{}  ·  {}", x.author, when(x.modified));
                    ui.label(egui::RichText::new(t).font(kit::strong(10.5)));
                    s.say_wrapped(ui, &x.contents, W - 14., s.look.text);
                }
                if let Some(r) = &mut p.reply {
                    let (x, _) = words::field(ui, s, Eid::unique(("answer", id)), r, W - 12., 3, "Your reply", false);
                    if ui.memory(|m| m.focused().is_none()) && r.is_empty() {
                        x.request_focus();
                    }
                }
                ui.add_space(1.);
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = vec2(6., 2.);
                    if p.reply.is_some() {
                        if ui.button("Post Reply").clicked() {
                            todo.push(("reply", p.reply.take().unwrap_or_default()));
                        }
                        if ui.button("Cancel").clicked() {
                            p.reply = None;
                        }
                    } else if !locked {
                        if ui.button("Reply").clicked() {
                            p.reply = Some(String::new());
                        }
                        let mut t = tick;
                        if ui.checkbox(&mut t, "Done").on_hover_text("Tick this comment off").changed() {
                            todo.push(("state", if t { "Marked".into() } else { "Unmarked".into() }));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let shown = if state.is_empty() || state == "None" { "Status" } else { &state };
                            let b = kit::label_button(ui, s, "", shown, 20., false, true, true);
                            egui::Popup::menu(&b).show(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::ZERO;
                                for (k, t) in STATES {
                                    let on = state == k;
                                    if kit::menu_line(ui, s, &kit::Line { icon: "", title: t, key: "", on, enabled: true, sub: false }).clicked() {
                                        todo.push(("state", k.into()));
                                        ui.close();
                                    }
                                }
                            });
                        });
                    }
                });
                ui.add_space(4.);
            });
        });
    });
    tab.popup = Some(p);
    for (what, v) in todo {
        store(tab, s);
        match what {
            "reply" => {
                if !v.trim().is_empty() {
                    answer(tab, s, page, id, &v);
                }
            }
            _ => set_state(tab, s, page, id, &v),
        }
    }
    if close || ui.input(|i| i.key_pressed(Key::Escape)) {
        store(tab, s);
        tab.popup = None;
    }
}
