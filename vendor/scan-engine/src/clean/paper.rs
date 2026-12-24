//! Finding the paper on the glass, or on a table in front of a phone.
//!
//! The picture is made very small, so that noise and the grain of a table vanish. Neighbours that hardly
//! differ grow together into regions; the paper is a region with straight sides, or something with
//! straight sides that a region surrounds. This is tried with several limits for "hardly", because a
//! white sheet under a white lid and a sheet on a wooden table need different ones. The sides that come
//! out are then measured again on the full picture.
//!
//! In a photo a hard shadow may cut the sheet in two. It makes the paper darker, but hardly changes its
//! colour, so photos are also searched by colour alone.

use super::fold::{Fold, fold};
use super::map::{Map, Rgb, light, part_way, patches, smaller};
use super::split::{Prints, apart};
use crate::{Picture, parallel};

pub(crate) type Pt = (f32, f32);
/// Top left, top right, bottom right, bottom left.
pub(crate) type Quad = [Pt; 4];

pub(crate) const fn whole(w: f32, h: f32) -> Quad {
    [(0., 0.), (w, 0.), (w, h), (0., h)]
}

/// What was found, in pixels of the picture.
#[derive(Default)]
pub(crate) struct Found {
    /// One sheet, or several things. Empty: nothing with clear edges, so everything is the page.
    pub things: Vec<Thing>,
    /// It is an open book, and this is its fold in the small picture, with so many pixels for a step.
    pub fold: Option<(Fold, usize)>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Thing {
    /// Square corners, unless it was photographed from an angle.
    pub quad: Quad,
    /// The edges that were really seen: top, right, bottom, left. The others lie where the picture ends,
    /// and perhaps beyond.
    pub seen: [bool; 4],
    /// The one side that is not on the photo. Where it runs was worked out from the other three.
    pub cut: Option<usize>,
}

/// About this many steps along the longer side of the small picture.
const STEPS: usize = 250;
/// The distance between a phone's lens and the picture, for a picture whose longer side is 1.
const LENS: f32 = 0.75;

/// The fold of a book, if that is what lies on the glass.
pub(crate) fn folded(p: &Picture) -> Option<(Fold, usize)> {
    let f = (p.width.max(p.height) as usize).div_ceil(STEPS).max(1);
    if photographed(p) { None } else { fold(&smaller(p, f), p.dpi / 25.4 / f as f32).map(|k| (k, f)) }
}

pub(crate) fn search(p: &Picture) -> Found {
    let f = (p.width.max(p.height) as usize).div_ceil(STEPS).max(1);
    let m = smaller(p, f);
    if m.w < 24 || m.h < 24 {
        return Found::default();
    }
    const LIMITS: [f32; 6] = [1.4, 2.4, 4., 7., 12., 20.];
    // For the colours in a photo.
    const TINTS: [f32; 3] = [2., 4., 8.];
    let photo = photographed(p);
    let folded = if photo { None } else { fold(&m, p.dpi / 25.4 / f as f32) };
    let m = folded.as_ref().map_or(m.clone(), |k| k.flat(&m));
    let fold = folded.as_ref();
    let tint = (photo && p.colour).then(|| tints(&m));
    let sets = parallel::map(LIMITS.len() + tint.as_ref().map_or(0, |_| TINTS.len()), |i| {
        let r = match (&tint, i.checked_sub(LIMITS.len())) {
            (Some(t), Some(i)) => by_tint(t, TINTS[i]),
            _ => regions(&m, LIMITS[i]),
        };
        let c = candidates(&m, &r, photo);
        (r, c)
    });
    let mut all: Vec<&Rough> = sets.iter().flat_map(|s| &s.1).collect();
    let open = |c: &Rough| c.open.iter().filter(|o| **o).count();
    // On a pale table the sheet and a part of the table may run together. Such a thing is larger than the sheet,
    // but reaches the ends of the photo. And what is darker than its surroundings may be printed on the sheet.
    let score = |c: &Rough| if photo { c.score * 0.6f32.powi(open(c) as i32) * if c.rise < 0. { 0.5 } else { 1. } } else { c.score };
    all.sort_by(|a, b| score(b).total_cmp(&score(a)));
    // The larger ones first; what lies inside another is a part of it.
    let mut taken = Map::new(m.w, m.h, false);
    let mut keep: Vec<&Rough> = vec![];
    for c in all.iter().filter(|c| open(c) < 3) {
        let n = c.mask.v.iter().filter(|v| **v).count();
        let over = c.mask.v.iter().zip(&taken.v).filter(|(a, b)| **a && **b).count();
        if over * 10 < n {
            taken.v.iter_mut().zip(&c.mask.v).for_each(|(t, v)| *t |= v);
            keep.push(c);
        }
    }
    // What ends at the fold of a book is a page, even if it reaches the end of the glass on all other sides.
    // Of those take the one with most edges to see. What lies on it is printed there.
    let page = |r: &Rough| fold.and_then(|k| k.page(&r.quad));
    let room = fold.map_or([false; 2], |k| k.room(m.w, m.h, 30. * p.dpi / 25.4 / f as f32));
    let edges = |t: &Thing| t.seen.iter().filter(|s| **s).count();
    for side in (0..2).filter(|i| room[*i]) {
        if keep.iter().any(|k| page(k) == Some(side)) {
            continue;
        }
        let wide = all.iter().filter(|c| open(c) == 3 && c.area > 0.1 && page(c) == Some(side)).take(6);
        if let Some(best) = wide.map(|c| (edges(&measure(p, c, f as f32, fold, false)), *c)).reduce(|a, b| if b.0 > a.0 { b } else { a }) {
            let on = |k: &Rough| k.mask.v.iter().zip(&best.1.mask.v).filter(|(a, b)| **a && **b).count() * 2 > k.mask.v.iter().filter(|v| **v).count();
            keep.retain(|k| !on(k));
            keep.push(best.1);
            taken.v.iter_mut().zip(&best.1.mask.v).for_each(|(t, v)| *t |= v);
        }
    }
    // On a dark table only what is brighter counts; the rest is the grain of the wood.
    if let Some(rise) = keep.first().map(|k| k.rise).filter(|r| *r > 30.) {
        keep.retain(|k| k.rise > rise * 0.3);
    }
    // On a photo the table goes on to the ends of the picture, and a sheet on it does not. If it does, it is
    // still the best thing there, brighter than the table, and reaches one end only, or two in a corner.
    let sheet = |k: &Rough| k.rise > 3. && (open(k) == 0 || k.area > 0.15 && !(k.open[0] && k.open[2] || k.open[1] && k.open[3]));
    if let Some(best) = keep.iter().find(|k| photo && sheet(k)).copied() {
        if open(best) == 0 {
            let rise = keep.iter().filter(|k| open(k) == 0).map(|k| k.rise).fold(0., f32::max);
            keep.retain(|k| open(k) == 0 && k.rise > rise * 0.3);
        } else {
            keep = vec![best];
        }
    }
    let whole = joined(&m, &keep);
    if let Some(w) = &whole {
        keep = vec![w];
    }
    // Dark things on something bright may be boxes and photos on a page that covers the whole glass. Then
    // there is writing around them. Around real things there is only the lid.
    if keep.iter().any(|k| k.rise < if photo { 40. } else { 6. }) && written_around(&sets[3].0, &taken) {
        keep.clear();
    }
    let mut things: Vec<Thing> = keep.iter().map(|r| measure(p, r, f as f32, fold, !photo && keep.len() > 1)).collect();
    // A sheet as large as the glass touches its ends on most sides. Take the one with most edges to see.
    // In a photo that would be the table under a sheet.
    let on_table = photo && matches!(keep[..], [k] if sheet(k) && k.area > 0.08);
    if !(on_table || keep.len() == 1 && keep[0].area > 0.6 || keep.iter().any(|k| page(k).is_some())) {
        let mut tried: Vec<Quad> = vec![];
        let mut best: Option<Thing> = None;
        for c in all.iter().filter(|c| c.area > 0.6 && c.fits > 0.95 && open(c) >= 3) {
            if tried.len() == 4 || tried.iter().any(|q| (0..4).all(|i| (q[i].0 - c.quad[i].0).abs() < 0.7 && (q[i].1 - c.quad[i].1).abs() < 0.7)) {
                continue;
            }
            tried.push(c.quad);
            let t = measure(p, c, f as f32, fold, false);
            if edges(&t) > best.as_ref().map_or(0, edges) {
                best = Some(t);
            }
        }
        things = best.map_or(things, |b| vec![b]);
    }
    if things.is_empty()
        && let Some(r) = by_shadow(&m)
    {
        things = vec![measure(p, &r, f as f32, fold, false)];
    }
    // A fold has a page on both sides, or it lies at the end of the glass. If only one was found, keep everything.
    let there = [0, 1].map(|side| keep.iter().any(|k| page(k) == Some(side)));
    if there != [false; 2] && (0..2).any(|i| room[i] && !there[i]) {
        things.clear();
    }
    if !photo && fold.is_none() && !things.is_empty() {
        let prints = Prints::new(p);
        things = things.iter().flat_map(|t| pushed_together(p, &prints, t, f as f32, 3)).collect();
    }
    // As people read: rows from the top, each from the left.
    let mid = |t: &Thing| (t.quad.iter().map(|c| c.0).sum::<f32>() / 4., t.quad.iter().map(|c| c.1).sum::<f32>() / 4.);
    let high = |t: &Thing| (t.quad[3].1 + t.quad[2].1 - t.quad[0].1 - t.quad[1].1) / 2.;
    things.sort_by(|a, b| mid(a).1.total_cmp(&mid(b).1));
    let mut from = 0;
    while from < things.len() {
        let (y, h) = (mid(&things[from]).1, high(&things[from]));
        let to = from + things[from..].iter().take_while(|t| mid(t).1 - y < h.min(high(t)) * 0.4).count().max(1);
        things[from..to].sort_by(|a, b| mid(a).0.total_cmp(&mid(b).0));
        from = to;
    }
    Found { things, fold: folded.map(|k| (k, f)) }
}

/// Prints lying side by side without a gap look like one thing. If that is what it is, give each of them.
fn pushed_together(p: &Picture, prints: &Prints, t: &Thing, f: f32, deep: usize) -> Vec<Thing> {
    if deep > 0 && prints.pictures(&t.quad) {
        for way in prints.ways(&t.quad) {
            if !prints.stepped(p, &t.quad, way) {
                continue;
            }
            let Some(cells) = prints.cells(&t.quad, way) else { continue };
            let mut all: Vec<Thing> = cells
                .iter()
                .map(|q| {
                    let r = Rough { quad: q.map(|c| (c.0 / f, c.1 / f)), area: 0., fits: 1., score: 0., rise: 0., open: [false; 4], mask: Map::new(1, 1, true) };
                    measure(p, &r, f, None, true)
                })
                .collect();
            let mut quads: Vec<Quad> = all.iter().map(|t| t.quad).collect();
            if all.iter().all(|t| t.seen.iter().filter(|s| **s).count() >= 3) && prints.alike(&mut quads, way) {
                all.iter_mut().zip(quads).for_each(|(t, q)| t.quad = q);
                return all.iter().flat_map(|t| pushed_together(p, prints, t, f, deep - 1)).collect();
            }
        }
    }
    vec![*t]
}

/// A hard shadow can cut a sheet into two parts that touch. Together they have four straight sides again.
fn joined(m: &Map<Rgb>, keep: &[&Rough]) -> Option<Rough> {
    if keep.len() < 2 || keep.len() > 4 || keep.iter().any(|k| k.rise < 30.) {
        return None;
    }
    let mut all = Map::new(m.w, m.h, false);
    for k in keep {
        all.v.iter_mut().zip(&k.mask.v).for_each(|(a, b)| *a |= b);
    }
    // Close the narrow gap along the shadow.
    let near = |a: &Map<bool>, want: bool| {
        let mut o = a.clone();
        for y in 0..a.h as isize {
            for x in 0..a.w as isize {
                if (-2..=2).any(|j| (-2..=2).any(|i| a.near(x + i, y + j) == want)) {
                    o.v[y as usize * a.w + x as usize] = want;
                }
            }
        }
        o
    };
    let closed = filled(&near(&near(&all, true), false), false);
    let sum: f32 = keep.iter().map(|k| k.area).sum();
    let (list, _) = patches(m.w, m.h, |y, row| row.copy_from_slice(closed.row(y)));
    straight(m, closed).filter(|j| list.len() == 1 && j.fits > 0.95 && j.area < sum * 1.12)
}

/// Whether many small marks lie outside the things that were found.
fn written_around(r: &Regions, taken: &Map<bool>) -> bool {
    let (w, h) = (taken.w, taken.h);
    let near = |x: usize, y: usize| (0..9).any(|k| taken.near(x as isize + (k % 3 - 1) * 3, y as isize + (k / 3 - 1) * 3));
    let (mut outside, mut busy) = (0, 0);
    for y in 3..h - 3 {
        for x in 3..w - 3 {
            if near(x, y) {
                continue;
            }
            outside += 1;
            let n = r.name.at(x, y) as usize;
            busy += u32::from((r.area[n] as f32) < (w * h) as f32 * 0.004 && r.ends[n] == [0; 4]);
        }
    }
    busy > 25 && busy as f32 > outside as f32 * 0.008
}

/// A thing as the small picture shows it.
#[derive(Clone, Debug)]
struct Rough {
    quad: Quad,
    /// Share of the picture.
    area: f32,
    /// How well it fills its four sides, 1: exactly.
    fits: f32,
    score: f32,
    /// How much brighter it is than what lies around it.
    rise: f32,
    /// This side is where the picture ends.
    open: [bool; 4],
    mask: Map<bool>,
}

struct Regions {
    name: Map<u32>,
    area: Vec<u32>,
    /// How many of its pixels lie on the left, top, right and bottom end of the picture.
    ends: Vec<[u32; 4]>,
}

fn step(a: Rgb, b: Rgb) -> f32 {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).max((a[2] - b[2]).abs())
}

/// The colours without their brightness, which is all that a shadow changes.
fn tints(m: &Map<Rgb>) -> Map<Rgb> {
    m.to(|c| {
        let k = 128. / light(c).max(24.);
        c.map(|v| v * k)
    })
}
/// Regions of one colour. Pixels on an edge have something of both sides, and along a slanted edge they lead
/// from one to the other in tiny steps. So they are left out at first, and then go to the side they are more
/// like.
fn by_tint(t: &Map<Rgb>, limit: f32) -> Regions {
    let mut inner = t.clone();
    let mut edge = vec![];
    for y in 0..t.h as isize {
        for x in 0..t.w as isize {
            if step(t.near(x - 1, y), t.near(x + 1, y)).max(step(t.near(x, y - 1), t.near(x, y + 1))) > 7. {
                let i = y as usize * t.w + x as usize;
                // Nothing is near to "not a number".
                inner.v[i] = [f32::NAN; 3];
                edge.push(i);
            }
        }
    }
    let mut r = regions(&inner, limit);
    let mine: Vec<u32> = edge
        .iter()
        .map(|i| {
            let (x, y) = ((i % t.w) as isize, (i / t.w) as isize);
            let near = (0..25).map(|k| (x + k % 5 - 2, y + k / 5 - 2)).filter(|n| !inner.near(n.0, n.1)[0].is_nan());
            near.min_by(|a, b| step(t.v[*i], t.near(a.0, a.1)).total_cmp(&step(t.v[*i], t.near(b.0, b.1)))).map_or(r.name.v[*i], |n| r.name.near(n.0, n.1))
        })
        .collect();
    for (i, n) in edge.into_iter().zip(mine) {
        r.area[n as usize] += 1;
        r.name.v[i] = n;
    }
    r
}

/// Join neighbours that differ less than the limit.
fn regions(m: &Map<Rgb>, limit: f32) -> Regions {
    let mut parent: Vec<u32> = (0..m.v.len() as u32).collect();
    fn root(p: &mut [u32], mut i: u32) -> u32 {
        while p[i as usize] != i {
            p[i as usize] = p[p[i as usize] as usize];
            i = p[i as usize];
        }
        i
    }
    let mut join = |a: usize, b: usize| {
        let (p, q) = (root(&mut parent, a as u32), root(&mut parent, b as u32));
        parent[p.max(q) as usize] = p.min(q);
    };
    for y in 0..m.h {
        for x in 0..m.w {
            let i = y * m.w + x;
            if x > 0 && step(m.v[i], m.v[i - 1]) <= limit {
                join(i, i - 1);
            }
            if y > 0 && step(m.v[i], m.v[i - m.w]) <= limit {
                join(i, i - m.w);
            }
        }
    }
    let mut r = Regions { name: Map::new(m.w, m.h, 0), area: vec![], ends: vec![] };
    let mut names = vec![u32::MAX; m.v.len()];
    for y in 0..m.h {
        for x in 0..m.w {
            let i = y * m.w + x;
            let t = root(&mut parent, i as u32) as usize;
            if names[t] == u32::MAX {
                names[t] = r.area.len() as u32;
                r.area.push(0);
                r.ends.push([0; 4]);
            }
            let n = names[t] as usize;
            r.name.v[i] = n as u32;
            r.area[n] += 1;
            for (k, on) in [x == 0, y == 0, x + 1 == m.w, y + 1 == m.h].into_iter().enumerate() {
                r.ends[n][k] += u32::from(on);
            }
        }
    }
    r
}

/// Everything that is not reached from outside without crossing the mask. `cut`: the mask may be a sheet that
/// goes on beyond the picture, and so may a photo printed on it. What lies between two parts of the mask at the
/// same end of the picture then belongs to it.
fn filled(mask: &Map<bool>, cut: bool) -> Map<bool> {
    let (w, h) = (mask.w, mask.h);
    let mut out = Map::new(w, h, true);
    let mut todo: Vec<usize> = vec![];
    let ends: [(usize, &dyn Fn(usize) -> usize); 4] = [(w, &|x| x), (w, &|x| (h - 1) * w + x), (h, &|y| y * w), (h, &|y| y * w + w - 1)];
    for (n, at) in ends {
        let (a, b) = match ((0..n).find(|i| mask.v[at(*i)]), (0..n).rfind(|i| mask.v[at(*i)])) {
            (Some(a), Some(b)) if cut => (a, b),
            _ => (n, n),
        };
        todo.extend((0..n).filter(|i| *i < a || *i > b).map(at));
    }
    while let Some(i) = todo.pop() {
        if mask.v[i] || !out.v[i] {
            continue;
        }
        out.v[i] = false;
        let (x, y) = (i % w, i / w);
        if x > 0 {
            todo.push(i - 1);
        }
        if x + 1 < w {
            todo.push(i + 1);
        }
        if y > 0 {
            todo.push(i - w);
        }
        if y + 1 < h {
            todo.push(i + w);
        }
    }
    out
}

/// Everything with four straight sides at this limit.
fn candidates(m: &Map<Rgb>, r: &Regions, photo: bool) -> Vec<Rough> {
    let all = m.v.len() as f32;
    let mut found = vec![];
    for n in 0..r.area.len() {
        if (r.area[n] as f32) < all * 0.012 {
            continue;
        }
        let mine = Map { w: m.w, h: m.h, v: r.name.v.iter().map(|k| *k == n as u32).collect() };
        let e = r.ends[n];
        let around = [e[0] as f32 / m.h as f32, e[1] as f32 / m.w as f32, e[2] as f32 / m.h as f32, e[3] as f32 / m.w as f32].iter().all(|s| *s > 0.6);
        found.extend(straight(m, filled(&mine, photo)));
        if !around {
            continue;
        }
        // The lid, or a sheet that covers the whole glass. What lies on it?
        let (list, runs) = patches(m.w, m.h, |y, row| {
            for (o, i) in row.iter_mut().zip(mine.row(y)) {
                *o = !i;
            }
        });
        for (k, p) in list.iter().enumerate() {
            if (p.area as f32) < all * 0.008 || p.w() < 10 || p.h() < 10 {
                continue;
            }
            let mut one = Map::new(m.w, m.h, false);
            for run in runs.iter().filter(|r| r.patch == k as u32) {
                one.v[run.y as usize * m.w + run.from as usize..run.y as usize * m.w + run.to as usize].fill(true);
            }
            let one = filled(&one, photo);
            let alone = straight(m, one.clone());
            // Several things that touch? All of them, or none.
            let parts = if photo || alone.as_ref().is_some_and(|a| a.fits > 0.97) { vec![] } else { apart(&one) };
            let parts: Option<Vec<Rough>> = parts.into_iter().map(|a| straight(m, a).map(|r| Rough { score: r.area, ..r })).collect();
            match parts.filter(|p| !p.is_empty()) {
                Some(parts) => found.extend(parts),
                None => found.extend(alone),
            }
        }
    }
    found
}

/// Whether a filled mask is a sheet: four straight sides with something else behind them.
fn straight(m: &Map<Rgb>, mask: Map<bool>) -> Option<Rough> {
    let quad = four_sides(&hull(&mask))?;
    let (w, h) = (m.w as f32, m.h as f32);
    let long = |a: Pt, b: Pt| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    let sides: [f32; 4] = std::array::from_fn(|i| long(quad[i], quad[(i + 1) % 4]));
    if sides.iter().any(|s| *s < 11.) || quad.iter().any(|c| c.0 < -w * 0.15 || c.0 > w * 1.15 || c.1 < -h * 0.15 || c.1 > h * 1.15) {
        return None;
    }
    // How well the mask fills its four sides, as far as they lie on the picture.
    let (mut both, mut either, mut n) = (0u32, 0u32, 0u32);
    for y in 0..m.h {
        for x in 0..m.w {
            let q = inside(&quad, (x as f32 + 0.5, y as f32 + 0.5));
            let k = mask.at(x, y);
            both += u32::from(q && k);
            either += u32::from(q || k);
            n += u32::from(k);
        }
    }
    let fits = both as f32 / either.max(1) as f32;
    if fits < 0.9 {
        return None;
    }
    // The shades on both sides of each edge.
    let (mut seen, mut asked, mut open) = (0., 0., [false; 4]);
    let (mut rise, mut pairs) = (0., 0.);
    for i in 0..4 {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        let (dx, dy) = ((b.0 - a.0) / sides[i], (b.1 - a.1) / sides[i]);
        let (mut good, mut all, mut out) = (0, 0, 0);
        for k in 0..24 {
            let t = sides[i] * (0.06 + 0.88 * k as f32 / 23.);
            let at = |far: f32| {
                let (x, y) = (a.0 + dx * t + dy * far, a.1 + dy * t - dx * far);
                (x >= 0. && y >= 0. && x < w && y < h).then(|| m.at(x as usize, y as usize))
            };
            all += 1;
            // Just outside may lie in the shadow of the edge.
            let (Some(o), Some(i)) = (at(2.6), at(-1.8)) else {
                out += 1;
                continue;
            };
            // White on white shows no more than that shadow.
            let line = [-0.6, 0.2, 1.].iter().filter_map(|f| at(*f)).any(|c| step(c, o) > 1.8 && step(c, i) > 1.8);
            good += u32::from(line || step(o, i) > 1.6);
            rise += light(i) - light(o);
            pairs += 1.;
        }
        open[i] = out * 2 > all;
        if !open[i] {
            asked += sides[i];
            seen += sides[i] * good as f32 / (all - out) as f32;
        }
    }
    let area = n as f32 / m.v.len() as f32;
    // A sheet as large as the glass may have no edge to look at.
    let seen = if asked > 0. { seen / asked } else { 0.8 };
    if seen < 0.72 || (asked == 0. && (area < 0.6 || fits < 0.95)) {
        return None;
    }
    // A sheet with a strip of the table is larger than the sheet, but fits its four sides less well.
    Some(Rough { quad, area, fits, score: area * fits * fits * seen, rise: if pairs > 0. { rise / pairs } else { 0. }, open, mask })
}

pub(crate) fn inside(q: &Quad, p: Pt) -> bool {
    (0..4).all(|i| {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) >= -1e-3
    })
}

/// The rubber band around a mask, clockwise as seen on the page.
pub(super) fn hull(mask: &Map<bool>) -> Vec<Pt> {
    let mut pts: Vec<Pt> = vec![];
    for y in 0..mask.h {
        let row = mask.row(y);
        if let (Some(a), Some(b)) = (row.iter().position(|v| *v), row.iter().rposition(|v| *v)) {
            for x in [a, b + 1] {
                pts.push((x as f32, y as f32));
                pts.push((x as f32, y as f32 + 1.));
            }
        }
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pts.dedup();
    let cross = |o: Pt, a: Pt, b: Pt| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let half = |list: &mut dyn Iterator<Item = Pt>| {
        let mut h: Vec<Pt> = vec![];
        for p in list {
            while h.len() >= 2 && cross(h[h.len() - 2], h[h.len() - 1], p) <= 0. {
                h.pop();
            }
            h.push(p);
        }
        h.pop();
        h
    };
    let mut out = half(&mut pts.iter().copied());
    out.extend(half(&mut pts.iter().rev().copied()));
    out
}

/// How many degrees the corners differ from square ones, at the most.
pub(crate) fn lean(q: &Quad) -> f32 {
    (0..4)
        .map(|i| {
            let (a, b, c) = (q[(i + 3) % 4], q[i], q[(i + 1) % 4]);
            let (u, v) = ((b.1 - a.1).atan2(b.0 - a.0), (c.1 - b.1).atan2(c.0 - b.0));
            let d = (v - u).to_degrees().rem_euclid(360.);
            (d - 90.).abs()
        })
        .fold(0., f32::max)
}

/// Whether the picture comes from a camera. Photos do not say how large things are in them, so
/// [`Picture::open`] takes them for as long as A4, which gives odd resolutions that no scanner has.
pub(crate) fn photographed(p: &Picture) -> bool {
    let guess = (p.width.max(p.height) as f32 / 11.7).clamp(50., 1200.).round();
    p.dpi == guess && ![75., 100., 150., 200., 240., 300., 400., 600., 1200.].contains(&guess)
}

/// Whether the light on a page is uneven, as under a lamp. On a scanner the bare paper has one shade
/// almost everywhere.
pub(crate) fn uneven(p: &Picture, q: &Quad) -> bool {
    let f = (p.width.max(p.height) as usize).div_ceil(STEPS).max(1);
    let m = smaller(p, f);
    let way = super::warp::Way::new(1., 1., q);
    let mut shades = vec![];
    const N: usize = 9;
    for j in 0..N {
        for i in 0..N {
            // The brighter part of each field of the page.
            let mut field: Vec<f32> = (0..49)
                .map(|k| {
                    let at = |a: usize, b: usize| 0.03 + 0.94 * (a as f32 + (b as f32 + 0.5) / 7.) / N as f32;
                    let c = way.at(at(i, k % 7), at(j, k / 7));
                    light(m.near((c.0 / f as f32) as isize, (c.1 / f as f32) as isize))
                })
                .collect();
            shades.push(part_way(&mut field, 0.8));
        }
    }
    let near = |s: f32| shades.iter().filter(|v| (*v / s.max(1.) - 1.).abs() < 0.02).count();
    let most = shades.iter().map(|s| near(*s)).max().unwrap_or(0);
    most * 100 < shades.len() * 45
}

/// Width divided by height of a page that was photographed from an angle. After Zhang and He,
/// "Whiteboard scanning and image enhancement", 2007: four corners of a rectangle also tell the
/// distance between lens and picture. But they tell it badly when the page was seen nearly from above, so
/// the second answer is for the usual lens of a phone.
pub(crate) fn shape(q: &Quad, w: f32, h: f32) -> [f32; 2] {
    let c = |p: Pt| [(p.0 - w / 2.) as f64, (p.1 - h / 2.) as f64, 1.];
    let (m1, m2, m3, m4) = (c(q[0]), c(q[1]), c(q[3]), c(q[2]));
    let k2 = dot(cross(m1, m4), m3) / dot(cross(m2, m4), m3);
    let k3 = dot(cross(m1, m4), m2) / dot(cross(m3, m4), m2);
    let n2: [f64; 3] = std::array::from_fn(|i| k2 * m2[i] - m1[i]);
    let n3: [f64; 3] = std::array::from_fn(|i| k3 * m3[i] - m1[i]);
    let long = w.max(h) as f64;
    // When two sides are nearly parallel the corners say little about the lens.
    let usual = LENS as f64 * long;
    let ff = -(n2[0] * n3[0] + n2[1] * n3[1]) / (n2[2] * n3[2]);
    let f = if ff.is_finite() && ff > (0.45 * long).powi(2) && ff < (2.5 * long).powi(2) { ff.sqrt() } else { usual };
    [f, usual].map(|f| {
        let size = |n: [f64; 3]| (n[0] * n[0] + n[1] * n[1]) / (f * f) + n[2] * n[2];
        let r = (size(n2) / size(n3)).sqrt() as f32;
        if r.is_finite() && (0.1..10.).contains(&r) { r } else { far_ratio(q) }
    })
}

fn far_ratio(q: &Quad) -> f32 {
    let far = |a: Pt, b: Pt| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    (far(q[0], q[1]) + far(q[3], q[2])) / (far(q[1], q[2]) + far(q[0], q[3])).max(1.)
}

pub(super) fn meet(a: (Pt, Pt), b: (Pt, Pt)) -> Option<Pt> {
    let (d, e) = ((a.1.0 - a.0.0, a.1.1 - a.0.1), (b.1.0 - b.0.0, b.1.1 - b.0.1));
    let k = d.0 * e.1 - d.1 * e.0;
    if k.abs() < 1e-6 * (d.0.abs() + d.1.abs()) * (e.0.abs() + e.1.abs()) {
        return None;
    }
    let t = ((b.0.0 - a.0.0) * e.1 - (b.0.1 - a.0.1) * e.0) / k;
    Some((a.0.0 + d.0 * t, a.0.1 + d.1 * t))
}

/// Leave out one side after the other, always the one whose neighbours lose the least by reaching over
/// it, until four are left.
pub(super) fn four_sides(hull: &[Pt]) -> Option<Quad> {
    let mut h = hull.to_vec();
    if h.len() < 4 {
        return None;
    }
    while h.len() > 4 {
        let n = h.len();
        let mut best: Option<(f32, usize, Pt)> = None;
        for i in 0..n {
            let (a, b, c, d) = (h[(i + n - 1) % n], h[i], h[(i + 1) % n], h[(i + 2) % n]);
            // The sides before and after the side b-c meet beyond it.
            let Some(p) = meet((a, b), (d, c)) else { continue };
            let ahead = (p.0 - b.0) * (b.0 - a.0) + (p.1 - b.1) * (b.1 - a.1) >= 0. && (p.0 - c.0) * (c.0 - d.0) + (p.1 - c.1) * (c.1 - d.1) >= 0.;
            if !ahead {
                continue;
            }
            let more = ((c.0 - b.0) * (p.1 - b.1) - (c.1 - b.1) * (p.0 - b.0)).abs() / 2.;
            if best.is_none_or(|o| more < o.0) {
                best = Some((more, i, p));
            }
        }
        let (_, i, p) = best?;
        h[i] = p;
        h.remove((i + 1) % n);
    }
    // Start with the side that runs to the right.
    let first = (0..4).max_by(|i, j| {
        let right = |i: usize| {
            let (a, b) = (h[i], h[(i + 1) % 4]);
            let l = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1e-6);
            (b.0 - a.0) / l
        };
        right(*i).total_cmp(&right(*j))
    })?;
    Some(std::array::from_fn(|i| h[(first + i) % 4]))
}

/// A white sheet under a lid of the same white. All there is to see is the thin shadow along one or two
/// of its edges; the others lie against the end of the glass.
fn by_shadow(m: &Map<Rgb>) -> Option<Rough> {
    let r = regions(m, 1.4);
    let lid = (0..r.area.len()).max_by_key(|n| r.area[*n])? as u32;
    if (r.area[lid as usize] as f32) < m.v.len() as f32 * 0.3 {
        return None;
    }
    let ink = r.name.to(|n| n != lid);
    let (w, h) = (m.w, m.h);
    // Coming from the end of the glass, the first thing met must be the shadow, almost everywhere.
    let side = |len: usize, deep: usize, at: &dyn Fn(usize, usize) -> bool| -> Option<(f32, f32)> {
        let hits: Vec<(f32, f32)> = (0..len).filter_map(|i| (2..deep * 2 / 5).find(|k| at(i, *k)).map(|k| (i as f32, k as f32))).collect();
        if hits.len() * 10 < len * 8 {
            return None;
        }
        let (a, b) = line(&hits, 1.2)?;
        let on = hits.iter().filter(|p| (a + b * p.0 - p.1).abs() < 1.2).count();
        (on * 100 > len * 82 && b.abs() < 0.2).then_some((a, b))
    };
    let right = side(h, w, &|i, k| ink.at(w - 1 - k, i));
    let bottom = side(w, h, &|i, k| ink.at(i, h - 1 - k));
    let left = side(h, w, &|i, k| ink.at(k, i));
    let top = side(w, h, &|i, k| ink.at(i, k));
    let n = [&right, &bottom, &left, &top].iter().filter(|s| s.is_some()).count();
    // Lines on all sides are a printed frame.
    if n == 0 || n > 2 || (left.is_some() && right.is_some()) || (top.is_some() && bottom.is_some()) {
        return None;
    }
    let (fw, fh) = (w as f32, h as f32);
    let (a, b) = left.unwrap_or((0., 0.));
    let l = ((a, 0.), (a + b * fh, fh));
    let (a, b) = right.unwrap_or((0., 0.));
    let g = ((fw - a, 0.), (fw - a - b * fh, fh));
    let (a, b) = top.unwrap_or((0., 0.));
    let t = ((0., a), (fw, a + b * fw));
    let (a, b) = bottom.unwrap_or((0., 0.));
    let u = ((0., fh - a), (fw, fh - a - b * fw));
    let quad = [meet(l, t)?, meet(t, g)?, meet(g, u)?, meet(u, l)?];
    let open = [top.is_none(), right.is_none(), bottom.is_none(), left.is_none()];
    Some(Rough { quad, area: 1., fits: 1., score: 0.5, rise: 0., open, mask: Map::new(1, 1, true) })
}

/// A straight line `y = a + b x` through most of the points, however wild the rest is.
pub(super) fn line(p: &[(f32, f32)], near: f32) -> Option<(f32, f32)> {
    if p.len() < 6 {
        return None;
    }
    let mut slopes = vec![];
    let n = p.len();
    for i in 0..n {
        for k in [n / 3, n / 2, n * 2 / 3] {
            let j = (i + k) % n;
            if (p[i].0 - p[j].0).abs() > 1e-3 {
                slopes.push((p[j].1 - p[i].1) / (p[j].0 - p[i].0));
            }
        }
    }
    let mut b = part_way(&mut slopes, 0.5);
    let mut rest: Vec<f32> = p.iter().map(|q| q.1 - b * q.0).collect();
    let mut a = part_way(&mut rest, 0.5);
    // Then the best line through those that are close.
    for round in 0..4 {
        let limit = near * [2.5, 1.6, 1., 1.][round];
        let (mut s, mut sx, mut sy, mut sxx, mut sxy) = (0f64, 0f64, 0f64, 0f64, 0f64);
        for q in p.iter().filter(|q| (a + b * q.0 - q.1).abs() < limit) {
            let (x, y) = (q.0 as f64, q.1 as f64);
            s += 1.;
            sx += x;
            sy += y;
            sxx += x * x;
            sxy += x * y;
        }
        let k = s * sxx - sx * sx;
        if s < 4. || k.abs() < 1e-6 {
            break;
        }
        b = ((s * sxy - sx * sy) / k) as f32;
        a = ((sy - b as f64 * sx) / s) as f32;
    }
    Some((a, b))
}

/// Measure the sides again on the full picture.
///
/// `flat`: it is known to lie on a glass, so its corners are square even if the light on it is uneven, as in a photo.
fn measure(p: &Picture, r: &Rough, f: f32, fold: Option<&Fold>, flat: bool) -> Thing {
    let (w, h) = (p.width as f32, p.height as f32);
    let q: Quad = r.quad.map(|c| (c.0 * f, c.1 * f));
    let near = (f * 0.12).max(1.);
    // For each side, where the edge was seen: how far along, and how far outside the rough side.
    let mut hits: [Vec<(f32, f32)>; 4] = std::array::from_fn(|_| vec![]);
    let along = |i: usize| {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let long = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt().max(1.);
        (a, (b.0 - a.0) / long, (b.1 - a.1) / long, long)
    };
    let mut lines: [Option<(Pt, Pt)>; 4] = [None; 4];
    let folds = std::array::from_fn::<_, 4, _>(|i| fold.and_then(|k| k.beside(r.quad[i], r.quad[(i + 1) % 4])).map(|c| (c.0 * f, c.1 * f)));
    for i in 0..4 {
        if folds[i].is_some() {
            continue;
        }
        let (a, dx, dy, long) = along(i);
        let tried = edge(p, f, (a, dx, dy, long), &mut hits[i]);
        let least = if r.open[i] { 60 } else { 45 };
        let Some((k, slope)) = line(&hits[i], near) else { continue };
        let on = hits[i].iter().filter(|p| (k + slope * p.0 - p.1).abs() < near).count();
        if tried >= 14 && on >= 12 && on * 100 >= tried * least {
            let at = |t: f32| {
                let far = k + slope * t;
                (a.0 + dx * t + dy * far, a.1 + dy * t - dx * far)
            };
            lines[i] = Some((at(0.), at(long)));
        }
    }
    // Is it square, as everything that lies flat on a glass? Each side tells how far it is turned.
    let angle = |l: (Pt, Pt), i: usize| {
        let a = (l.1.1 - l.0.1).atan2(l.1.0 - l.0.0) - i as f32 * std::f32::consts::FRAC_PI_2;
        (a + 3. * std::f32::consts::PI).rem_euclid(2. * std::f32::consts::PI) - std::f32::consts::PI
    };
    // If three sides agree, the fourth has followed something else for a part of its way, such as a shadow.
    let mut odd = None;
    if !photographed(p)
        && let [Some(a), Some(b), Some(c), Some(d)] = lines
    {
        let turned = [angle(a, 0), angle(b, 1), angle(c, 2), angle(d, 3)].map(f32::to_degrees);
        for i in 0..4 {
            let rest: [f32; 3] = std::array::from_fn(|k| turned[(i + 1 + k) % 4]);
            let (low, high) = rest.iter().fold((f32::MAX, f32::MIN), |s, a| (s.0.min(*a), s.1.max(*a)));
            if high - low < 0.3 && (turned[i] - (low + high) / 2.).abs() > 0.6 {
                odd = Some(i);
            }
        }
    }
    let ends: [(Pt, Pt); 4] = [((0., 0.), (w, 0.)), ((w, 0.), (w, h)), ((w, h), (0., h)), ((0., h), (0., 0.))];
    // Nothing to see at the end of the picture: the sheet goes on to it.
    let rough = |i: usize| if r.open[i] { ends[i] } else { (q[i], q[(i + 1) % 4]) };
    let seen = lines.map(|l| l.is_some());
    let corners = |s: &[(Pt, Pt); 4]| -> Option<Quad> { Some([meet(s[3], s[0])?, meet(s[0], s[1])?, meet(s[1], s[2])?, meet(s[2], s[3])?]) };
    let sharp = corners(&std::array::from_fn(|i| lines[i].unwrap_or(rough(i)))).unwrap_or(q);
    let long = |l: (Pt, Pt)| ((l.0.0 - l.1.0).powi(2) + (l.0.1 - l.1.1).powi(2)).sqrt();
    let turned: Vec<(f32, f32)> = (0..4).filter(|i| odd != Some(*i)).filter_map(|i| lines[i].map(|l| (angle(l, i), long(l)))).collect();
    let spread = turned.iter().fold((f32::MAX, f32::MIN), |s, a| (s.0.min(a.0), s.1.max(a.0)));
    let lean = if turned.len() > 1 { (spread.1 - spread.0).to_degrees() } else { 0. };
    if lean > 6. || lean > 0.25 && photographed(p) || lean > 0.6 && !flat && fold.is_none() && uneven(p, &sharp) {
        let mut open = (0..4).filter(|i| r.open[*i] && lines[*i].is_none());
        let cut = if let (Some(i), None) = (open.next(), open.next()) { beyond(&sharp, i, w, h).map(|q| (i, q)) } else { None };
        return Thing { quad: cut.map_or(sharp, |c| c.1), seen, cut: cut.map(|c| c.0) };
    }
    // One angle for all sides, the longer ones counting more.
    let (sum, weight) = turned.iter().fold((0., 0.), |s, (a, l)| (s.0 + a * l * l, s.1 + l * l));
    let tilt = if weight > 0. { sum / weight } else if r.open == [true; 4] { 0. } else { angle((sharp[0], sharp[1]), 0) };
    let mut seen = seen;
    let square: [(Pt, Pt); 4] = std::array::from_fn(|i| {
        let (s, c) = (tilt + i as f32 * std::f32::consts::FRAC_PI_2).sin_cos();
        let mut l = lines[i].unwrap_or(rough(i));
        if (lines[i].is_none() || odd == Some(i)) && weight > 0. {
            // Too little of this side is on the picture to tell its angle, but perhaps enough to tell where
            // it runs, now that the angle is known.
            let (a, dx, dy, _) = along(i);
            let mut far: Vec<f32> = hits[i]
                .iter()
                .map(|(t, d)| {
                    let at = (a.0 + dx * t + dy * d, a.1 + dy * t - dx * d);
                    at.0 * s - at.1 * c
                })
                .collect();
            let mid = part_way(&mut far, 0.5);
            let on = far.iter().filter(|v| (*v - mid).abs() < near).count();
            if on >= 7 && on * 10 >= far.len() * 6 {
                seen[i] = true;
                l = ((s * mid, -c * mid), (s * mid, -c * mid));
            }
        }
        let mut mid = ((l.0.0 + l.1.0) / 2., (l.0.1 + l.1.1) / 2.);
        if let Some(at) = folds[i] {
            seen[i] = true;
            mid = at;
        } else if !seen[i] && !r.open[i] && weight > 0. {
            if let Some(far) = further(p, f, mid, (c, s), along(i).3) {
                seen[i] = true;
                mid = (mid.0 + s * far, mid.1 - c * far);
            }
        }
        (mid, (mid.0 + c * 100., mid.1 + s * 100.))
    });
    Thing { quad: corners(&square).unwrap_or(sharp), seen, cut: None }
}

/// The side that lies at the end of the picture or beyond, if there is just one.
pub(crate) fn cut_off(q: &Quad, w: f32, h: f32) -> Option<usize> {
    let off = |c: Pt, side: usize| [c.1 < 2., c.0 > w - 2., c.1 > h - 2., c.0 < 2.][side];
    let mut all = (0..4).filter(|i| off(q[*i], *i) && off(q[(i + 1) % 4], *i));
    match (all.next(), all.next()) {
        (Some(i), None) => Some(i),
        _ => None,
    }
}

/// One side of the sheet lies beyond the photo. On the sheet it runs like the side across from it and square to
/// the other two, and through a phone's lens there is only one way in which that can look. It is put so far out
/// that nothing on the photo is lost.
fn beyond(q: &Quad, side: usize, w: f32, h: f32) -> Option<Quad> {
    let lens = (LENS * w.max(h)) as f64;
    let ray = |p: Pt| [(p.0 - w / 2.) as f64, (p.1 - h / 2.) as f64, lens];
    let (a, b, c, d) = (q[side], q[(side + 1) % 4], q[(side + 2) % 4], q[(side + 3) % 4]);
    // Each side and the lens lie in one plane. These are square to the planes.
    let (left, right, across) = (cross(ray(d), ray(a)), cross(ray(b), ray(c)), cross(ray(c), ray(d)));
    let way = cross(across, cross(left, right));
    let through = |p: Pt| cross(ray(p), way);
    let n = through(a);
    let n = if dot(n, ray(b)) * dot(n, ray(c)) >= 0. { n } else { through(b) };
    let corner = |m: [f64; 3]| {
        let v = cross(n, m);
        ((v[0] / v[2] * lens) as f32 + w / 2., (v[1] / v[2] * lens) as f32 + h / 2.)
    };
    let mut out = *q;
    (out[side], out[(side + 1) % 4]) = (corner(left), corner(right));
    let near = |c: &Pt| c.0 > -w * 0.4 && c.0 < w * 1.4 && c.1 > -h * 0.4 && c.1 < h * 1.4;
    out.iter().all(near).then_some(out)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Look for the edge along one side, with cuts from inside to outside. Returns how many cuts were made.
pub(super) fn edge(p: &Picture, f: f32, (a, dx, dy, long): (Pt, f32, f32, f32), hits: &mut Vec<(f32, f32)>) -> usize {
    let reach = (f * 1.9).ceil() as i32;
    let soft = (f / 5.).round().max(1.) as i32;
    const N: usize = 90;
    let mut tried = 0;
    for k in 0..N {
        let t = long * (0.03 + 0.94 * k as f32 / (N - 1) as f32);
        let cut = across(p, f, (a.0 + dx * t, a.1 + dy * t), (dx, dy), -reach..=reach);
        if cut.iter().filter(|c| c.is_some()).count() < (4 * soft) as usize {
            continue;
        }
        tried += 1;
        let mean = |from: i32, to: i32| middle(&cut, from, to);
        let mut top = (0f32, 0f32);
        let mut steps = vec![0f32; cut.len() + 1];
        for x in soft..=2 * reach + 1 - soft {
            if let (Some(u), Some(v)) = (mean(x - soft, x), mean(x, x + soft)) {
                let d = step(u, v);
                steps[x as usize] = d;
                if d > top.0 {
                    top = (d, x as f32);
                }
            }
        }
        if top.0 > 2.5 {
            // Between two pixels: where the steps around the largest balance.
            let x = top.1 as usize;
            let get = |i: usize| steps.get(i).copied().unwrap_or(0.);
            let (l, m, g) = (get(x.wrapping_sub(1)), get(x), get(x + 1));
            let k = l - 2. * m + g;
            let more = if k < -1e-3 { ((l - g) / (2. * k)).clamp(-0.5, 0.5) } else { 0. };
            hits.push((t, top.1 + more - reach as f32 - 0.5));
        }
    }
    tried
}

/// A cut across a side, from inside to outside, averaged over a few neighbours along it.
fn across(p: &Picture, f: f32, at: Pt, (dx, dy): (f32, f32), reach: std::ops::RangeInclusive<i32>) -> Vec<Option<Rgb>> {
    let (w, h, c, s) = (p.width as f32, p.height as f32, p.channels(), p.stride());
    let shade = |x: f32, y: f32| -> Option<Rgb> {
        (x >= 0. && y >= 0. && x < w && y < h).then(|| {
            let at = y as usize * s + x as usize * c;
            if c == 3 { [p.pixels[at] as f32, p.pixels[at + 1] as f32, p.pixels[at + 2] as f32] } else { [p.pixels[at] as f32; 3] }
        })
    };
    let one = |far: i32| {
        let (mut sum, mut m) = ([0f32; 3], 0.);
        for j in -3..=3 {
            let u = j as f32 * (f / 5.).max(1.);
            if let Some(v) = shade(at.0 + dx * u + dy * far as f32, at.1 + dy * u - dx * far as f32) {
                (0..3).for_each(|k| sum[k] += v[k]);
                m += 1.;
            }
        }
        (m > 3.).then(|| sum.map(|s| s / m))
    };
    reach.map(one).collect()
}

/// The middle of a part of a cut, if all of it is on the picture.
fn middle(cut: &[Option<Rgb>], from: i32, to: i32) -> Option<Rgb> {
    let (mut sum, mut m) = ([0f32; 3], 0.);
    for v in (from..to).filter_map(|x| cut.get(x as usize).copied().flatten()) {
        (0..3).for_each(|k| sum[k] += v[k]);
        m += 1.;
    }
    (m as i32 == to - from).then(|| sum.map(|s| s / m))
}

/// A region also ends where a shade begins, for example beside the spine of a book, and the sheet goes on. How far
/// outside this line does it end? There most cuts have a sharp step at the same distance.
fn further(p: &Picture, f: f32, mid: Pt, way: (f32, f32), long: f32) -> Option<f32> {
    let soft = (f / 5.).round().max(1.) as i32;
    let most = (p.dpi / 25.4 * 30.) as i32;
    const N: usize = 90;
    let mut steps = vec![(0, 0); most as usize];
    for k in 0..N {
        let t = long * 0.94 * (k as f32 / (N - 1) as f32 - 0.5);
        let cut = across(p, f, (mid.0 + way.0 * t, mid.1 + way.1 * t), way, 0..=most + soft);
        for d in soft..most {
            if let (Some(u), Some(v)) = (middle(&cut, d - soft, d), middle(&cut, d, d + soft)) {
                let s = &mut steps[d as usize];
                *s = (s.0 + 1, s.1 + u32::from(step(u, v) > 6.));
            }
        }
    }
    let sharp = |s: &(i32, u32)| s.0 >= 12 && s.1 as i32 * 10 >= s.0 * 7;
    let last = steps.iter().rposition(sharp)?;
    // The step is as wide as the two halves that were compared.
    let first = (0..=last).rev().take_while(|d| sharp(&steps[*d])).last()?;
    Some((first + last) as f32 / 2.)
}
