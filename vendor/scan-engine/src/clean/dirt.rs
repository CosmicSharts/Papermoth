//! Dust, dark edges and punched holes, and whether anything is left on the page at all.

use super::map::{Map, Patch, Run, patches};
use super::tone::Ground;
use crate::Picture;

/// What to take away.
pub(crate) struct Wash {
    pub specks: bool,
    pub edges: bool,
    pub holes: bool,
    /// The colour to paint with.
    pub paper: [u8; 3],
    /// Darker than this is ink.
    pub ink: u8,
}

fn shade(p: &[u8]) -> u8 {
    if p.len() == 3 { ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8 } else { p[0] }
}

/// Clean the page. Returns whether it is blank.
pub(crate) fn wash(page: &mut Picture, ground: &Ground, how: &Wash) -> bool {
    let (w, h, c) = (page.width as usize, page.height as usize, page.channels());
    let mm = page.dpi / 25.4;
    if how.edges {
        edges(page, how, mm);
    }
    let row_len = page.stride();
    let (list, runs) = patches(w, h, |y, row| {
        for (o, p) in row.iter_mut().zip(page.pixels[y * row_len..(y + 1) * row_len].chunks_exact(c)) {
            *o = shade(p) < how.ink;
        }
    });
    let mut gone = vec![false; list.len()];
    if how.holes {
        holes(&list, &mut gone, page, how, mm);
    }
    // Where writing is, on a coarse grid of half millimetres.
    let cell = (mm / 2.).max(1.);
    let (gw, gh) = ((w as f32 / cell) as usize + 2, (h as f32 / cell) as usize + 2);
    let small = |p: &Patch| (p.w().max(p.h()) as f32) < 0.36 * mm + 0.5;
    let mut busy = Map::new(gw, gh, false);
    for r in runs.iter().filter(|r| !gone[r.patch as usize] && !small(&list[r.patch as usize])) {
        let y = (r.y as f32 / cell) as usize;
        for x in (r.from as f32 / cell) as usize..=((r.to - 1) as f32 / cell) as usize {
            busy.v[y * gw + x] = true;
        }
    }
    if how.specks {
        specks(&list, &mut gone, &busy, ground, mm, cell, &small);
        paint(page, &runs, &gone, how.paper);
    }
    // A page counts as written on when there is one mark that is no dust, away from the edges.
    let rim = (5. * mm) as u32;
    let blank = !list.iter().zip(&gone).any(|(p, g)| {
        let long = p.w().max(p.h()) as f32 / mm;
        let inside = p.left + rim / 2 < page.width - rim.min(page.width) && p.right > rim && p.top < page.height - rim.min(page.height) && p.bottom > rim;
        !g && inside && long > 1.2 && p.area as f32 > 0.3 * mm * mm
    });
    blank && ground.filled.v.iter().filter(|f| **f > 0.5).count() * 200 < ground.filled.v.len()
}

fn paint(page: &mut Picture, runs: &[Run], gone: &[bool], paper: [u8; 3]) {
    let (w, h, c, s) = (page.width as usize, page.height as usize, page.channels(), page.stride());
    for r in runs.iter().filter(|r| gone[r.patch as usize]) {
        // One pixel more on every side, for the soft rim.
        for y in (r.y as usize).saturating_sub(1)..(r.y as usize + 2).min(h) {
            for x in (r.from as usize).saturating_sub(1)..(r.to as usize + 1).min(w) {
                page.pixels[y * s + x * c..][..c].copy_from_slice(&paper[..c]);
            }
        }
    }
}

/// Dust lies alone. Dots that belong to letters, to a row of dots or to a photo stay.
fn specks(list: &[Patch], gone: &mut [bool], busy: &Map<bool>, ground: &Ground, mm: f32, cell: f32, small: &dyn Fn(&Patch) -> bool) {
    let mut dots: Vec<(usize, f32, f32)> = list
        .iter()
        .enumerate()
        .filter(|(i, p)| !gone[*i] && small(p))
        .map(|(i, p)| (i, (p.left + p.right) as f32 / 2., (p.top + p.bottom) as f32 / 2.))
        .collect();
    dots.sort_by(|a, b| a.2.total_cmp(&b.2));
    for k in 0..dots.len() {
        let (i, x, y) = dots[k];
        if ground.filled_at(x as u32, y as u32) > 0. {
            continue;
        }
        let (gx, gy) = ((x / cell) as isize, (y / cell) as isize);
        let r = 3;
        let near = (-r..=r).any(|j| (-r..=r).any(|i| i * i + j * j <= r * r + 1 && busy.near(gx + i, gy + j)));
        // Larger specks need more room around them before they count as dust.
        let size = list[i].w().max(list[i].h()) as f32 / mm;
        let far = size > 0.25 && {
            let r = 5;
            (-r..=r).any(|j| (-r..=r).any(|i| busy.near(gx + i, gy + j)))
        };
        // A row of dots leads the eye from a word to a number.
        let level = dots[k.saturating_sub(40)..(k + 41).min(dots.len())].iter().filter(|d| d.0 != i && (d.2 - y).abs() < 0.3 * mm && (d.1 - x).abs() < 4. * mm).count();
        if !near && !far && level < 2 {
            gone[i] = true;
        }
    }
}

/// Dark strips along the ends of the page: the lid behind the paper, the shadow of its edge, the spine
/// of a book. They reach in from the edge and are long and thin.
fn edges(page: &mut Picture, how: &Wash, mm: f32) {
    let (w, h, c, s) = (page.width as usize, page.height as usize, page.channels(), page.stride());
    let deep = ((13. * mm) as usize).min(w / 4).min(h / 4).max(1);
    // Lighter than ink: the soft end of a shadow goes with it.
    let limit = 236;
    let (list, runs) = patches(w, h, |y, row| {
        let line = &page.pixels[y * s..(y + 1) * s];
        let inner = y >= deep && y + deep < h;
        for (x, (o, p)) in row.iter_mut().zip(line.chunks_exact(c)).enumerate() {
            *o = !(inner && x >= deep && x + deep < w) && shade(p) < limit;
        }
    });
    let rim = (0.5 * mm).ceil() as u32;
    let mut dark = vec![0u32; list.len()];
    for r in &runs {
        let line = &page.pixels[r.y as usize * s + r.from as usize * c..r.y as usize * s + r.to as usize * c];
        dark[r.patch as usize] += line.chunks_exact(c).filter(|p| shade(p) < 190).count() as u32;
    }
    let gone: Vec<bool> = list
        .iter()
        .zip(&dark)
        .map(|(p, dark)| {
            let touch = [p.left <= rim, p.top <= rim, p.right + rim >= w as u32, p.bottom + rim >= h as u32];
            if !touch.contains(&true) || (dark * 12 < p.area && p.area as f32 > 4. * mm * mm) {
                return false;
            }
            let (pw, ph) = (p.w() as f32 / mm, p.h() as f32 / mm);
            // Long along the edge and thin across it, or a small bit in a corner.
            let mean = p.area as f32 / (mm * mm) / pw.max(ph);
            let along = (touch[0] || touch[2]) && ph > pw || (touch[1] || touch[3]) && pw > ph;
            mean < 9. && (along && pw.max(ph) > 8. || pw.max(ph) < 3.)
        })
        .collect();
    paint(page, &runs, &gone, how.paper);
}

/// Holes from a punch or a ring binder: two or more marks of the same shape, as far from the edge as
/// each other, at the distance that punches have, with nothing written near them.
fn holes(list: &[Patch], gone: &mut [bool], page: &mut Picture, how: &Wash, mm: f32) {
    const APART: [f32; 6] = [80., 108., 70., 21., 65., 45.];
    // Nothing else may lie this close to the middle of a hole.
    const ROOM: f32 = 6.3;
    let (w, h) = (page.width as f32 / mm, page.height as f32 / mm);
    struct Mark {
        i: usize,
        x: f32,
        y: f32,
        size: f32,
    }
    let marks: Vec<Mark> = list
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let (pw, ph) = (p.w() as f32 / mm, p.h() as f32 / mm);
            let m = Mark { i, x: (p.left + p.right) as f32 / 2. / mm, y: (p.top + p.bottom) as f32 / 2. / mm, size: pw.max(ph) };
            let edge = m.x.min(w - m.x).min(m.y).min(h - m.y);
            let round = pw.min(ph) / m.size > 0.8 && p.area as f32 / (p.w() * p.h()) as f32 > 0.66;
            let sickle = m.size > 2. && pw.min(ph) > 0.25;
            ((3.5..9.5).contains(&m.size) && round || (2. ..7.5).contains(&m.size) && sickle).then_some(m).filter(|_| (3.5..20.).contains(&edge))
        })
        .collect();
    let alone = |m: &Mark| {
        !list.iter().enumerate().any(|(i, p)| {
            let (l, t, r, b) = (p.left as f32 / mm, p.top as f32 / mm, p.right as f32 / mm, p.bottom as f32 / mm);
            i != m.i && r - l + b - t > 1. && l < m.x + ROOM && r > m.x - ROOM && t < m.y + ROOM && b > m.y - ROOM
        })
    };
    let marks: Vec<Mark> = marks.into_iter().filter(alone).collect();
    let mut found = vec![];
    for a in &marks {
        let twin = marks.iter().any(|b| {
            let (dx, dy) = ((a.x - b.x).abs(), (a.y - b.y).abs());
            let fits = |along: f32, across: f32| across < 1.5 && APART.iter().any(|d| (along - d).abs() < 1.8);
            a.i != b.i && (a.size / b.size - 1.).abs() < 0.35 && (fits(dy, dx) && a.x.min(w - a.x) < 20. || fits(dx, dy) && a.y.min(h - a.y) < 20.)
        });
        if twin {
            found.push(a);
        }
    }
    let (c, s) = (page.channels(), page.stride());
    for m in found {
        gone[m.i] = true;
        // The whole hole, with the soft light around it. Often only the shadow on one side is dark, and
        // the hole itself reaches out from there.
        let p = &list[m.i];
        let reach = |across: u32| (m.size - across as f32 / mm + 1.2).max(3.2).min(ROOM - across as f32 / mm / 2.) * mm;
        let (mx, my) = (reach(p.w()), reach(p.h()));
        let (l, t) = ((p.left as f32 - mx).max(0.) as usize, (p.top as f32 - my).max(0.) as usize);
        let (r, b) = (((p.right as f32 + mx) as usize).min(page.width as usize), ((p.bottom as f32 + my) as usize).min(page.height as usize));
        for y in t..b {
            for x in l..r {
                page.pixels[y * s + x * c..][..c].copy_from_slice(&how.paper[..c]);
            }
        }
    }
}
