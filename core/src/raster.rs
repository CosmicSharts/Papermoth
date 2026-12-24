//! Small pictures drawn from outlines: icons, marks and signatures.

use crate::render::Tile;
use hayro::vello_cpu::{self, Pixmap, RasterizerSettings, RenderContext, TargetInit};
use kurbo::{Affine, BezPath, Cap, Join, Stroke};

/// One outline with its paint: RGBA, not premultiplied.
#[derive(Clone, Debug, Default)]
pub struct Ink {
    pub path: BezPath,
    pub fill: Option<[u8; 4]>,
    pub line: Option<([u8; 4], f64)>,
}

/// Draw outlines on nothing.
pub fn picture(w: u16, h: u16, m: Affine, inks: &[Ink]) -> Tile {
    let (w, h) = (w.max(1), h.max(1));
    let mut ctx = RenderContext::new(w, h);
    ctx.set_transform(m);
    let c = |c: [u8; 4]| vello_cpu::color::AlphaColor::<vello_cpu::color::Srgb>::from_rgba8(c[0], c[1], c[2], c[3]);
    for i in inks {
        if let Some(f) = i.fill {
            ctx.set_paint(c(f));
            ctx.fill_path(&i.path);
        }
        if let Some((l, width)) = i.line {
            ctx.set_paint(c(l));
            ctx.set_stroke(Stroke::new(width).with_caps(Cap::Round).with_join(Join::Round));
            ctx.stroke_path(&i.path);
        }
    }
    ctx.flush();
    let mut pix = Pixmap::new(w, h);
    ctx.render_with(
        &mut pix,
        &mut vello_cpu::Resources::default(),
        RasterizerSettings { target_init: TargetInit::Clear(vello_cpu::color::palette::css::TRANSPARENT), ..Default::default() },
    );
    Tile { w: w as usize, h: h as usize, rgba: pix.data_as_u8_slice().to_vec() }
}
