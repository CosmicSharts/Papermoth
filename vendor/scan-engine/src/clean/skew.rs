//! How far the writing lies askew, whether the lines run across or down the page, and which way is up.
//!
//! The page is cut into narrow upright strips and the ink in each row of each strip is counted once.
//! For any angle the strips are then slid against each other and added up. When the angle is right,
//! lines of text give sharp steps between ink and gap; the sharpest wins.

use super::map::{Map, Patch, Run, extreme, part_way, patches};
use crate::{Picture, parallel};

/// Width of a strip in pixels.
const STRIP: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Slant {
    /// Degrees, positive when the writing goes down to the right.
    pub degrees: f32,
    /// How much sharper the steps are than at any other angle. 1: no idea. Above 2: certain.
    pub sure: f32,
    /// How often ink and gap change, to compare across with down.
    pub lines: f32,
}

struct Strips {
    /// For each strip, the ink in every row.
    rows: Vec<Vec<u8>>,
    h: usize,
}

impl Strips {
    fn new(ink: &Map<bool>) -> Self {
        let n = ink.w.div_ceil(STRIP);
        let mut rows = vec![vec![0u8; ink.h]; n];
        for y in 0..ink.h {
            for (x, eight) in ink.row(y).chunks(STRIP).enumerate() {
                rows[x][y] = eight.iter().filter(|v| **v).count() as u8;
            }
        }
        Self { rows, h: ink.h }
    }
    /// Half as fine in every direction.
    fn half(&self) -> Self {
        let h = self.h / 2;
        let rows = self
            .rows
            .chunks(2)
            .map(|p| (0..h).map(|y| p.iter().map(|r| r[y * 2] as u16 + r[y * 2 + 1] as u16).sum::<u16>().min(255) as u8).collect())
            .collect();
        Self { rows, h }
    }
    /// The ink along lines of this slope, one number for each line.
    fn along(&self, slope: f32, sum: &mut Vec<u32>) {
        let half = self.rows.len() as f32 / 2.;
        let most = (slope.abs() * half * STRIP as f32).ceil() as usize + 1;
        sum.clear();
        sum.resize(self.h + 2 * most, 0);
        for (i, r) in self.rows.iter().enumerate() {
            let down = (i as f32 + 0.5 - half) * STRIP as f32 * slope;
            let at = (most as f32 - down).round().max(0.) as usize;
            for (s, v) in sum[at..].iter_mut().zip(r) {
                *s += *v as u32;
            }
        }
    }
    fn sharp(&self, degrees: f32, sum: &mut Vec<u32>) -> f32 {
        self.along(degrees.to_radians().tan(), sum);
        let (mut steps, mut all) = (0f64, 0f64);
        for p in sum.windows(2) {
            let d = p[1] as f64 - p[0] as f64;
            steps += d * d;
            all += p[0] as f64 * p[0] as f64;
        }
        if all > 0. { (steps / all) as f32 } else { 0. }
    }
}

/// How much the ink changes from row to row at this angle, for the ink there is. Every line of text begins
/// and ends once; seen from the side only the margins do.
fn changes(s: &Strips, degrees: f32) -> f32 {
    let mut sum = vec![];
    s.along(degrees.to_radians().tan(), &mut sum);
    let all: u64 = sum.iter().map(|v| *v as u64).sum();
    sum.windows(2).map(|p| p[0].abs_diff(p[1]) as u64).sum::<u64>() as f32 / all.max(1) as f32
}

/// Look for the angle at which the writing is sharpest, up to `most` degrees to either side.
pub(crate) fn slant(ink: &Map<bool>, most: f32) -> Slant {
    let fine = Strips::new(ink);
    let coarse = fine.half();
    // The strips of the coarse one cover twice the pixels at half the size: the same slope fits.
    let n = (most / 0.2).round() as i32;
    let tries: Vec<f32> = (-n..=n).map(|i| i as f32 * 0.2).collect();
    let mut found = parallel::map(tries.len(), |i| coarse.sharp(tries[i], &mut vec![]));
    let Some(best) = (0..found.len()).max_by(|a, b| found[*a].total_cmp(&found[*b])) else { return Slant::default() };
    let usual = part_way(&mut found, 0.5).max(1e-9);
    // Closer and closer, on the fine strips.
    let mut at = tries[best];
    for (by, n) in [(0.05, 5), (0.01, 12)] {
        let near: Vec<f32> = (-n..=n).map(|i| at + i as f32 * by).collect();
        let s = parallel::map(near.len(), |i| fine.sharp(near[i], &mut vec![]));
        let k = (0..s.len()).max_by(|a, b| s[*a].total_cmp(&s[*b])).unwrap_or(0);
        at = near[k];
        let top = s[k];
        if by < 0.02 {
            // Turning by a hair moves no strip by a whole pixel, so the peak has a flat top. Its middle
            // is where the upper half of it balances.
            let half = (s.iter().copied().fold(f32::MAX, f32::min) + top) / 2.;
            let (mut a, mut b) = (0., 0.);
            for (angle, s) in near.iter().zip(&s) {
                let w = (s - half).max(0.);
                a += w * angle;
                b += w;
            }
            if b > 0. {
                at = a / b;
            }
        }
    }
    let peak = coarse.sharp(at, &mut vec![]);
    Slant { degrees: at, sure: peak / usual, lines: changes(&coarse, at) }
}

/// The ink of a page that is letters.
pub(crate) struct Writing {
    pub letters: Map<bool>,
    /// How many letters, or joined pieces of words.
    pub count: usize,
    /// How many letters have their closest neighbour beside them, and how many above or below. Letters
    /// stand closer to each other than lines do.
    pub beside: usize,
    pub below: usize,
}

/// Keep what can be writing: no photos, dark borders, ruled lines or dust. `mm` is a millimetre in pixels.
pub(crate) fn writing(page: &Picture, ink: &Map<bool>, mm: f32) -> Writing {
    let (list, runs): (Vec<Patch>, Vec<Run>) = patches(ink.w, ink.h, |y, row| row.copy_from_slice(ink.row(y)));
    // Letters have bare paper between them. In photos there is none.
    let cell = (2. * mm).max(1.);
    let (cw, ch) = ((ink.w as f32 / cell) as usize + 1, (ink.h as f32 / cell) as usize + 1);
    let mut bright = Map::new(cw, ch, 0f32);
    for y in 0..ink.h {
        let row = page.row(y as u32);
        let at = (y as f32 / cell) as usize * cw;
        for (x, v) in row.iter().enumerate() {
            let b = &mut bright.v[at + (x as f32 / cell) as usize];
            *b = b.max(*v as f32);
        }
    }
    let paper = extreme(&bright, 10, true);
    let keep: Vec<bool> = list
        .iter()
        .map(|p| {
            let (w, h) = (p.w() as f32 / mm, p.h() as f32 / mm);
            let long = w.max(h);
            let share = p.area as f32 / (mm * mm) / (w * h);
            let thin = p.area as f32 / (mm * mm) / long < 0.9 && w.min(h) < 0.12 * long;
            let (x, y) = (((p.left + p.right) as f32 / 2. / cell) as usize, ((p.top + p.bottom) as f32 / 2. / cell) as usize);
            long > 0.35 && !(thin && long > 6.) && (long < 14. || (w.min(h) < 12. && long < 45. && share < 0.5)) && bright.at(x, y) > 0.78 * paper.at(x, y)
        })
        .collect();
    let mut letters = Map::new(ink.w, ink.h, false);
    for r in runs.iter().filter(|r| keep[r.patch as usize]) {
        letters.v[r.y as usize * ink.w + r.from as usize..r.y as usize * ink.w + r.to as usize].fill(true);
    }
    let some: Vec<Patch> = list.iter().zip(&keep).filter(|(_, k)| **k).map(|(p, _)| *p).collect();
    let (beside, below) = neighbours(&some, mm);
    Writing { letters, count: some.len(), beside, below }
}

/// For every letter, whether the closest other one stands beside it or below.
fn neighbours(list: &[Patch], mm: f32) -> (usize, usize) {
    // Dots and commas sit close to letters on any side and would confuse the count.
    let mut l: Vec<Patch> = list.iter().filter(|p| p.w().max(p.h()) as f32 > 1.1 * mm && p.w().max(p.h()) as f32 <= 14. * mm).copied().collect();
    l.sort_by_key(|p| p.left);
    let wide = l.iter().map(|p| p.w()).max().unwrap_or(0);
    let reach = (6. * mm) as u32;
    let votes = parallel::map(l.len().div_ceil(64), |b| {
        let (mut beside, mut below) = (0, 0);
        for i in b * 64..((b + 1) * 64).min(l.len()) {
            let p = &l[i];
            let mut best = (f32::MAX, false);
            let from = l.partition_point(|q| q.left + wide + reach < p.left);
            for (j, q) in l.iter().enumerate().skip(from) {
                if q.left > p.right + reach {
                    break;
                }
                if i == j {
                    continue;
                }
                let dx = q.left as f32 - p.right as f32;
                let dx = dx.max(p.left as f32 - q.right as f32);
                let dy = (q.top as f32 - p.bottom as f32).max(p.top as f32 - q.bottom as f32);
                // Side by side means that they share some height, one below the other that they share width.
                let share = |d: f32, a: u32, b: u32| -d > 0.3 * a.min(b) as f32;
                if dx > dy && share(dy, p.h(), q.h()) && dx < best.0 {
                    best = (dx, true);
                } else if dy > dx && share(dx, p.w(), q.w()) && dy < best.0 {
                    best = (dy, false);
                }
            }
            if best.0 < reach as f32 {
                if best.1 { beside += 1 } else { below += 1 }
            }
        }
        (beside, below)
    });
    votes.iter().fold((0, 0), |s, v| (s.0 + v.0, s.1 + v.1))
}

/// Where the ink of a line of text lies, from its top to its bottom: the shape that tells up from down.
/// Above 0: the page is the right way up. Below: it stands on its head. Near 0: cannot tell.
///
/// Letters reach above the middle of the line more often than below it, in English and in Arabic.
pub(crate) fn upright(letters: &Map<bool>, degrees: f32, mm: f32) -> f32 {
    let slope = degrees.to_radians().tan();
    let wide = (28. * mm) as usize;
    let (mut above, mut below) = (0f64, 0f64);
    for x0 in (0..letters.w).step_by(wide.max(1)) {
        let x1 = (x0 + wide).min(letters.w);
        // The ink in each row of this part of the page, straightened.
        let mut sum = vec![0u32; letters.h];
        for y in 0..letters.h {
            for x in x0..x1 {
                if letters.at(x, y) {
                    let t = y as f32 - (x as f32 - letters.w as f32 / 2.) * slope;
                    if t >= 0. && (t as usize) < sum.len() {
                        sum[t as usize] += 1;
                    }
                }
            }
        }
        let mut y = 0;
        while y < sum.len() {
            if sum[y] == 0 {
                y += 1;
                continue;
            }
            let from = y;
            while y < sum.len() && sum[y] > 0 {
                y += 1;
            }
            let line = &sum[from..y];
            let tall = line.len() as f32 / mm;
            let ink: u32 = line.iter().sum();
            if !(1.6..9.).contains(&tall) || (ink as f32) < 3. * mm * mm {
                continue;
            }
            let mut sorted: Vec<f32> = line.iter().map(|v| *v as f32).collect();
            let full = part_way(&mut sorted, 0.9) * 0.5;
            let (Some(a), Some(b)) = (line.iter().position(|v| *v as f32 >= full), line.iter().rposition(|v| *v as f32 >= full)) else { continue };
            above += line[..a].iter().sum::<u32>() as f64;
            below += line[b + 1..].iter().sum::<u32>() as f64;
        }
    }
    if above + below < 30. { 0. } else { ((above - below) / (above + below)) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of dashes, tilted.
    fn page(degrees: f32) -> Map<bool> {
        let mut m = Map::new(1200, 1700, false);
        let slope = degrees.to_radians().tan();
        for y in 0..m.h {
            for x in 100..1100 {
                let t = y as f32 + 0.5 - (x as f32 - 600.) * slope;
                m.v[y * 1200 + x] = t > 150. && t < 1500. && (t as usize) % 40 < 11 && (x * 7 + (t as usize / 40) * 31) % 60 < 41;
            }
        }
        m
    }

    #[test]
    fn finds_the_angle() {
        // Half a pixel up or down at the ends of the lines cannot be told from none.
        let least = (0.5f32 / 500.).atan().to_degrees();
        for a in [0., 0.03, -0.4, 1.27, -3.3, 7.9, -14.] {
            let s = slant(&page(a), 15.);
            assert!((s.degrees - a).abs() < least && s.sure > 3., "{a}: {s:?}");
        }
    }

    #[test]
    fn has_no_idea_about_noise() {
        let mut m = Map::new(800, 800, false);
        let mut s = 1u32;
        for v in &mut m.v {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *v = s >> 29 == 0;
        }
        assert!(slant(&m, 15.).sure < 1.6);
        assert_eq!(slant(&Map::new(300, 300, false), 15.).lines, 0.);
    }
}
