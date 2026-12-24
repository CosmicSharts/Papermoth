//! An open book on the glass. Beside the fold its pages bend away from the glass and get dark little by little,
//! so the search for paper finds no side there. The fold is found first, as a dark valley with a gentle slope.
//! Then its shade is taken out of the small map, and what is left are ordinary pages.

use super::map::{Map, Rgb, light, part_way};
use super::paper::Pt;
use crate::{Picture, parallel};

/// The valley between two pages, or along the only page on the glass. In steps of the small map.
pub(crate) struct Fold {
    /// It runs down the picture, otherwise across.
    down: bool,
    /// Where it is at 0, and how much further with every step along it.
    at: f32,
    slope: f32,
    /// From where to where it was seen.
    from: f32,
    to: f32,
    /// How much light is left at each distance, before the fold and behind it.
    shade: [Vec<f32>; 2],
}

/// `mm`: steps per millimetre.
pub(crate) fn fold(m: &Map<Rgb>, mm: f32) -> Option<Fold> {
    let l = m.to(light);
    let one = |down: bool| {
        // With the fold running down.
        let g = if down { l.clone() } else { l.turned() };
        valley(&bare(&g, (4. * mm).round().max(2.) as usize), mm, down)
    };
    [one(true), one(false)].into_iter().flatten().max_by(|a, b| (a.to - a.from).total_cmp(&(b.to - b.from)))
}

/// The page without its lines of writing, which run across the fold: the brightest within a few rows, and then
/// the darkest of those.
fn bare(g: &Map<f32>, r: usize) -> Map<f32> {
    let pass = |g: &Map<f32>, pick: fn(f32, f32) -> f32| {
        let mut o = g.clone();
        for y in 0..g.h {
            for x in 0..g.w {
                o.v[y * g.w + x] = (y.saturating_sub(r)..(y + r + 1).min(g.h)).map(|k| g.at(x, k)).fold(g.at(x, y), pick);
            }
        }
        o
    };
    pass(&pass(g, f32::max), f32::min)
}

fn valley(g: &Map<f32>, mm: f32, down: bool) -> Option<Fold> {
    let reach = (28. * mm) as usize;
    let on = |x: usize, y: usize, way: isize, i: usize| {
        let x = x as isize + way * i as isize;
        (x >= 0 && x < g.w as isize).then(|| g.at(x as usize, y))
    };
    // How bright the paper is at the end of a gentle slope that begins here. The edge of a sheet is a sharp step.
    let slope = |x: usize, y: usize, way: isize| -> Option<f32> {
        let row: Vec<f32> = (0..reach).map_while(|i| on(x, y, way, i)).collect();
        let (a, top) = (*row.first()?, row.iter().copied().fold(0., f32::max));
        if (row.len() as f32) < 8. * mm || top < 110. || a > top * 0.7 {
            return None;
        }
        let mut last = a;
        for (i, v) in row.iter().enumerate().skip(1) {
            if v - last > (top - a) * 0.5 || *v < last - 4. {
                return None;
            }
            last = last.max(*v);
            if *v > a + (top - a) * 0.9 {
                return (i as f32 > 2.6 * mm && i >= 3).then_some(top);
            }
        }
        None
    };
    // The deepest one in each row. The fold may leave the picture on its way; then the row is darkest at its end.
    let mut seen: Vec<(f32, f32)> = vec![];
    let mut ends: [Vec<(f32, f32)>; 2] = [vec![], vec![]];
    for y in 0..g.h {
        let mut best = (0., 0.);
        for x in 0..g.w {
            let (a, b, c) = (g.at(x.saturating_sub(1), y), g.at(x, y), g.at((x + 1).min(g.w - 1), y));
            if b > a || b > c {
                continue;
            }
            for way in [-1, 1] {
                let Some(top) = slope(x, y, way).filter(|t| t - b > best.0) else { continue };
                // A black lid beside the book is darker still. There the page begins where it gets brighter.
                let dark = (1..reach).take_while(|i| on(x, y, way, *i).is_some_and(|v| v < b + (top - b) * 0.08)).count();
                let bend = a - 2. * b + c;
                let more = if dark > 0 {
                    way as f32 * (dark as f32 + 0.6)
                } else if x > 0 && x + 1 < g.w && bend > 0.5 {
                    ((a - c) / (2. * bend)).clamp(-0.5, 0.5)
                } else {
                    0.
                };
                best = (top - b, x as f32 + 0.5 + more);
            }
        }
        if best.0 > 0. {
            let to = if best.1 < 1. { &mut ends[0] } else if best.1 > g.w as f32 - 1. { &mut ends[1] } else { &mut seen };
            to.push((y as f32 + 0.5, best.1));
        }
    }
    let least = (g.h as f32 * 0.34).max(12.);
    if (seen.len() as f32) < least {
        // It runs just outside.
        let i = (0..2).find(|i| ends[*i].len() as f32 > least)?;
        let (rows, at) = (&ends[i], [0., g.w as f32][i]);
        return Some(Fold { down, at, slope: 0., from: rows[0].0 - 0.5, to: rows[rows.len() - 1].0 + 0.5, shade: shades(g, at, 0., rows, reach) });
    }
    // One straight line through most of them.
    let near = |at: f32, slope: f32| seen.iter().filter(move |p| (at + slope * p.0 - p.1).abs() < 1.1);
    let few = (seen.len() / 30).max(1);
    let mut best = (0, 0., 0.);
    for a in seen.iter().step_by(few) {
        for b in seen.iter().step_by(few).filter(|b| b.0 - a.0 > least * 0.5) {
            let s = (b.1 - a.1) / (b.0 - a.0);
            let at = a.1 - s * a.0;
            let n = near(at, s).count();
            if s.abs() < 0.14 && n > best.0 {
                best = (n, at, s);
            }
        }
    }
    let on_it: Vec<(f32, f32)> = near(best.1, best.2).copied().collect();
    let (from, to) = (on_it.first()?.0 - 0.5, on_it.last()?.0 + 0.5);
    if (on_it.len() as f32) < least.max((to - from) * 0.75) {
        return None;
    }
    let n = on_it.len() as f32;
    let (my, mx) = (on_it.iter().map(|p| p.0).sum::<f32>() / n, on_it.iter().map(|p| p.1).sum::<f32>() / n);
    let slope = on_it.iter().map(|p| (p.0 - my) * (p.1 - mx)).sum::<f32>() / on_it.iter().map(|p| (p.0 - my).powi(2)).sum::<f32>().max(1.);
    let at = mx - slope * my;
    // Its shade goes on where the fold itself has left the picture.
    let out = |y: f32| ends.iter().flatten().any(|e| (e.0 - y).abs() < 2.) && !(1.5..g.w as f32 - 1.5).contains(&(at + slope * y));
    let from = (0..from as usize).rev().map(|y| y as f32 + 0.5).take_while(|y| out(*y)).last().map_or(from, |y| y - 0.5);
    let to = (to as usize..g.h).map(|y| y as f32 + 0.5).take_while(|y| out(*y)).last().map_or(to, |y| y + 0.5);
    Some(Fold { down, at, slope, from, to, shade: shades(g, at, slope, &on_it, reach) })
}

/// How much light is left at each distance, before the fold and behind it, in the middle of these rows.
fn shades(g: &Map<f32>, at: f32, slope: f32, rows: &[(f32, f32)], reach: usize) -> [Vec<f32>; 2] {
    [-1., 1.].map(|way| {
        let mut part: Vec<Vec<f32>> = vec![vec![]; reach];
        for (y, _) in rows {
            let row: Vec<f32> = (0..reach)
                .map_while(|i| {
                    let x = at + slope * y + way * i as f32 - 0.5;
                    (x > -1. && x < g.w as f32).then(|| {
                        let x = x.clamp(0., g.w as f32 - 1.001);
                        let (a, t) = (x as usize, x.fract());
                        g.at(a, *y as usize) * (1. - t) + g.at((a + 1).min(g.w - 1), *y as usize) * t
                    })
                })
                .collect();
            let top = row.iter().copied().fold(1., f32::max);
            row.iter().zip(&mut part).for_each(|(v, p)| p.push(v / top));
        }
        let mut out: Vec<f32> = vec![];
        for p in part.iter_mut().take_while(|p| p.len() * 3 > rows.len()) {
            out.push(part_way(p, 0.5).max(out.last().copied().unwrap_or(0.1)));
        }
        let last = out.last().copied().unwrap_or(1.);
        out.iter().map(|v| v / last).collect()
    })
}

impl Fold {
    /// Along the fold, and away from it.
    fn place(&self, p: Pt) -> (f32, f32) {
        let (x, y) = if self.down { p } else { (p.1, p.0) };
        (y, x - self.at - self.slope * y)
    }

    /// The map without the shade, and with a dark line where the fold is.
    pub fn flat(&self, m: &Map<Rgb>) -> Map<Rgb> {
        let mut out = m.clone();
        for y in 0..m.h {
            for x in 0..m.w {
                let (along, far) = self.place((x as f32 + 0.5, y as f32 + 0.5));
                if along < self.from - 2. || along > self.to + 2. {
                    continue;
                }
                let c = &mut out.v[y * m.w + x];
                if far.abs() < 0.8 {
                    *c = [0.; 3];
                    continue;
                }
                let shade = &self.shade[usize::from(far > 0.)];
                let i = far.abs() as usize;
                if let (Some(a), Some(b)) = (shade.get(i), shade.get(i + 1)) {
                    let left = a + (b - a) * far.abs().fract();
                    *c = c.map(|v| (v / left.max(0.1)).min(255.));
                }
            }
        }
        out
    }

    /// Whether there is room for a page before the fold, and behind it.
    pub fn room(&self, w: usize, h: usize, least: f32) -> [bool; 2] {
        let before = self.at + self.slope * (self.from + self.to) / 2.;
        [before > least, if self.down { w } else { h } as f32 - before > least]
    }

    /// If one side of this runs along the fold it is a page: 0 before the fold, 1 behind it.
    pub fn page(&self, q: &[Pt; 4]) -> Option<usize> {
        (0..4).find_map(|i| self.beside(q[i], q[(i + 1) % 4]))?;
        let mid = (q.iter().map(|c| c.0).sum::<f32>() / 4., q.iter().map(|c| c.1).sum::<f32>() / 4.);
        Some(usize::from(self.place(mid).1 > 0.))
    }

    /// The picture as if the pages lay flat on the glass. `f`: pixels of the picture for a step of the map.
    pub fn lit(&self, p: &Picture, f: usize) -> Picture {
        let mut out = p.clone();
        let (c, k) = (p.channels(), 1. / f as f32);
        // How much brighter, in hundreds of a step.
        let more = self.shade.each_ref().map(|s| -> Vec<f32> {
            let at = |i: usize| s.get(i).copied().unwrap_or(1.).max(0.1);
            (0..s.len() * 100).map(|i| at(i / 100) + (at(i / 100 + 1) - at(i / 100)) * (i % 100) as f32 / 100.).map(|v| 1. / v).collect()
        });
        parallel::bands(&mut out.pixels, p.stride(), |first, band| {
            for (r, row) in band.chunks_exact_mut(p.stride()).enumerate() {
                let y = ((first + r) as f32 + 0.5) * k;
                for (x, px) in row.chunks_exact_mut(c).enumerate() {
                    let (along, far) = self.place(((x as f32 + 0.5) * k, y));
                    if along < self.from - 1. || along > self.to + 1. {
                        continue;
                    }
                    if let Some(m) = more[usize::from(far > 0.)].get((far.abs() * 100.) as usize) {
                        px.iter_mut().for_each(|v| *v = (*v as f32 * m + 0.5) as u8);
                    }
                }
            }
        });
        out
    }

    /// If this side of a page runs along the fold: the place on the fold beside the middle of the side.
    pub fn beside(&self, a: Pt, b: Pt) -> Option<Pt> {
        let ((from, fa), (to, fb)) = (self.place(a), self.place(b));
        let on = fa.abs() < 5. && fb.abs() < 5. && (to - from).abs() > (self.to - self.from) * 0.5;
        on.then(|| {
            let y = (from + to) / 2.;
            let x = self.at + self.slope * y;
            if self.down { (x, y) } else { (y, x) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(w: usize, h: usize, f: impl Fn(f32, f32) -> f32) -> Map<Rgb> {
        let v = (0..w * h).map(|i| [f((i % w) as f32 + 0.5, (i / w) as f32 + 0.5); 3]).collect();
        Map { w, h, v }
    }
    /// How far from a fold that runs a little askew.
    fn far(x: f32, y: f32) -> f32 {
        x - 90. - 0.03 * y
    }
    fn book() -> Map<Rgb> {
        // Lines of writing run across the page.
        map(200, 160, |x, y| {
            let ink = far(x, y).abs() > 8. && y as usize % 4 == 0;
            240. * (1. - 0.75 * (-far(x, y).abs() / 4.).exp()) * if ink { 0.7 } else { 1. }
        })
    }

    #[test]
    fn the_fold_is_found_and_its_shade_taken_away() {
        let m = book();
        let k = fold(&m, 0.75).expect("a fold");
        assert!(k.down);
        for y in [10., 80., 150.] {
            let (_, off) = k.place((90. + 0.03 * y, y));
            assert!(off.abs() < 0.4, "{off}");
        }
        let flat = k.flat(&m);
        for (x, y) in [(20, 50), (84, 50), (88, 50), (96, 50), (100, 50), (180, 50)] {
            assert!((light(flat.at(x, y)) - 240.).abs() < 12., "{x}: {}", light(flat.at(x, y)));
        }
        assert_eq!(k.room(200, 160, 30.), [true; 2]);
        // The left page and the right one.
        assert_eq!(k.page(&[(10., 2.), (89., 2.), (93., 158.), (12., 158.)]), Some(0));
        assert_eq!(k.page(&[(92., 2.), (190., 2.), (190., 158.), (95., 158.)]), Some(1));
        assert_eq!(k.page(&[(30., 30.), (60., 30.), (60., 90.), (30., 90.)]), None);
        assert!(!fold(&m.turned(), 0.75).expect("the same, lying on its side").down);
    }

    #[test]
    fn a_sheet_on_a_black_lid_has_no_fold() {
        assert!(fold(&map(200, 160, |x, _| if x < 60. { 20. } else { 240. }), 0.75).is_none());
        // Not even if its edge is a little soft.
        assert!(fold(&map(200, 160, |x, _| 20. + 220. * (x - 59.).clamp(0., 2.) / 2.), 0.75).is_none());
        assert!(fold(&map(200, 160, |_, _| 240.), 0.75).is_none());
    }
}
