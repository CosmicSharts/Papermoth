//! Colors, fonts and small drawing helpers: a light grey window with squared corners.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect, Stroke, TextStyle, pos2};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub dark: bool,
    /// The modern look: one shade for all bars, icons in one color.
    pub flat: bool,
    /// The color of icons, when they have only one.
    pub ink: Color32,
    /// Bars run from the first shade to the second.
    pub bar: (Color32, Color32),
    pub edge: Color32,
    pub shine: Color32,
    pub panel: Color32,
    pub strip: Color32,
    pub desk: Color32,
    pub field: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub accent: Color32,
    pub hot: (Color32, Color32),
    pub hot_edge: Color32,
    pub on: (Color32, Color32),
    pub on_edge: Color32,
    pub pick: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Look {
    pub fn of(p: &crate::prefs::Prefs) -> Self {
        if p.modern { Self::modern(p.dark()) } else { Self::new(p.dark()) }
    }

    pub fn modern(dark: bool) -> Self {
        let two = |c| (rgb(c), rgb(c));
        if dark {
            Self {
                dark,
                flat: true,
                ink: rgb(0xD2D2D2),
                bar: two(0x4D4D4D),
                edge: rgb(0x3B3B3B),
                shine: rgb(0x4D4D4D),
                panel: rgb(0x4D4D4D),
                strip: rgb(0x424242),
                desk: rgb(0x424242),
                field: rgb(0x424242),
                text: rgb(0xF2F2F2),
                weak: rgb(0xB9B9B9),
                accent: rgb(0x35A7FF),
                hot: two(0x5F5F5F),
                hot_edge: rgb(0x6F6F6F),
                on: two(0x2F6596),
                on_edge: rgb(0x35A7FF),
                pick: rgb(0x34648F),
            }
        } else {
            Self {
                dark,
                flat: true,
                ink: rgb(0x4B4B4B),
                bar: two(0xF7F7F7),
                edge: rgb(0xCFCFCF),
                shine: rgb(0xF7F7F7),
                panel: rgb(0xF7F7F7),
                strip: rgb(0xE8E8E8),
                desk: rgb(0xD5D5D5),
                field: rgb(0xFFFFFF),
                text: rgb(0x2B2B2B),
                weak: rgb(0x6A6A6A),
                accent: rgb(0x1473E6),
                hot: two(0xE1E1E1),
                hot_edge: rgb(0xB9B9B9),
                on: two(0xD3E6FB),
                on_edge: rgb(0x1473E6),
                pick: rgb(0xCDE2FA),
            }
        }
    }

    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                flat: false,
                ink: rgb(0xC9D0D8),
                bar: (rgb(0x43494F), rgb(0x363B40)),
                edge: rgb(0x1F2225),
                shine: rgb(0x555C63),
                panel: rgb(0x33383D),
                strip: rgb(0x2C3034),
                desk: rgb(0x232629),
                field: rgb(0x24282C),
                text: rgb(0xE3E7EB),
                weak: rgb(0x9AA3AC),
                accent: rgb(0x5B9BE0),
                hot: (rgb(0x545C64), rgb(0x495057)),
                hot_edge: rgb(0x6A737C),
                on: (rgb(0x2F4A66), rgb(0x37587A)),
                on_edge: rgb(0x5B9BE0),
                pick: rgb(0x34597F),
            }
        } else {
            Self {
                dark,
                flat: false,
                ink: rgb(0x3B424B),
                bar: (rgb(0xF7F8F9), rgb(0xDEE1E5)),
                edge: rgb(0xA7ADB4),
                shine: rgb(0xFFFFFF),
                panel: rgb(0xF1F3F5),
                strip: rgb(0xDDE1E6),
                desk: rgb(0x9A9FA6),
                field: rgb(0xFFFFFF),
                text: rgb(0x20262D),
                weak: rgb(0x68717B),
                accent: rgb(0x2C6DB4),
                hot: (rgb(0xFFFFFF), rgb(0xE9EDF2)),
                hot_edge: rgb(0x9DB2C9),
                on: (rgb(0xC6DBF1), rgb(0xDCE9F7)),
                on_edge: rgb(0x5E8FC2),
                pick: rgb(0xCFE1F4),
            }
        }
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let theme = if self.dark { egui::Theme::Dark } else { egui::Theme::Light };
        ctx.set_theme(theme);
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let r = CornerRadius::same(if self.flat { 4 } else { 2 });
        v.override_text_color = Some(self.text);
        v.window_corner_radius = CornerRadius::same(3);
        v.menu_corner_radius = CornerRadius::ZERO;
        v.panel_fill = self.panel;
        v.window_fill = self.panel;
        v.window_stroke = Stroke::new(1., self.edge);
        v.extreme_bg_color = self.field;
        v.faint_bg_color = if self.dark { rgb(0x393E44) } else { rgb(0xF7F9FA) };
        v.hyperlink_color = self.accent;
        v.selection.bg_fill = self.pick;
        v.selection.stroke = Stroke::new(1., self.on_edge);
        v.window_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(70) };
        v.popup_shadow = egui::Shadow { offset: [2, 3], blur: 6, spread: 0, color: Color32::from_black_alpha(60) };
        let line = if self.dark { rgb(0x59626B) } else { rgb(0xADB4BC) };
        let fill = if self.dark { rgb(0x4A5158) } else { rgb(0xF4F6F8) };
        let (line, fill) = if self.flat { (self.hot_edge, self.panel) } else { (line, fill) };
        let w = &mut v.widgets;
        for (x, f, s) in [
            (&mut w.noninteractive, self.panel, Stroke::new(1., if self.flat { self.edge } else if self.dark { rgb(0x4A5057) } else { rgb(0xC9CED4) })),
            (&mut w.inactive, fill, Stroke::new(1., line)),
            (&mut w.hovered, self.hot.1, Stroke::new(1., self.hot_edge)),
            (&mut w.active, self.on.1, Stroke::new(1., self.on_edge)),
            (&mut w.open, self.on.1, Stroke::new(1., self.on_edge)),
        ] {
            x.corner_radius = r;
            x.bg_fill = f;
            x.weak_bg_fill = f;
            x.bg_stroke = s;
            x.fg_stroke = Stroke::new(1.2, self.text);
            x.expansion = 0.;
        }
        ctx.set_visuals_of(theme, v);
        ctx.style_mut_of(theme, |s| {
            let f = |z| FontId::new(z, FontFamily::Proportional);
            s.text_styles = [
                (TextStyle::Body, f(12.5)),
                (TextStyle::Button, f(12.5)),
                (TextStyle::Small, f(11.)),
                (TextStyle::Heading, FontId::new(15., bold())),
                (TextStyle::Monospace, FontId::new(12., FontFamily::Monospace)),
            ]
            .into();
            s.spacing.item_spacing = egui::vec2(6., 5.);
            s.spacing.button_padding = egui::vec2(9., 3.);
            s.spacing.interact_size = egui::vec2(28., 21.);
            s.spacing.menu_margin = egui::Margin::same(3);
            s.spacing.icon_width = 14.;
            s.spacing.icon_width_inner = 8.;
            s.spacing.combo_width = 60.;
            // Always there, with a handle that stands out from its track.
            s.spacing.scroll = egui::style::ScrollStyle {
                floating: true,
                bar_width: 11.,
                floating_width: 11.,
                floating_allocated_width: 15.,
                foreground_color: true,
                dormant_background_opacity: 1.,
                active_background_opacity: 1.,
                interact_background_opacity: 1.,
                dormant_handle_opacity: 0.3,
                active_handle_opacity: 0.34,
                interact_handle_opacity: 0.5,
                ..egui::style::ScrollStyle::solid()
            };
            s.interaction.selectable_labels = false;
            s.interaction.tooltip_delay = 0.45;
            s.animation_time = 0.05;
        });
    }
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Use the system's own classic interface font, or the plain one of the modern look.
pub fn fonts(ctx: &egui::Context, modern: bool) {
    let mut d = FontDefinitions::default();
    let mut add = |name: &str, files: &[(&str, u32)], fams: &[FontFamily]| -> bool {
        for (f, i) in files {
            let Ok(b) = std::fs::read(f) else { continue };
            let mut data = FontData::from_owned(b);
            data.index = *i;
            d.font_data.insert(name.into(), Arc::new(data));
            for fam in fams {
                d.families.entry(fam.clone()).or_default().insert(0, name.into());
            }
            return true;
        }
        false
    };
    let (sans, strong, mono): (Vec<(&str, u32)>, Vec<(&str, u32)>, Vec<(&str, u32)>) = if cfg!(target_os = "macos") {
        let l = "/System/Library/Fonts/LucidaGrande.ttc";
        let h = "/System/Library/Fonts/Helvetica.ttc";
        let n = "/System/Library/Fonts/HelveticaNeue.ttc";
        let (a, b) = if modern { (n, h) } else { (l, h) };
        (vec![(a, 0), (b, 0)], vec![(a, 1), (b, 1)], vec![("/System/Library/Fonts/Menlo.ttc", 0), ("/System/Library/Fonts/Monaco.ttf", 0)])
    } else if cfg!(windows) {
        (
            vec![("C:\\Windows\\Fonts\\segoeui.ttf", 0), ("C:\\Windows\\Fonts\\tahoma.ttf", 0), ("C:\\Windows\\Fonts\\arial.ttf", 0)],
            vec![("C:\\Windows\\Fonts\\segoeuib.ttf", 0), ("C:\\Windows\\Fonts\\tahomabd.ttf", 0), ("C:\\Windows\\Fonts\\arialbd.ttf", 0)],
            vec![("C:\\Windows\\Fonts\\consola.ttf", 0), ("C:\\Windows\\Fonts\\cour.ttf", 0)],
        )
    } else {
        let dirs = [
            ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
            ("/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf", "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf", "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf"),
            ("/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", "/usr/share/fonts/TTF/DejaVuSansMono.ttf"),
            ("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf", "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf", "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
            ("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf", "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf"),
            ("/usr/share/fonts/google-noto/NotoSans-Regular.ttf", "/usr/share/fonts/google-noto/NotoSans-Bold.ttf", "/usr/share/fonts/google-noto/NotoSansMono-Regular.ttf"),
            ("/usr/share/fonts/noto/NotoSans-Regular.ttf", "/usr/share/fonts/noto/NotoSans-Bold.ttf", "/usr/share/fonts/noto/NotoSansMono-Regular.ttf"),
        ];
        (dirs.map(|d| (d.0, 0)).to_vec(), dirs.map(|d| (d.1, 0)).to_vec(), dirs.map(|d| (d.2, 0)).to_vec())
    };
    let have_sans = add("sans", &sans, &[FontFamily::Proportional]);
    if !add("strong", &strong, &[bold()]) && have_sans {
        add("strong", &sans, &[bold()]);
    }
    if !add("mono", &mono, &[FontFamily::Monospace]) && have_sans {
        add("mono", &sans, &[FontFamily::Monospace]);
    }
    // Every family can fall back on the plain font, and on what the toolkit brings along.
    let base = d.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for f in [bold(), FontFamily::Monospace] {
        let v = d.families.entry(f).or_default();
        for b in &base {
            if !v.contains(b) {
                v.push(b.clone());
            }
        }
    }
    ctx.set_fonts(d);
}

/// Fill from one shade at the top to another at the bottom.
pub fn shade(p: &Painter, r: Rect, c: (Color32, Color32)) {
    let mut m = egui::Mesh::default();
    for (pos, c) in [(r.left_top(), c.0), (r.right_top(), c.0), (r.right_bottom(), c.1), (r.left_bottom(), c.1)] {
        m.colored_vertex(pos, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(m);
}

/// A crisp line of one point.
pub fn hline(p: &Painter, x: egui::Rangef, y: f32, c: Color32) {
    p.rect_filled(Rect::from_min_max(pos2(x.min, y), pos2(x.max, y + 1.)), 0., c);
}
pub fn vline(p: &Painter, x: f32, y: egui::Rangef, c: Color32) {
    p.rect_filled(Rect::from_min_max(pos2(x, y.min), pos2(x + 1., y.max)), 0., c);
}

/// A dashed box, for what is chosen.
pub fn ants(p: &Painter, pts: &[Pos2], a: Color32, b: Color32) {
    p.add(egui::Shape::line(pts.to_vec(), Stroke::new(1., a)));
    p.extend(egui::Shape::dashed_line(pts, Stroke::new(1., b), 4., 4.));
}
