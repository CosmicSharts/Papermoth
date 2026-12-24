//! Types a few words into a paragraph of real pages and shows it before and after, one above the other.
//! edits <list.txt> <folder> [words to put in] [how many files]
use kurbo::{Affine, Rect};
use papermoth_core::blocks::Block;
use papermoth_core::images::{Pixels, to_png};
use papermoth_core::render::{Paint, Painter, Tile};
use papermoth_core::*;
use std::sync::Arc;

const SCALE: f64 = 1.8;

/// A part of a page as it is seen.
fn part(p: &mut Painter, d: &Doc, page: Id, r: Rect) -> Tile {
    p.tile(d, page, SCALE, r.x0 * SCALE, r.y0 * SCALE, (r.width() * SCALE) as u16, (r.height() * SCALE) as u16, &Paint::default())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let words = a.get(2).map_or("quite quickly and ", |w| w.as_str());
    let most = a.get(3).map_or(usize::MAX, |n| n.parse().unwrap());
    let mut p = Painter::new();
    let off = Default::default();
    for (n, f) in std::fs::read_to_string(&a[0]).unwrap().lines().enumerate().take(most) {
        let Some(d) = std::fs::read(f).ok().and_then(|b| Doc::open(b, "").ok()) else { continue };
        let ids = d.page_ids();
        let Some(page) = ids.get(ids.len() / 2).copied() else { continue };
        let (t, s) = p.text(&d, page, &off);
        let s = Arc::new(s);
        let long = |b: &text::Block| t.lines[b.lines.end - 1].chars.end - t.lines[b.lines.start].chars.start;
        let Some(which) = (0..t.blocks.len()).filter(|i| (60..2500).contains(&long(&t.blocks[*i]))).max_by_key(|i| long(&t.blocks[*i])) else { continue };
        let Some(mut b) = Block::open(&d, &mut p, page, &t, &s, which) else {
            println!("{n}: the paragraph cannot be opened: {f}");
            continue;
        };
        // After the third word.
        let Some(at) = b.text.match_indices(' ').nth(2).map(|m| m.0 + 1) else { continue };
        let mut new = b.text.clone();
        new.insert_str(at, words);
        b.retext(&new);
        let mut e = d.clone();
        b.apply(&mut e);
        let l = &t.blocks[which].lines;
        let q = t.quads(t.lines[l.start].chars.start..t.lines[l.end - 1].chars.end);
        let m: Affine = d.page_matrix(page);
        let Some(r) = q.iter().flatten().map(|c| Rect::from_points(m * *c, m * *c)).reduce(|a, b| a.union(b)) else { continue };
        let (pw, ph) = d.page_size(page);
        let r = r.inflate(24., 16.).intersect(Rect::new(0., 0., pw, ph));
        let r = Rect::new(r.x0, r.y0, r.x1, r.y1.min(r.y0 + 190.));
        if r.width() < 20. || r.height() < 10. {
            continue;
        }
        let (x, y) = (part(&mut p, &d, page, r), part(&mut p, &e, page, r));
        let mut data = vec![];
        for t in [&x, &y] {
            data.extend(t.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]));
            data.extend(std::iter::repeat_n([220u8, 60, 40], x.w * 3).flatten());
        }
        let out = to_png(&Pixels { w: x.w as u32, h: (x.h * 2 + 6) as u32, n: 3, data });
        std::fs::write(format!("{}/{n:04}.png", a[1]), out).unwrap();
    }
}
