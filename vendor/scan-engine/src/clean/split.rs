//! Things that touch each other on the glass.
//!
//! Where two of them meet, the outline of both together turns inwards, and the side of one of them goes on from
//! there as the line between them. That is enough when they lie askew. Prints that were pushed together neatly
//! look like one large sheet. Then the seams inside are looked for; but a horizon or a printed frame looks like a
//! seam too, so it counts only if the outer edge has a small step there. One sheet of paper never has.

use super::map::{Map, Rgb, light, patches, smaller, tint};
use super::paper::{Pt, Quad, edge, four_sides, hull, inside, lean, line, meet};
use crate::Picture;

/// The parts of a mask that are sheets of their own. Nothing unless all of it can be explained that way.
pub(super) fn apart(mask: &Map<bool>) -> Vec<Map<bool>> {
    let mut out = vec![];
    if cut(mask, 5, &mut out) && out.len() > 1 { out } else { vec![] }
}

/// A part fills its four sides at least this well.
const GOOD: f32 = 0.945;

/// How well a part fills four straight, square sides. 0 for everything else.
fn fits(mask: &Map<bool>) -> f32 {
    let Some(q) = four_sides(&hull(mask)) else { return 0. };
    let short = (0..4).map(|i| far(q[i], q[(i + 1) % 4])).fold(f32::MAX, f32::min);
    if short < 20. || lean(&q) > 4. {
        return 0.;
    }
    let (mut both, mut either) = (0u32, 0u32);
    for y in 0..mask.h {
        for x in 0..mask.w {
            let (a, b) = (inside(&q, (x as f32 + 0.5, y as f32 + 0.5)), mask.at(x, y));
            both += u32::from(a && b);
            either += u32::from(a || b);
        }
    }
    both as f32 / either.max(1) as f32
}

fn far(a: Pt, b: Pt) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn cut(mask: &Map<bool>, deep: usize, out: &mut Vec<Map<bool>>) -> bool {
    if fits(mask) > GOOD {
        out.push(mask.clone());
        return true;
    }
    if deep == 0 {
        return false;
    }
    let shape = outline(mask);
    if shape.len() > 40 {
        return false;
    }
    let mut tried: Vec<(f32, Vec<Map<bool>>)> = vec![];
    for (from, way) in inward(&shape) {
        let parts = along(mask, from, way);
        if parts.len() > 1 {
            let best = parts.iter().map(fits).fold(0., f32::max);
            if best > GOOD {
                tried.push((best, parts));
            }
        }
    }
    tried.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, parts) in tried.into_iter().take(4) {
        let n = out.len();
        if parts.iter().all(|p| cut(p, deep - 1, out)) {
            return true;
        }
        out.truncate(n);
    }
    false
}

/// The corners of the outline, clockwise.
fn outline(mask: &Map<bool>) -> Vec<Pt> {
    let on = |x: isize, y: isize| x >= 0 && y >= 0 && x < mask.w as isize && y < mask.h as isize && mask.at(x as usize, y as usize);
    let Some(i) = mask.v.iter().position(|v| *v) else { return vec![] };
    let start = ((i % mask.w) as isize, (i / mask.w) as isize);
    // Walk along the edges of the pixels, the mask always on the right.
    let (mut at, mut way) = (start, (1isize, 0isize));
    let mut walk = vec![];
    loop {
        walk.push((at.0 as f32, at.1 as f32));
        at = (at.0 + way.0, at.1 + way.1);
        if at == start || walk.len() > 8 * (mask.w + mask.h) {
            break;
        }
        // The pixels ahead on the left and on the right.
        let ahead = |side: isize| {
            let (sx, sy) = (-way.1 * side, way.0 * side);
            on(at.0 + (way.0 + sx - 1).div_euclid(2), at.1 + (way.1 + sy - 1).div_euclid(2))
        };
        way = match (ahead(-1), ahead(1)) {
            (true, _) => (way.1, -way.0),
            (false, true) => way,
            (false, false) => (-way.1, way.0),
        };
    }
    // Leave out what is only a stair in a slanted side.
    let n = walk.len();
    let half = (0..n).max_by(|a, b| far(walk[0], walk[*a]).total_cmp(&far(walk[0], walk[*b]))).unwrap_or(0);
    let mut keep = vec![false; n + 1];
    walk.push(walk[0]);
    let mut todo = vec![(0, half), (half, n)];
    while let Some((a, b)) = todo.pop() {
        (keep[a], keep[b]) = (true, true);
        let (p, q) = (walk[a], walk[b]);
        let l = far(p, q).max(1e-3);
        let off = |c: Pt| if l < 0.01 { far(p, c) } else { ((q.0 - p.0) * (c.1 - p.1) - (q.1 - p.1) * (c.0 - p.0)).abs() / l };
        if let Some(k) = (a + 1..b).max_by(|i, j| off(walk[*i]).total_cmp(&off(walk[*j]))).filter(|k| off(walk[*k]) > 1.15) {
            todo.extend([(a, k), (k, b)]);
        }
    }
    (0..n).filter(|i| keep[*i]).map(|i| walk[i]).collect()
}

/// Where the outline turns inwards, and both ways in which its sides would go on there.
fn inward(s: &[Pt]) -> Vec<(Pt, Pt)> {
    let n = s.len();
    let (mut out, mut there): (Vec<(Pt, Pt)>, Vec<Pt>) = (vec![], vec![]);
    for i in 0..n {
        let (a, b, c) = (s[(i + n - 1) % n], s[i], s[(i + 1) % n]);
        let (l, k) = (far(a, b), far(b, c));
        let (u, v) = (((b.0 - a.0) / l, (b.1 - a.1) / l), ((b.0 - c.0) / k, (b.1 - c.1) / k));
        // The turn is to the left there.
        if u.0 * -v.1 - u.1 * -v.0 < -0.12 {
            there.push(b);
            if l > 7. {
                out.push((b, u));
            }
            if k > 7. {
                out.push((b, v));
            }
        }
    }
    // And straight from one such corner to another.
    for a in &there {
        out.extend(there.iter().filter(|b| far(*a, **b) > 1.).map(|b| (*a, ((b.0 - a.0) / far(*a, *b), (b.1 - a.1) / far(*a, *b)))));
    }
    out
}

/// Cut the mask from a point on in one direction, until it ends there.
fn along(mask: &Map<bool>, from: Pt, way: Pt) -> Vec<Map<bool>> {
    let mut m = mask.clone();
    let mut t = 0.5;
    loop {
        let (x, y) = (from.0 + way.0 * t, from.1 + way.1 * t);
        if x < 0. || y < 0. || x >= m.w as f32 || y >= m.h as f32 {
            break;
        }
        // At first it may run along the edge.
        if !mask.at(x as usize, y as usize) && t > 7. {
            break;
        }
        for (dx, dy) in [(0., 0.), (0.6, 0.), (-0.6, 0.), (0., 0.6), (0., -0.6)] {
            let (x, y) = (x + dx, y + dy);
            if x >= 0. && y >= 0. && x < m.w as f32 && y < m.h as f32 {
                m.v[y as usize * mask.w + x as usize] = false;
            }
        }
        t += 0.4;
    }
    let all = mask.v.iter().filter(|v| **v).count();
    let (list, runs) = patches(m.w, m.h, |y, row| row.copy_from_slice(m.row(y)));
    let mut out = vec![];
    for (k, _) in list.iter().enumerate().filter(|p| p.1.area as usize * 100 > all) {
        let mut one = Map::new(m.w, m.h, false);
        for r in runs.iter().filter(|r| r.patch == k as u32) {
            one.v[r.y as usize * m.w + r.from as usize..r.y as usize * m.w + r.to as usize].fill(true);
        }
        out.push(one);
    }
    out
}

/// Prints of one size that were pushed together in rows. The answer is roughly where each lies.
pub(super) struct Prints {
    /// A picture with about three dots for a millimetre.
    m: Map<Rgb>,
    f: f32,
    mm: f32,
}

impl Prints {
    pub fn new(p: &Picture) -> Self {
        let f = (p.dpi / 25.4 * 0.35).round().max(1.);
        Prints { m: smaller(p, f as usize), f, mm: p.dpi / 25.4 }
    }

    /// Rows and columns that would give prints of a usual shape, the fewest first.
    pub fn ways(&self, q: &Quad) -> Vec<(usize, usize)> {
        let (w, h) = ((far(q[0], q[1]) + far(q[3], q[2])) / 2. / self.mm, (far(q[1], q[2]) + far(q[0], q[3])) / 2. / self.mm);
        let mut out = vec![];
        for (n, k) in (1..=4).flat_map(|n| (1..=4).map(move |k| (n, k))) {
            let (a, b) = (w / n as f32, h / k as f32);
            if n * k > 1 && n * k <= 8 && a.min(b) > 40. && a.max(b) / a.min(b) < 1.68 {
                out.push((n, k));
            }
        }
        out.sort_by_key(|o| o.0 * o.1);
        out
    }

    /// Mostly pictures, not writing on paper.
    pub fn pictures(&self, q: &Quad) -> bool {
        let q = q.map(|c| (c.0 / self.f, c.1 / self.f));
        let (mut all, mut dark) = (0, 0);
        for y in (0..self.m.h).step_by(3) {
            for x in (0..self.m.w).step_by(3) {
                if inside(&q, (x as f32, y as f32)) {
                    let c = self.m.at(x, y);
                    all += 1;
                    dark += u32::from(light(c) < 190. || tint(c) > 30.);
                }
            }
        }
        dark * 100 > all * 35
    }

    /// The outer edge has a step at most of the places where the seams would reach it.
    pub fn stepped(&self, p: &Picture, q: &Quad, (n, k): (usize, usize)) -> bool {
        let (mut asked, mut found) = (0, 0);
        for side in 0..4 {
            let (a, b) = (q[side], q[(side + 1) % 4]);
            let parts = if side % 2 == 0 { n } else { k };
            if parts < 2 {
                continue;
            }
            let long = far(a, b);
            let way = ((b.0 - a.0) / long, (b.1 - a.1) / long);
            let one = long / parts as f32;
            // Where the edge runs in each part: how far outside the rough side at the start of the part, and its slope.
            let lines: Vec<Option<(f32, f32)>> = (0..parts)
                .map(|i| {
                    let t = one * (i as f32 + 0.05);
                    let mut hits = vec![];
                    let tried = edge(p, self.mm * 1.9, ((a.0 + way.0 * t, a.1 + way.1 * t), way.0, way.1, one * 0.9), &mut hits);
                    let l = line(&hits, 0.15 * self.mm)?;
                    let on = hits.iter().filter(|h| (l.0 + l.1 * h.0 - h.1).abs() < 0.15 * self.mm).count();
                    (tried > 20 && on * 10 > tried * 6).then_some(l)
                })
                .collect();
            for w in lines.windows(2) {
                if let [Some(a), Some(b)] = w {
                    asked += 1;
                    // Both lines at the seam.
                    let step = (a.0 + a.1 * one * 0.95) - (b.0 - b.1 * one * 0.05);
                    found += u32::from(step.abs() > 0.3 * self.mm || (a.1 - b.1).abs() > 0.004);
                }
            }
        }
        asked > 0 && found * 2 >= asked
    }

    /// How strongly the picture changes here, going across.
    fn change(&self, x: f32, y: f32, upright: bool) -> f32 {
        let at = |d: isize| {
            let (x, y) = (x as isize, y as isize);
            if upright { self.m.near(x + d, y) } else { self.m.near(x, y + d) }
        };
        let apart = |a: Rgb, b: Rgb| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0., f32::max);
        // A step, or a thin line.
        apart(at(-1), at(1)).max(apart(at(0), at(-2)).min(apart(at(0), at(2))))
    }

    /// The line near this one along which the picture changes almost everywhere.
    fn seam(&self, a: Pt, b: Pt, outer: Option<f32>) -> Option<(Pt, Pt)> {
        let upright = (b.0 - a.0).abs() < (b.1 - a.1).abs();
        let mm = self.mm / self.f;
        let (most, long) = ((6. * mm) as i32, far(a, b));
        let turn = (0.055 * long) as i32;
        let mut best: Option<(f32, (Pt, Pt))> = None;
        for d in -most..=most {
            for s in -turn..=turn {
                let (u, v) = (d as f32 - s as f32 / 2., d as f32 + s as f32 / 2.);
                let add = |c: Pt, o: f32| if upright { (c.0 + o, c.1) } else { (c.0, c.1 + o) };
                let (p, q) = (add(a, u), add(b, v));
                const N: usize = 48;
                let on = (0..N)
                    .filter(|i| {
                        let t = 0.02 + 0.96 * *i as f32 / (N - 1) as f32;
                        let (x, y) = (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
                        [-0.5, 0.5].iter().any(|o| self.change(add((x, y), *o).0, add((x, y), *o).1, upright) > 7.)
                    })
                    .count() as f32
                    / N as f32;
                if on < 0.84 {
                    continue;
                }
                // The edge of a printed picture is shorter than that of its paper, and lies further inside.
                let score = match outer {
                    Some(out) => on + 0.1 * out * d as f32 / most as f32,
                    None => on - 0.05 * d.abs() as f32 / most as f32,
                };
                if best.is_none_or(|b| score > b.0) {
                    best = Some((score, (p, q)));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Four rough corners for each print, in dots of the full picture.
    pub fn cells(&self, q: &Quad, (n, k): (usize, usize)) -> Option<Vec<Quad>> {
        let q = q.map(|c| (c.0 / self.f, c.1 / self.f));
        let mix = |a: Pt, b: Pt, t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let at = |i: usize, j: usize| mix(mix(q[0], q[1], i as f32 / n as f32), mix(q[3], q[2], i as f32 / n as f32), j as f32 / k as f32);
        let mut out = vec![];
        for (i, j) in (0..k).flat_map(|j| (0..n).map(move |i| (i, j))) {
            let c = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            // Which way is outside, for the sides that have nothing beside them.
            let top = self.seam(c[0], c[1], (j == 0).then_some(-1.))?;
            let right = self.seam(c[1], c[2], (i + 1 == n).then_some(1.))?;
            let bottom = self.seam(c[3], c[2], (j + 1 == k).then_some(1.))?;
            let left = self.seam(c[0], c[3], (i == 0).then_some(-1.))?;
            let c = [meet(left, top)?, meet(top, right)?, meet(right, bottom)?, meet(bottom, left)?];
            out.push(c.map(|c| (c.0 * self.f, c.1 * self.f)));
        }
        Some(out)
    }

    /// Prints of one size, each with square corners. Where one looks larger or smaller than the others, its seam was
    /// measured at its neighbour's edge, and is moved to where it must be.
    pub fn alike(&self, all: &mut [Quad], (n, k): (usize, usize)) -> bool {
        // `side`: 1 for the width, between left and right, 0 for the height.
        let size = |q: &Quad, side: usize| if side == 1 { (far(q[0], q[1]) + far(q[3], q[2])) / 2. } else { (far(q[1], q[2]) + far(q[0], q[3])) / 2. };
        let middle = [0, 1].map(|side| {
            let mut v: Vec<f32> = all.iter().map(|q| size(q, side)).collect();
            v.sort_by(f32::total_cmp);
            v[(v.len() - 1) / 2]
        });
        if all.iter().any(|q| lean(q) > 1. || (0..2).any(|s| (size(q, s) - middle[s]).abs() > 6. * self.mm)) {
            return false;
        }
        for (c, q) in all.iter_mut().enumerate() {
            let (i, j) = (c % n, c / n);
            for side in 0..2 {
                let more = middle[side] - size(q, side);
                let (at, of) = if side == 1 { (i, n) } else { (j, k) };
                if more.abs() < 0.6 * self.mm || of < 2 || (at > 0 && at + 1 < of) {
                    continue;
                }
                // The corners on the inner side, and those across from them.
                let pairs = match (side, at == 0) {
                    (1, true) => [(1, 0), (2, 3)],
                    (1, false) => [(0, 1), (3, 2)],
                    (_, true) => [(3, 0), (2, 1)],
                    (_, false) => [(0, 3), (1, 2)],
                };
                for (a, b) in pairs {
                    let l = far(q[a], q[b]);
                    q[a] = (q[a].0 + (q[a].0 - q[b].0) / l * more, q[a].1 + (q[a].1 - q[b].1) / l * more);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(list: &[Quad]) -> Map<bool> {
        let v = (0..200 * 250).map(|i| list.iter().any(|q| inside(q, ((i % 200) as f32 + 0.5, (i / 200) as f32 + 0.5)))).collect();
        Map { w: 200, h: 250, v }
    }

    #[test]
    fn two_that_touch_are_cut_apart() {
        let a = [(20., 20.), (120., 25.), (117., 95.), (17., 90.)];
        let b = [(60., 97.), (160., 91.), (164., 161.), (64., 167.)];
        assert_eq!(outline(&boxes(&[a])).len(), 4);
        assert_eq!(apart(&boxes(&[a, b])).len(), 2);
        let c = [(30., 166.), (130., 166.), (130., 236.), (30., 236.)];
        assert_eq!(apart(&boxes(&[a, b, c])).len(), 3);
    }

    #[test]
    fn one_thing_stays_one() {
        assert!(apart(&boxes(&[[(20., 20.), (120., 25.), (117., 95.), (17., 90.)]])).is_empty());
        // An envelope with its flap open.
        assert!(apart(&boxes(&[[(20., 60.), (150., 60.), (150., 150.), (20., 150.)], [(70., 20.), (100., 20.), (150., 60.), (20., 60.)]])).is_empty());
    }
}
