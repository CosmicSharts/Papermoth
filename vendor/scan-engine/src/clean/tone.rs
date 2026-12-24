//! Making the paper white and even, without touching what is printed, stamped or photographed on it.
//!
//! The shade of the bare paper is followed across the page from one small tile to the next. It may
//! change slowly, as under a lamp or towards the spine of a book, but not suddenly: a grey box or a
//! photo is not paper, and there the shade is carried over from the paper around it.

use super::map::{Map, Rgb, extreme, light, part_way, patches, smaller, tint};
use crate::{Look, Picture, parallel};

/// Small pixels in a tile.
const TILE: usize = 8;

pub(crate) struct Ground {
    /// The small picture, one of its pixels for `f` x `f` of the page.
    pub f: usize,
    small: Map<Rgb>,
    /// The shade of the paper in every tile.
    paper: Map<Rgb>,
    /// Where photos and filled boxes are: 0 no, 1 yes.
    pub filled: Map<f32>,
    /// The page is one photo.
    pub photo: bool,
    /// There is colour on it, not counting the paper's own.
    pub colour: bool,
    /// There is no bare paper to go by.
    pub lost: bool,
}

/// The mean of the brighter pixels in a tile, and how much they differ. `gaps`: tiles that are pure white all
/// over are not paper but lie beyond the photo.
fn tiles(small: &Map<Rgb>, gaps: bool) -> Map<(Rgb, f32)> {
    let (tw, th) = (small.w.div_ceil(TILE), small.h.div_ceil(TILE));
    let rows = parallel::map(th, |ty| {
        let mut list: Vec<(f32, Rgb)> = Vec::with_capacity(TILE * TILE);
        (0..tw)
            .map(|tx| {
                list.clear();
                for y in ty * TILE..((ty + 1) * TILE).min(small.h) {
                    for c in &small.row(y)[tx * TILE..((tx + 1) * TILE).min(small.w)] {
                        list.push((light(*c), *c));
                    }
                }
                list.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
                let n = list.len();
                if gaps && list[n - 1].0 > 254.9 {
                    return ([255.; 3], f32::MAX);
                }
                let bright = &list[n / 20..(n * 9 / 20).max(n / 20 + 1).min(n)];
                let mut sum = [0f32; 3];
                for (_, c) in bright {
                    (0..3).for_each(|k| sum[k] += c[k]);
                }
                (sum.map(|s| s / bright.len() as f32), bright[0].0 - bright[bright.len() - 1].0)
            })
            .collect::<Vec<_>>()
    });
    Map { w: tw, h: th, v: rows.concat() }
}

impl Ground {
    /// `lamp`: the page was photographed, so the light is uneven. `gaps`: a part of it is not on the photo.
    pub fn new(page: &Picture, lamp: bool, gaps: bool) -> Ground {
        let f = ((page.dpi / 75.).round() as usize).max(1);
        let small = smaller(page, f);
        let mm = page.dpi / 25.4 / f as f32;
        let t = tiles(&small, gaps);
        let known = paper(&t, lamp);
        let bare = known.v.iter().filter(|k| **k).count() as f32 / known.v.len() as f32;
        let lost = bare < 0.03;
        let paper = if lost { Map::new(t.w, t.h, [255.; 3]) } else { carry_over(&t, &known) };
        let mut g = Ground { f, filled: Map::new(small.w, small.h, 0.), small, paper, photo: lost, colour: false, lost };
        g.look(mm);
        g
    }

    /// The paper's shade at a small pixel.
    fn paper_at(&self, x: usize, y: usize) -> Rgb {
        let (u, v) = ((x as f32 + 0.5) / TILE as f32 - 0.5, (y as f32 + 0.5) / TILE as f32 - 0.5);
        let (u0, v0) = (u.floor(), v.floor());
        let (a, b) = (u - u0, v - v0);
        let p = |i: isize, j: isize| self.paper.near(u0 as isize + i, v0 as isize + j);
        let (p00, p10, p01, p11) = (p(0, 0), p(1, 0), p(0, 1), p(1, 1));
        std::array::from_fn(|k| (p00[k] * (1. - a) + p10[k] * a) * (1. - b) + (p01[k] * (1. - a) + p11[k] * a) * b)
    }

    /// Find photos, boxes and colour.
    fn look(&mut self, mm: f32) {
        let (w, h) = (self.small.w, self.small.h);
        let rows = parallel::map(h, |y| {
            (0..w)
                .map(|x| {
                    let (c, p) = (self.small.at(x, y), self.paper_at(x, y));
                    let r: Rgb = std::array::from_fn(|k| (c[k] / p[k].max(1.)).min(1.));
                    (light(r), tint(r))
                })
                .collect::<Vec<_>>()
        })
        .concat();
        let shade = Map { w, h, v: rows.iter().map(|r| r.0).collect() };
        let tints = Map { w, h, v: rows.iter().map(|r| r.1).collect() };
        // Strokes of letters vanish when every pixel takes the brightest shade near it.
        let r = mm.round().max(1.) as usize;
        let (bold, plain) = (extreme(&extreme(&shade, r, true), r, false), extreme(&extreme(&tints, r, false), r, true));
        let (list, runs) = patches(w, h, |y, row| {
            for (o, (b, p)) in row.iter_mut().zip(bold.row(y).iter().zip(plain.row(y))) {
                *o = *b < 0.92 || *p > 0.07;
            }
        });
        let mut mask = Map::new(w, h, false);
        for (k, p) in list.iter().enumerate() {
            let (pw, ph) = (p.w() as f32 / mm, p.h() as f32 / mm);
            let area = p.area as f32 / (mm * mm);
            if pw < 4. || ph < 4. || area < 25. {
                continue;
            }
            if area > pw * ph * 0.72 {
                // Bright skies belong to the photo.
                for y in p.top..p.bottom {
                    mask.v[y as usize * w + p.left as usize..y as usize * w + p.right as usize].fill(true);
                }
            } else {
                for r in runs.iter().filter(|r| r.patch == k as u32) {
                    mask.v[r.y as usize * w + r.from as usize..r.y as usize * w + r.to as usize].fill(true);
                }
            }
        }
        let share = mask.v.iter().filter(|m| **m).count() as f32 / mask.v.len() as f32;
        self.photo |= share > 0.72;
        self.filled = super::map::blur(&extreme(&mask.to(|m| f32::from(u8::from(m))), 1, true), 1);
        // Colour counts where neighbours agree, which leaves out the thin fringes along letters.
        let mut n = 0;
        for y in 2..h.saturating_sub(2) {
            for x in 2..w - 2 {
                if tints.at(x, y) > 0.11 && [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().filter(|p| tints.at(p.0, p.1) > 0.075).count() >= 2 {
                    n += 1;
                }
            }
        }
        self.colour = n as f32 > 2.5 * mm * mm;
    }

    /// The middle shade of the bare paper, for painting over dirt when the paper stays as it is.
    pub fn usual(&self) -> Rgb {
        std::array::from_fn(|k| part_way(&mut self.paper.v.iter().map(|c| c[k]).collect::<Vec<_>>(), 0.5))
    }

    /// How much of the page is photos or boxes near this pixel of the page.
    pub fn filled_at(&self, x: u32, y: u32) -> f32 {
        self.filled.near((x as usize / self.f) as isize, (y as usize / self.f) as isize)
    }

    /// Give the page its new look, in place. `white`: make the paper white.
    pub fn apply(&self, page: &mut Picture, look: Look, white: bool) {
        let c = page.channels();
        let grey_out = matches!(look, Look::Grey | Look::BlackWhite);
        if !white || self.lost {
            if grey_out && page.colour {
                *page = page.grey();
            }
        } else {
            // From the paper's share of light to the new value: 512 steps for 1.
            let crisp: Vec<u8> = (0..1024).map(|i| crisp(i as f32 / 512.)).collect();
            let gentle: Vec<u8> = (0..1024).map(|i| (i as f32 / 512. * 255.).min(255.).round() as u8).collect();
            let (w, stride) = (page.width as usize, page.stride());
            let step = (self.f * TILE) as f32;
            let mut grey = if grey_out && page.colour { Some(Picture::filled(page.width, page.height, false, page.dpi, 255)) } else { None };
            let work = |y: usize, row: &mut [u8]| {
                // The gain of each tile column at this row.
                let v = (y as f32 + 0.5) / step - 0.5;
                let (v0, b) = (v.floor(), v - v.floor());
                let gains: Vec<Rgb> = (0..self.paper.w)
                    .map(|i| {
                        let (p, q) = (self.paper.near(i as isize, v0 as isize), self.paper.near(i as isize, v0 as isize + 1));
                        let c: Rgb = std::array::from_fn(|k| 512. / (p[k] * (1. - b) + q[k] * b).max(1.));
                        if row.len() == w { [512. / light(c.map(|g| 512. / g)); 3] } else { c }
                    })
                    .collect();
                let fy = (y / self.f).min(self.filled.h - 1);
                let filled = self.filled.row(fy);
                let mut x = 0;
                while x < w {
                    // As long as the same two tiles are on both sides, the gain changes evenly.
                    let u = (x as f32 + 0.5) / step - 0.5;
                    let i = u.floor();
                    let end = (((i + 1.5) * step).ceil() as usize).clamp(x + 1, w);
                    let (g0, g1) = (gains[i.clamp(0., self.paper.w as f32 - 1.) as usize], gains[(i + 1.).clamp(0., self.paper.w as f32 - 1.) as usize]);
                    let mut t = u - i;
                    let d = 1. / step;
                    for px in row[x * c..end * c].chunks_exact_mut(c) {
                        let m = filled[(x / self.f).min(filled.len() - 1)];
                        for (k, v) in px.iter_mut().enumerate() {
                            let r = ((*v as f32 * (g0[k] + (g1[k] - g0[k]) * t)) as usize).min(1023);
                            *v = if m <= 0. { crisp[r] } else { (crisp[r] as f32 * (1. - m) + gentle[r] as f32 * m) as u8 };
                        }
                        t += d;
                        x += 1;
                    }
                }
            };
            match &mut grey {
                None => parallel::bands(&mut page.pixels, stride, |first, band| {
                    band.chunks_exact_mut(stride).enumerate().for_each(|(r, row)| work(first + r, row));
                }),
                Some(g) => {
                    let from = &page.pixels;
                    parallel::bands(&mut g.pixels, w, |first, band| {
                        let mut line = vec![0; stride];
                        for (r, out) in band.chunks_exact_mut(w).enumerate() {
                            line.copy_from_slice(&from[(first + r) * stride..(first + r + 1) * stride]);
                            work(first + r, &mut line);
                            for (o, p) in out.iter_mut().zip(line.chunks_exact(3)) {
                                *o = ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29 + 128) >> 8) as u8;
                            }
                        }
                    });
                }
            }
            if let Some(g) = grey {
                *page = g;
            }
        }
    }

    /// Black or white, nothing between. Photos become fine dots.
    pub fn two_shades(&self, page: &mut Picture) {
        let w = page.width as usize;
        let rough = self.filled.v.iter().any(|v| *v > 0.5);
        let mut owed = vec![0f32; w + 2];
        for (y, row) in page.pixels.chunks_exact_mut(w).enumerate() {
            let filled = self.filled.row((y / self.f).min(self.filled.h - 1));
            if !rough || !filled.iter().any(|v| *v > 0.5) {
                row.iter_mut().for_each(|v| *v = if *v < 168 { 0 } else { 255 });
                owed.fill(0.);
                continue;
            }
            // What a dot is too dark or too light is made up for by its neighbours.
            let mut next = vec![0f32; w + 2];
            let mut ahead = 0.;
            for x in 0..w {
                if filled[(x / self.f).min(filled.len() - 1)] <= 0.5 {
                    row[x] = if row[x] < 168 { 0 } else { 255 };
                    ahead = 0.;
                    continue;
                }
                let want = row[x] as f32 + ahead + owed[x + 1];
                let got = if want < 128. { 0. } else { 255. };
                let e = want - got;
                row[x] = got as u8;
                ahead = e * 7. / 16.;
                next[x] += e * 3. / 16.;
                next[x + 1] += e * 5. / 16.;
                next[x + 2] += e / 16.;
            }
            owed = next;
        }
    }
}

/// The new value for text on paper: what is nearly paper becomes white, ink a little darker.
fn crisp(r: f32) -> u8 {
    let x = ((r - 0.06) / (0.93 - 0.06)).clamp(0., 1.);
    // Come up to white gently, so that no hard line shows where a shade ends.
    let x = if x > 0.88 { 0.88 + 0.12 * (1. - (1. - (x - 0.88) / 0.12).max(0.).powf(1.35)) } else { x };
    (x * 255.).round() as u8
}

/// Which tiles are bare paper, perhaps with writing on it.
fn paper(t: &Map<(Rgb, f32)>, lamp: bool) -> Map<bool> {
    // The most common shade of tiles that are all of one shade, the bright ones counting more.
    let mut count = [0f32; 64];
    for (c, spread) in &t.v {
        if *spread < 7. {
            let l = light(*c);
            count[(l / 4.) as usize & 63] += if l > 110. { 1. + l / 128. } else { 0.1 };
        }
    }
    let sum = |i: usize| (i.saturating_sub(1)..(i + 2).min(64)).map(|k| count[k]).sum::<f32>();
    let mut out = Map::new(t.w, t.h, false);
    let Some(top) = (0..64).max_by(|a, b| sum(*a).total_cmp(&sum(*b))) else { return out };
    let main = top as f32 * 4. + 2.;
    if sum(top) == 0. || main < 90. {
        return out;
    }
    let mut todo = vec![];
    for (i, (c, spread)) in t.v.iter().enumerate() {
        if *spread < 7. && (light(*c) - main).abs() < 7. {
            out.v[i] = true;
            todo.push(i);
        }
    }
    let limit = if lamp { 0.15 } else { 0.055 };
    // Small steps can lead from white paper into the blue of a sky. So the colour is also compared with that
    // of the paper itself, whatever the light on it.
    let pure = |c: Rgb| c.map(|v| v / light(c).max(1.));
    let own: Rgb = std::array::from_fn(|k| part_way(&mut todo.iter().map(|i| pure(t.v[*i].0)[k]).collect::<Vec<_>>(), 0.5));
    let alike = |c: Rgb| {
        let p = pure(c);
        tint(std::array::from_fn(|k| p[k] / own[k].max(0.01))) < 0.08
    };
    while let Some(i) = todo.pop() {
        let (x, y) = ((i % t.w) as isize, (i / t.w) as isize);
        let from = t.v[i].0;
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= t.w as isize || ny >= t.h as isize {
                continue;
            }
            let j = ny as usize * t.w + nx as usize;
            if out.v[j] {
                continue;
            }
            let (c, spread) = t.v[j];
            let r: Rgb = std::array::from_fn(|k| c[k] / from[k].max(1.));
            // Shadows darken all colours alike.
            let level = light(r);
            if (level - 1.).abs() < limit && tint(r) < 0.035 && spread < 255. * if lamp { 0.16 } else { 0.10 } && light(c) > 40. && alike(c) {
                out.v[j] = true;
                todo.push(j);
            }
        }
    }
    out
}

/// Give the tiles without bare paper the shade of those around them, and smooth the whole.
fn carry_over(t: &Map<(Rgb, f32)>, known: &Map<bool>) -> Map<Rgb> {
    let mut m = t.to(|c| c.0);
    let mut done = known.v.clone();
    let near = |x: usize, y: usize| {
        let (w, h) = (t.w, t.h);
        (0..9usize).filter(|k| *k != 4).filter_map(move |k| {
            let (i, j) = (x as isize + k as isize % 3 - 1, y as isize + k as isize / 3 - 1);
            (i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h).then(|| j as usize * w + i as usize)
        })
    };
    let mean = |m: &Map<Rgb>, list: &mut dyn Iterator<Item = usize>| {
        let (mut s, mut n) = ([0f32; 3], 0.);
        for i in list {
            (0..3).for_each(|k| s[k] += m.v[i][k]);
            n += 1.;
        }
        (n > 0.).then(|| s.map(|v| v / n))
    };
    // From the edges of the gaps inwards.
    loop {
        let mut new = vec![];
        for y in 0..t.h {
            for x in 0..t.w {
                if !done[y * t.w + x]
                    && let Some(c) = mean(&m, &mut near(x, y).filter(|i| done[*i]))
                {
                    new.push((y * t.w + x, c));
                }
            }
        }
        if new.is_empty() {
            break;
        }
        for (i, c) in new {
            m.v[i] = c;
            done[i] = true;
        }
    }
    // Even out what was carried over, then everything a little.
    for round in 0..14 {
        let old = m.clone();
        for y in 0..t.h {
            for x in 0..t.w {
                let i = y * t.w + x;
                if round < 12 && known.v[i] {
                    continue;
                }
                if let Some(c) = mean(&old, &mut near(x, y).chain([i])) {
                    m.v[i] = c;
                }
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_white_ink_dark_photo_untouched() {
        assert_eq!((crisp(0.), crisp(1.), crisp(1.9), crisp(0.95)), (0, 255, 255, 255));
        assert!((1..200).all(|i| crisp(i as f32 / 100.) >= crisp((i - 1) as f32 / 100.)));
        // Yellowish paper, darker to the right, with a bar of ink and a photo.
        let mut p = Picture::filled(1200, 1600, true, 150., 0);
        let light = |x: usize| 1. - 0.25 * x as f32 / 1200.;
        for (i, px) in p.pixels.chunks_exact_mut(3).enumerate() {
            let (x, y) = (i % 1200, i / 1200);
            let c = if (300..306).contains(&y) && (200..900).contains(&x) {
                [30., 30., 32.]
            } else if (700..1200).contains(&y) && (300..900).contains(&x) {
                [120., 90. + (x % 37) as f32, 60.]
            } else {
                [246., 240., 225.]
            };
            (0..3).for_each(|k| px[k] = (c[k] * light(x)) as u8);
        }
        let was = p.clone();
        let g = Ground::new(&p, false, false);
        assert!(g.colour && !g.photo && !g.lost);
        g.apply(&mut p, Look::Colour, true);
        let at = |p: &Picture, x: usize, y: usize| p.pixels[(y * 1200 + x) * 3..][..3].to_vec();
        for (x, y) in [(30, 30), (1170, 40), (600, 500), (1100, 1500), (100, 900)] {
            assert_eq!(at(&p, x, y), [255, 255, 255], "{x} {y}");
        }
        assert!(at(&p, 600, 303).iter().all(|v| *v < 25));
        // The photo keeps its colours, apart from the light.
        let (a, b) = (at(&was, 600, 900), at(&p, 600, 900));
        for k in 0..3 {
            let want = a[k] as f32 / light(600) / [246., 240., 225.][k] * 255.;
            assert!((want - b[k] as f32).abs() < 6., "{a:?} {b:?}");
        }
    }
}
