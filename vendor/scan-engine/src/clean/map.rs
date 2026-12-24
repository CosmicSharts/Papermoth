//! Small maps of a page, and what the clean-up steps share.

use crate::Picture;
use crate::parallel;

/// A grid of numbers.
#[derive(Clone, Debug)]
pub(crate) struct Map<T> {
    pub w: usize,
    pub h: usize,
    pub v: Vec<T>,
}

impl<T: Copy> Map<T> {
    pub fn new(w: usize, h: usize, x: T) -> Self {
        Map { w, h, v: vec![x; w * h] }
    }
    pub fn at(&self, x: usize, y: usize) -> T {
        self.v[y * self.w + x]
    }
    /// The nearest value inside the map.
    pub fn near(&self, x: isize, y: isize) -> T {
        self.at(x.clamp(0, self.w as isize - 1) as usize, y.clamp(0, self.h as isize - 1) as usize)
    }
    pub fn row(&self, y: usize) -> &[T] {
        &self.v[y * self.w..(y + 1) * self.w]
    }
    pub fn turned(&self) -> Map<T> {
        let mut v = Vec::with_capacity(self.v.len());
        for x in 0..self.w {
            for y in 0..self.h {
                v.push(self.at(x, y));
            }
        }
        Map { w: self.h, h: self.w, v }
    }
    pub fn to<U>(&self, f: impl Fn(T) -> U) -> Map<U> {
        Map { w: self.w, h: self.h, v: self.v.iter().map(|x| f(*x)).collect() }
    }
}

/// Red, green, blue. Grey pages have three equal ones.
pub(crate) type Rgb = [f32; 3];

pub(crate) fn light(c: Rgb) -> f32 {
    c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11
}
/// How far from grey.
pub(crate) fn tint(c: Rgb) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// Each `f` x `f` pixels become one, their mean.
pub(crate) fn smaller(p: &Picture, f: usize) -> Map<Rgb> {
    let (w, h) = ((p.width as usize / f).max(1), (p.height as usize / f).max(1));
    let (c, s) = (p.channels(), p.stride());
    let mut m = Map::new(w, h, [0f32; 3]);
    parallel::bands(&mut m.v, w, |first, band| {
        let mut sums = vec![0u32; w * c];
        for (r, out) in band.chunks_exact_mut(w).enumerate() {
            sums.fill(0);
            let (from, to) = ((first + r) * f, ((first + r + 1) * f).min(p.height as usize));
            let mut n = 0;
            for y in from..to {
                n += 1;
                let row = &p.pixels[y * s..(y + 1) * s];
                for (x, sum) in sums.chunks_exact_mut(c).enumerate() {
                    for px in row[(x * f * c).min(s - c)..((x + 1) * f * c).min(s)].chunks_exact(c) {
                        for (a, b) in sum.iter_mut().zip(px) {
                            *a += *b as u32;
                        }
                    }
                }
            }
            let k = 1. / (n.max(1) * f.min(p.width as usize)) as f32;
            for (o, s) in out.iter_mut().zip(sums.chunks_exact(c)) {
                *o = if c == 3 { [s[0] as f32 * k, s[1] as f32 * k, s[2] as f32 * k] } else { [s[0] as f32 * k; 3] };
            }
        }
    });
    m
}

/// Each `f` x `f` pixels become one grey one, their mean.
pub(crate) fn shrink(p: &Picture, f: usize) -> Picture {
    if f <= 1 {
        return p.grey();
    }
    let (w, h) = ((p.width as usize / f).max(1), (p.height as usize / f).max(1));
    let (c, s) = (p.channels(), p.stride());
    let mut out = Picture::filled(w as u32, h as u32, false, p.dpi / f as f32, 255);
    if (p.width as usize) < f || (p.height as usize) < f {
        return out;
    }
    parallel::bands(&mut out.pixels, w, |first, band| {
        let mut sums = vec![0u32; w];
        for (r, o) in band.chunks_exact_mut(w).enumerate() {
            sums.fill(0);
            for y in (first + r) * f..(first + r + 1) * f {
                let row = &p.pixels[y * s..y * s + w * f * c];
                for (sum, px) in sums.iter_mut().zip(row.chunks_exact(f * c)) {
                    *sum += if c == 3 {
                        px.as_chunks::<3>().0.iter().map(|p| p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29).sum::<u32>()
                    } else {
                        px.iter().map(|v| *v as u32 * 256).sum::<u32>()
                    };
                }
            }
            let n = (f * f * 256) as u32;
            for (o, s) in o.iter_mut().zip(&sums) {
                *o = ((s + n / 2) / n) as u8;
            }
        }
    });
    out
}

/// The smallest or largest value within `r` steps, along the rows and then the columns.
pub(crate) fn extreme(m: &Map<f32>, r: usize, largest: bool) -> Map<f32> {
    let pick = |a: f32, b: f32| if largest { a.max(b) } else { a.min(b) };
    let pass = |m: &Map<f32>| {
        // Turning in between keeps the memory in order.
        let mut out = Map::new(m.h, m.w, 0f32);
        for y in 0..m.h {
            let row = m.row(y);
            for x in 0..m.w {
                out.v[x * m.h + y] = row[x.saturating_sub(r)..(x + r + 1).min(m.w)].iter().copied().fold(row[x], pick);
            }
        }
        out
    };
    pass(&pass(m))
}

/// The mean within `r` steps.
pub(crate) fn blur(m: &Map<f32>, r: usize) -> Map<f32> {
    let pass = |m: &Map<f32>| {
        let mut out = Map::new(m.h, m.w, 0f32);
        for y in 0..m.h {
            let row = m.row(y);
            let mut sum: f64 = row[..r.min(m.w)].iter().map(|v| *v as f64).sum();
            for x in 0..m.w {
                if x + r < m.w {
                    sum += row[x + r] as f64;
                }
                if x > r {
                    sum -= row[x - r - 1] as f64;
                }
                let n = (x + r).min(m.w - 1) - x.saturating_sub(r) + 1;
                out.v[x * m.h + y] = (sum / n as f64) as f32;
            }
        }
        out
    };
    pass(&pass(m))
}

/// A connected patch.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Patch {
    pub left: u32,
    pub top: u32,
    /// Not part of it any more.
    pub right: u32,
    pub bottom: u32,
    pub area: u32,
}
impl Patch {
    pub fn w(&self) -> u32 {
        self.right - self.left
    }
    pub fn h(&self) -> u32 {
        self.bottom - self.top
    }
}

/// A piece of a row that belongs to a patch.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Run {
    pub y: u32,
    pub from: u32,
    pub to: u32,
    pub patch: u32,
}

/// Find the connected patches, corners included. `on` fills in which pixels of a row count.
pub(crate) fn patches(w: usize, h: usize, on: impl Fn(usize, &mut [bool]) + Sync) -> (Vec<Patch>, Vec<Run>) {
    // Rows are cut into runs on several threads, then joined on one.
    let each = 64;
    let parts = parallel::map(h.div_ceil(each), |b| {
        let mut runs = vec![];
        let mut row = vec![false; w];
        for y in b * each..((b + 1) * each).min(h) {
            on(y, &mut row);
            let mut x = 0;
            while x < w {
                if !row[x] {
                    x += 1;
                    continue;
                }
                let from = x;
                while x < w && row[x] {
                    x += 1;
                }
                runs.push(Run { y: y as u32, from: from as u32, to: x as u32, patch: 0 });
            }
        }
        runs
    });
    let mut runs: Vec<Run> = parts.concat();
    let mut parent: Vec<u32> = (0..runs.len() as u32).collect();
    fn root(p: &mut [u32], mut i: u32) -> u32 {
        while p[i as usize] != i {
            p[i as usize] = p[p[i as usize] as usize];
            i = p[i as usize];
        }
        i
    }
    let (mut above, mut here) = (0..0, 0..0);
    let mut i = 0;
    while i < runs.len() {
        let y = runs[i].y;
        let start = i;
        while i < runs.len() && runs[i].y == y {
            i += 1;
        }
        above = if here.end > here.start && runs[here.start].y + 1 == y { here.clone() } else { 0..0 };
        here = start..i;
        let mut a = above.start;
        for k in here.clone() {
            while a < above.end && runs[a].to < runs[k].from {
                a += 1;
            }
            let mut b = a;
            while b < above.end && runs[b].from <= runs[k].to {
                let (p, q) = (root(&mut parent, k as u32), root(&mut parent, b as u32));
                if p != q {
                    parent[p.max(q) as usize] = p.min(q);
                }
                b += 1;
            }
        }
    }
    let _ = above;
    let mut names = vec![u32::MAX; runs.len()];
    let mut list: Vec<Patch> = vec![];
    for i in 0..runs.len() {
        let r = root(&mut parent, i as u32) as usize;
        if names[r] == u32::MAX {
            names[r] = list.len() as u32;
            list.push(Patch { left: u32::MAX, top: runs[i].y, right: 0, bottom: 0, area: 0 });
        }
        let run = &mut runs[i];
        run.patch = names[r];
        let p = &mut list[names[r] as usize];
        p.left = p.left.min(run.from);
        p.right = p.right.max(run.to);
        p.bottom = p.bottom.max(run.y + 1);
        p.area += run.to - run.from;
    }
    (list, runs)
}

/// The value in the middle of a list, or a part of the way along it.
pub(crate) fn part_way(v: &mut [f32], part: f32) -> f32 {
    if v.is_empty() {
        return 0.;
    }
    let i = ((v.len() - 1) as f32 * part).round() as usize;
    *v.select_nth_unstable_by(i, f32::total_cmp).1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_join() {
        let art = ["#..#.##", "#..#...", ".##...#", ".......", "###...#"];
        let (list, runs) = patches(7, 5, |y, row| {
            for (r, c) in row.iter_mut().zip(art[y].chars()) {
                *r = c == '#';
            }
        });
        let areas: Vec<u32> = list.iter().map(|p| p.area).collect();
        assert_eq!(areas, [6, 2, 1, 3, 1]);
        assert_eq!((list[0].left, list[0].right, list[0].top, list[0].bottom), (0, 4, 0, 3));
        assert_eq!(runs.len(), 9);
    }

    #[test]
    fn means_and_extremes() {
        let mut m = Map::new(9, 5, 1f32);
        m.v[2 * 9 + 4] = 10.;
        assert_eq!(blur(&m, 1).at(3, 1), 2.);
        assert_eq!(blur(&m, 1).at(0, 0), 1.);
        let e = extreme(&m, 2, true);
        assert_eq!((e.at(2, 0), e.at(6, 4), e.at(1, 2)), (10., 10., 1.));
        assert_eq!(extreme(&m, 1, false).at(4, 2), 1.);
        assert_eq!(part_way(&mut [3., 1., 2.], 0.5), 2.);
    }

    #[test]
    fn a_smaller_page() {
        let mut p = Picture::filled(10, 7, true, 300., 100);
        p.pixels[..3].copy_from_slice(&[0, 200, 100]);
        let s = smaller(&p, 2);
        assert_eq!((s.w, s.h), (5, 3));
        assert_eq!(s.at(0, 0), [75., 125., 100.]);
        assert_eq!(s.at(4, 2), [100.; 3]);
    }
}
