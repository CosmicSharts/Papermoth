//! Laying a part of a picture straight. Everything that has to be turned, cut or put in perspective is
//! done in one single step from the original, so that letters are softened only once.

use super::paper::{Pt, Quad};
use crate::{Picture, parallel};

/// Takes a place on the new picture to a place on the old one. Rows of a 3 x 3 matrix.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Way(pub [f64; 9]);

impl Way {
    /// The new picture's corners come from these places.
    pub fn new(w: f32, h: f32, from: &Quad) -> Way {
        let to = super::paper::whole(w, h);
        let mut a = [[0f64; 9]; 8];
        for i in 0..4 {
            let (x, y, u, v) = (to[i].0 as f64, to[i].1 as f64, from[i].0 as f64, from[i].1 as f64);
            a[i * 2] = [x, y, 1., 0., 0., 0., -u * x, -u * y, u];
            a[i * 2 + 1] = [0., 0., 0., x, y, 1., -v * x, -v * y, v];
        }
        for i in 0..8 {
            let best = (i..8).max_by(|p, q| a[*p][i].abs().total_cmp(&a[*q][i].abs())).unwrap_or(i);
            a.swap(i, best);
            let d = a[i][i];
            if d.abs() < 1e-12 {
                return Way([1., 0., 0., 0., 1., 0., 0., 0., 1.]);
            }
            for v in &mut a[i] {
                *v /= d;
            }
            for r in 0..8 {
                if r != i {
                    let f = a[r][i];
                    for c in i..9 {
                        a[r][c] -= f * a[i][c];
                    }
                }
            }
        }
        let mut m = [1.; 9];
        for i in 0..8 {
            m[i] = a[i][8];
        }
        // Without perspective the last row is nothing but rounding.
        if m[6].abs() * (w as f64) < 1e-7 && m[7].abs() * (h as f64) < 1e-7 {
            m[6] = 0.;
            m[7] = 0.;
        }
        Way(m)
    }
    pub fn at(&self, x: f32, y: f32) -> Pt {
        let m = &self.0;
        let (x, y) = (x as f64, y as f64);
        let k = m[6] * x + m[7] * y + m[8];
        (((m[0] * x + m[1] * y + m[2]) / k) as f32, ((m[3] * x + m[4] * y + m[5]) / k) as f32)
    }
}

/// Steps between two pixels.
const FINE: usize = 64;

/// Weights of four pixels in a row for each step in between. Together they are 128.
fn weights() -> [[i32; 4]; FINE] {
    std::array::from_fn(|i| {
        let t = i as f32 / FINE as f32;
        let (t2, t3) = (t * t, t * t * t);
        let w = [-0.5 * t + t2 - 0.5 * t3, 1. - 2.5 * t2 + 1.5 * t3, 0.5 * t + 2. * t2 - 1.5 * t3, -0.5 * t2 + 0.5 * t3];
        let mut k = w.map(|v| (v * 128.).round() as i32);
        k[if t < 0.5 { 1 } else { 2 }] += 128 - k.iter().sum::<i32>();
        k
    })
}

/// The picture seen through `way`. What lies outside becomes white.
pub(crate) fn warp(p: &Picture, way: &Way, w: u32, h: u32) -> Picture {
    let mut out = Picture::filled(w, h, p.colour, p.dpi, 255);
    if p.colour { go::<3>(p, way, &mut out) } else { go::<1>(p, way, &mut out) }
    out
}

fn go<const C: usize>(p: &Picture, way: &Way, out: &mut Picture) {
    let table = weights();
    let (pw, ph, stride) = (p.width as i32, p.height as i32, p.stride());
    let m = way.0;
    let flat = m[6] == 0. && m[7] == 0.;
    let from = &p.pixels[..];
    let row_len = out.stride();
    parallel::bands(&mut out.pixels, row_len, |first, band| {
        for (r, row) in band.chunks_exact_mut(row_len).enumerate() {
            let y = (first + r) as f64 + 0.5;
            for (x, o) in row.as_chunks_mut::<C>().0.iter_mut().enumerate() {
                let x = x as f64 + 0.5;
                let (mut u, mut v) = (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
                if !flat {
                    let k = 1. / (m[6] * x + m[7] * y + 1.);
                    u *= k;
                    v *= k;
                }
                let (u, v) = (((u - 0.5) * FINE as f64).round() as i64, ((v - 0.5) * FINE as f64).round() as i64);
                let (px, py) = ((u >> 6) as i32, (v >> 6) as i32);
                let (wx, wy) = (&table[(u & 63) as usize], &table[(v & 63) as usize]);
                if px >= 1 && py >= 1 && px + 2 < pw && py + 2 < ph {
                    let at = (py as usize - 1) * stride + (px as usize - 1) * C;
                    let mut sum = [0i32; C];
                    for (j, wy) in wy.iter().enumerate() {
                        let four = &from[at + j * stride..at + j * stride + 4 * C];
                        for c in 0..C {
                            sum[c] += wy * (wx[0] * four[c] as i32 + wx[1] * four[C + c] as i32 + wx[2] * four[2 * C + c] as i32 + wx[3] * four[3 * C + c] as i32);
                        }
                    }
                    for c in 0..C {
                        o[c] = ((sum[c] + 8192) >> 14).clamp(0, 255) as u8;
                    }
                } else if px >= -1 && py >= -1 && px <= pw && py <= ph {
                    // At the very edge the last pixel counts for those beyond it.
                    let mut sum = [0i32; C];
                    for (j, wy) in wy.iter().enumerate() {
                        let sy = (py - 1 + j as i32).clamp(0, ph - 1) as usize;
                        for (i, wx) in wx.iter().enumerate() {
                            let sx = (px - 1 + i as i32).clamp(0, pw - 1) as usize;
                            for c in 0..C {
                                sum[c] += wy * wx * from[sy * stride + sx * C + c] as i32;
                            }
                        }
                    }
                    for c in 0..C {
                        o[c] = ((sum[c] + 8192) >> 14).clamp(0, 255) as u8;
                    }
                }
            }
        }
    });
}

/// A part of the picture as it is, without any softening.
pub(crate) fn cut(p: &Picture, left: i32, top: i32, w: u32, h: u32) -> Picture {
    if left == 0 && top == 0 && w == p.width && h == p.height {
        return p.clone();
    }
    let mut out = Picture::filled(w, h, p.colour, p.dpi, 255);
    let (c, s) = (p.channels(), p.stride());
    let row = out.stride();
    let (from, to) = (left.max(0), (left + w as i32).min(p.width as i32));
    if to <= from {
        return out;
    }
    parallel::bands(&mut out.pixels, row, |first, band| {
        for (r, o) in band.chunks_exact_mut(row).enumerate() {
            let y = top + (first + r) as i32;
            if y >= 0 && y < p.height as i32 {
                let src = &p.pixels[y as usize * s + from as usize * c..y as usize * s + to as usize * c];
                o[(from - left) as usize * c..][..src.len()].copy_from_slice(src);
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_ways_change_nothing() {
        let mut p = Picture::filled(90, 70, true, 100., 0);
        for (i, v) in p.pixels.iter_mut().enumerate() {
            *v = (i * 31 % 253) as u8;
        }
        let way = Way::new(90., 70., &super::super::paper::whole(90., 70.));
        assert_eq!(warp(&p, &way, 90, 70), p);
        // A quarter turn: the new top left comes from the old bottom left.
        let turn = Way::new(70., 90., &[(0., 70.), (0., 0.), (90., 0.), (90., 70.)]);
        assert_eq!(warp(&p, &turn, 70, 90), p.turned(1));
        let c = cut(&p, 10, -2, 50, 30);
        assert_eq!(c.row(0), [255; 150]);
        assert_eq!(c.row(2), &p.row(0)[30..180]);
    }

    #[test]
    fn perspective_hits_the_corners() {
        let q = [(12., 8.), (180., 22.), (200., 260.), (3., 240.)];
        let w = Way::new(100., 150., &q);
        for (to, from) in super::super::paper::whole(100., 150.).iter().zip(q) {
            let p = w.at(to.0, to.1);
            assert!((p.0 - from.0).abs() < 1e-3 && (p.1 - from.1).abs() < 1e-3);
        }
    }
}
