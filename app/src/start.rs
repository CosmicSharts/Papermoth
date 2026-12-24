//! What the window shows when nothing is open: the last files, and the ways to begin.

use crate::app::App;
use crate::command::Cmd;
use crate::kit;
use crate::theme::{hline, shade};
use egui::{Align2, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};

const WAYS: [(Cmd, &str, &str); 5] = [
    (Cmd::Open, "Open a File…", "PDFs and pictures"),
    (Cmd::NewFromFiles, "Create from Files…", "Pictures, text and web pages"),
    (Cmd::Scan, "Scan Paper…", "Any scanner, no account"),
    (Cmd::Combine, "Combine Files…", "Join several into one PDF"),
    (Cmd::Palette, "Find a Tool…", "Type what you want to do"),
];

pub fn show(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    let s = &mut app.s;
    let p = ui.painter().clone();
    p.rect_filled(r, 0., s.look.desk);
    let w = (r.width() - 40.).min(860.);
    let h = (r.height() - 40.).min(560.);
    let q = Rect::from_center_size(r.center(), vec2(w, h));
    p.rect_filled(q.translate(vec2(2., 3.)), 0., egui::Color32::from_black_alpha(40));
    p.rect(q, 0., s.look.panel, Stroke::new(1., s.look.edge), StrokeKind::Outside);
    // A narrow window has no room for the list of files.
    let narrow = w < 470.;
    let left = Rect::from_min_max(q.min, pos2(if narrow { q.max.x } else { q.min.x + 270. }, q.max.y));
    shade(&p, left, (s.look.strip, s.look.bar.1));
    crate::theme::vline(&p, left.max.x, q.y_range(), s.look.edge);
    // In a low window the ways stand closer together, without their second lines.
    let n = WAYS.len() as f32;
    let small = h < n * 54. + 70.;
    let step = if small { ((h - 24.) / n).clamp(22., 40.) } else { 54. };
    let mut y = left.min.y + if small { 12. } else { 20. };
    for (c, t, d) in WAYS {
        let b = Rect::from_min_size(pos2(left.min.x + 14., y), vec2(left.width() - 28., step - 4.));
        let resp = ui.interact(b, ui.scope_id().with(t), Sense::click());
        kit::told(&resp, egui::Role::Button, t, false);
        if resp.hovered() {
            shade(&p, b, s.look.hot);
            p.rect_stroke(b, 1., Stroke::new(1., s.look.hot_edge), StrokeKind::Inside);
        }
        let icon = Vec2::splat((step - 8.).clamp(16., 30.));
        s.icons.paint(&p, c.icon(), Rect::from_center_size(pos2(b.min.x + 25., b.center().y), icon), 1.);
        if small {
            p.text(pos2(b.min.x + 50., b.center().y), Align2::LEFT_CENTER, t, kit::strong(13.5), s.look.text);
        } else {
            p.text(pos2(b.min.x + 50., b.min.y + 9.), Align2::LEFT_TOP, t, kit::strong(13.5), s.look.text);
            p.text(pos2(b.min.x + 50., b.min.y + 27.), Align2::LEFT_TOP, d, kit::font(11.5), s.look.weak);
        }
        if resp.clicked() {
            s.cmds.push(c);
        }
        y += step;
    }
    if left.max.y - y > 34. {
        p.text(left.left_bottom() + vec2(18., -16.), Align2::LEFT_BOTTOM, "Or drop files anywhere in this window", kit::font(11.5), s.look.weak);
    }

    if narrow {
        return;
    }
    let right = Rect::from_min_max(pos2(left.max.x + 1., q.min.y), q.max);
    let head = Rect::from_min_size(right.min, vec2(right.width(), 40.));
    p.text(head.min + vec2(18., 14.), Align2::LEFT_TOP, "Recent Files", kit::strong(14.), s.look.text);
    hline(&p, egui::Rangef::new(right.min.x + 18., right.max.x - 18.), head.max.y, s.look.edge.gamma_multiply(0.7));
    let list = Rect::from_min_max(pos2(right.min.x, head.max.y + 4.), right.max - vec2(0., 8.));
    let files = s.prefs.recent.clone();
    if files.is_empty() {
        p.text(list.min + vec2(18., 14.), Align2::LEFT_TOP, "Files you open will be listed here.", kit::font(12.5), s.look.weak);
        return;
    }
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|i| !files[*i].pin);
    ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
        crate::kit::rows(ui, egui::ScrollArea::vertical().auto_shrink(false), 38., order.len(), |ui, rows| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for k in rows {
                let i = order[k];
                let f = &files[i];
                let (b, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::click());
                let b = Rect::from_min_max(b.min + vec2(10., 0.), b.max - vec2(12., 0.));
                let p = ui.painter();
                if resp.hovered() {
                    p.rect_filled(b, 0., s.look.pick);
                }
                s.icons.paint(p, "pdf", Rect::from_center_size(pos2(b.min.x + 20., b.center().y), vec2(24., 24.)), 1.);
                let name = crate::platform::file_name(&f.path);
                kit::told(&resp, egui::Role::Button, &name, false);
                let w = b.width() - 150.;
                let c = s.look.text;
                s.say_at(p, pos2(b.min.x + 40., b.min.y + 4.), &name, false, 13., w, c);
                let folder = f.path.parent().map_or(String::new(), |d| d.display().to_string());
                s.say_at(p, pos2(b.min.x + 40., b.min.y + 21.), &folder, false, 10.5, w, s.look.weak);
                let t = if f.pages > 0 { format!("page {} of {}", f.page + 1, f.pages) } else { String::new() };
                p.text(pos2(b.max.x - 34., b.center().y), Align2::RIGHT_CENTER, t, kit::font(11.), s.look.weak);
                // A pin keeps a file at the top.
                let z = Rect::from_center_size(pos2(b.max.x - 16., b.center().y), vec2(20., 20.));
                let pin = ui.interact(z, ui.scope_id().with(("pin", i)), Sense::click());
                if f.pin || resp.hovered() || pin.hovered() {
                    s.icons.paint(ui.painter(), "pin", z.shrink(2.), if f.pin || pin.hovered() { 1. } else { 0.4 });
                }
                if pin.on_hover_text("Keep at the top").clicked() {
                    s.prefs.recent[i].pin ^= true;
                } else if resp.clicked() {
                    s.cmds.push(Cmd::Recent(i as u8));
                }
                kit::tip(resp, s, &f.path.display().to_string()).context_menu(|ui| {
                    if ui.button("Remove from List").clicked() {
                        s.prefs.recent.retain(|r| r.path != f.path);
                        ui.close();
                    }
                    if ui.button("Show in Folder").clicked() {
                        crate::platform::show_in_folder(&f.path);
                        ui.close();
                    }
                });
            }
        });
    });
}
