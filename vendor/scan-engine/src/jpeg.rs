//! Writing JPEG files. Pages are cut into bands that are packed at the same time, and the code tables
//! are made to measure for each page, which saves about a tenth.

use crate::{Picture, parallel};

const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57,
    50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
#[rustfmt::skip]
const LIGHT: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62,
    18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
#[rustfmt::skip]
const HUE: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

type Block = [[f32; 8]; 8];
/// How often each code is needed: for light and hue, first values and the rest.
type Counts = [[u32; 257]; 4];

/// A code table: for each symbol its bits and their number, and the lists that go into the file.
#[derive(Default)]
struct Table {
    code: Vec<(u32, u32)>,
    lengths: [u8; 16],
    symbols: Vec<u8>,
}

impl Table {
    /// The best table for these counts, with no code longer than 16 bits. This is the way the standard
    /// describes in its annex K.
    fn best(counts: &[u32; 257]) -> Table {
        let mut freq: Vec<u64> = counts.iter().map(|c| *c as u64).collect();
        // Keeps the code of only ones free, which the standard forbids.
        freq[256] = 1;
        let mut size = [0usize; 257];
        let mut next = [usize::MAX; 257];
        loop {
            let least = |skip: usize| {
                let mut best = usize::MAX;
                for i in 0..257 {
                    if freq[i] > 0 && i != skip && (best == usize::MAX || freq[i] <= freq[best]) {
                        best = i;
                    }
                }
                best
            };
            let a = least(usize::MAX);
            let b = least(a);
            if b == usize::MAX {
                break;
            }
            freq[a] += freq[b];
            freq[b] = 0;
            let mut i = a;
            size[i] += 1;
            while next[i] != usize::MAX {
                i = next[i];
                size[i] += 1;
            }
            next[i] = b;
            let mut i = b;
            size[i] += 1;
            while next[i] != usize::MAX {
                i = next[i];
                size[i] += 1;
            }
        }
        let mut bits = [0usize; 64];
        for s in size {
            bits[s.min(63)] += 1;
        }
        bits[0] = 0;
        for i in (17..64).rev() {
            while bits[i] > 0 {
                let mut j = i - 2;
                while bits[j] == 0 {
                    j -= 1;
                }
                bits[i] -= 2;
                bits[i - 1] += 1;
                bits[j + 1] += 2;
                bits[j] -= 1;
            }
        }
        // Take out the one that was only there to keep the ones free.
        if let Some(i) = (1..=16).rev().find(|i| bits[*i] > 0) {
            bits[i] -= 1;
        }
        let mut t = Table { code: vec![(0, 0); 256], ..Default::default() };
        let mut order: Vec<usize> = (0..256).filter(|i| size[*i] > 0).collect();
        order.sort_by_key(|i| (size[*i], *i));
        t.symbols = order.iter().map(|i| *i as u8).collect();
        let (mut code, mut k) = (0u32, 0);
        for l in 1..=16 {
            t.lengths[l - 1] = bits[l] as u8;
            for _ in 0..bits[l] {
                if let Some(s) = order.get(k) {
                    t.code[*s] = (code, l as u32);
                }
                code += 1;
                k += 1;
            }
            code <<= 1;
        }
        t
    }
}

fn turn(b: &Block) -> Block {
    let mut t = [[0.; 8]; 8];
    for (y, r) in b.iter().enumerate() {
        for (x, v) in r.iter().enumerate() {
            t[x][y] = *v;
        }
    }
    t
}

/// The transform at the heart of JPEG, down all eight columns at once.
fn columns(d: &mut Block) {
    for i in 0..8 {
        let (t0, t7) = (d[0][i] + d[7][i], d[0][i] - d[7][i]);
        let (t1, t6) = (d[1][i] + d[6][i], d[1][i] - d[6][i]);
        let (t2, t5) = (d[2][i] + d[5][i], d[2][i] - d[5][i]);
        let (t3, t4) = (d[3][i] + d[4][i], d[3][i] - d[4][i]);
        let (e0, e3) = (t0 + t3, t0 - t3);
        let (e1, e2) = (t1 + t2, t1 - t2);
        d[0][i] = e0 + e1;
        d[4][i] = e0 - e1;
        let z1 = (e2 + e3) * std::f32::consts::FRAC_1_SQRT_2;
        d[2][i] = e3 + z1;
        d[6][i] = e3 - z1;
        let (o0, o1, o2) = (t4 + t5, t5 + t6, t6 + t7);
        let z5 = (o0 - o2) * 0.382_683_43;
        let z2 = 0.541_196_1 * o0 + z5;
        let z4 = 1.306_563 * o2 + z5;
        let z3 = o1 * std::f32::consts::FRAC_1_SQRT_2;
        let (a, b) = (t7 + z3, t7 - z3);
        d[5][i] = b + z2;
        d[3][i] = b - z2;
        d[1][i] = a + z4;
        d[7][i] = a - z4;
    }
}

struct Quant {
    file: [u8; 64],
    factor: Block,
}
impl Quant {
    fn new(base: &[u16; 64], quality: u8) -> Self {
        let q = quality.clamp(1, 100) as u32;
        let scale = if q < 50 { 5000 / q } else { 200 - q * 2 };
        let aan = [1., 1.387_039_8, 1.306_563, 1.175_875_6, 1., 0.785_694_96, 0.541_196_1, 0.275_899_38];
        let (mut file, mut factor) = ([0; 64], [[0.; 8]; 8]);
        for i in 0..64 {
            let v = ((base[i] as u32 * scale + 50) / 100).clamp(1, 255);
            file[i] = v as u8;
            factor[i / 8][i % 8] = 1. / (v as f32 * aan[i / 8] * aan[i % 8] * 8.);
        }
        Quant { file, factor }
    }
    fn block(&self, mut b: Block, out: &mut Vec<i16>) {
        columns(&mut b);
        let mut b = turn(&b);
        columns(&mut b);
        let b = turn(&b);
        let mut v = [0i16; 64];
        for y in 0..8 {
            for x in 0..8 {
                v[y * 8 + x] = (b[y][x] * self.factor[y][x]).round_ties_even() as i16;
            }
        }
        out.extend(ZIGZAG.iter().map(|z| v[*z as usize]));
    }
}

fn size_of(v: i32) -> u32 {
    32 - v.unsigned_abs().leading_zeros()
}

/// Go through the numbers of a band the way they are written, telling `f` the table, the symbol and the
/// extra bits.
fn symbols(coef: &[i16], kinds: &[usize], mut f: impl FnMut(usize, u8, u32, u32)) {
    let mut last = [0i32; 3];
    for (b, block) in coef.chunks_exact(64).enumerate() {
        // Which part of the picture: 0 light, 1 and 2 hue.
        let part = kinds[b % kinds.len()];
        let table = if part == 0 { 0 } else { 2 };
        let bits = |v: i32, n: u32| (if v < 0 { v - 1 } else { v }) as u32 & ((1 << n) - 1);
        let d = block[0] as i32 - last[part];
        last[part] = block[0] as i32;
        let n = size_of(d);
        f(table, n as u8, bits(d, n), n);
        let end = block.iter().rposition(|v| *v != 0).unwrap_or(0);
        let mut run = 0;
        for v in &block[1..=end.max(0)] {
            if *v == 0 {
                run += 1;
                continue;
            }
            while run > 15 {
                f(table + 1, 0xF0, 0, 0);
                run -= 16;
            }
            let v = *v as i32;
            let n = size_of(v);
            f(table + 1, (run << 4) as u8 | n as u8, bits(v, n), n);
            run = 0;
        }
        if end < 63 {
            f(table + 1, 0, 0, 0);
        }
    }
}

/// Write a picture as a JPEG file. `quality` as usual from 1 to 100; 80 is good for pages.
pub(crate) fn write(p: &Picture, quality: u8) -> Vec<u8> {
    let (w, h, c) = (p.width.max(1) as usize, p.height.max(1) as usize, p.channels());
    if p.pixels.is_empty() || w > 65_500 || h > 65_500 {
        return vec![];
    }
    // Hue at half the size, unless the best quality is asked for.
    let half = p.colour && quality < 92;
    let side = if half { 16 } else { 8 };
    let kinds: &[usize] = if !p.colour {
        &[0]
    } else if half {
        &[0, 0, 0, 0, 1, 2]
    } else {
        &[0, 1, 2]
    };
    let (light, hue) = (Quant::new(&LIGHT, quality), Quant::new(&HUE, quality));
    let (across, down) = (w.div_ceil(side), h.div_ceil(side));
    let each = (down.div_ceil(parallel::threads() * 2)).clamp(1, 65_535 / across.max(1)).max(1);
    let bands = down.div_ceil(each);
    let row = |y: usize| {
        let y = y.min(h - 1);
        &p.pixels[y * w * c..(y + 1) * w * c]
    };
    let work = parallel::map(bands, |band| {
        let rows = (band * each)..((band + 1) * each).min(down);
        let mut coef: Vec<i16> = Vec::with_capacity(rows.len() * across * kinds.len() * 64);
        for my in rows {
            let lines: [&[u8]; 16] = std::array::from_fn(|i| row(my * side + i.min(side - 1)));
            for mx in 0..across {
                if !p.colour {
                    let mut b = [[0.; 8]; 8];
                    for (l, o) in lines.iter().zip(&mut b) {
                        for (x, o) in o.iter_mut().enumerate() {
                            *o = l[(mx * 8 + x).min(w - 1)] as f32 - 128.;
                        }
                    }
                    light.block(b, &mut coef);
                    continue;
                }
                let mut ycc = [[[0f32; 16]; 16]; 3];
                for y in 0..side {
                    let l = lines[y];
                    let mut rgb = [[0f32; 16]; 3];
                    for x in 0..side {
                        let i = (mx * side + x).min(w - 1) * 3;
                        for k in 0..3 {
                            rgb[k][x] = l[i + k] as f32;
                        }
                    }
                    for x in 0..side {
                        let (r, g, b) = (rgb[0][x], rgb[1][x], rgb[2][x]);
                        ycc[0][y][x] = 0.299 * r + 0.587 * g + 0.114 * b - 128.;
                        ycc[1][y][x] = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
                        ycc[2][y][x] = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
                    }
                }
                for by in 0..side / 8 {
                    for bx in 0..side / 8 {
                        light.block(std::array::from_fn(|y| std::array::from_fn(|x| ycc[0][by * 8 + y][bx * 8 + x])), &mut coef);
                    }
                }
                for part in &ycc[1..] {
                    let b: Block = if half {
                        std::array::from_fn(|y| {
                            std::array::from_fn(|x| {
                                let (a, b) = (&part[y * 2], &part[y * 2 + 1]);
                                (a[x * 2] + a[x * 2 + 1] + b[x * 2] + b[x * 2 + 1]) * 0.25
                            })
                        })
                    } else {
                        std::array::from_fn(|y| std::array::from_fn(|x| part[y][x]))
                    };
                    hue.block(b, &mut coef);
                }
            }
        }
        let mut counts: Counts = [[0; 257]; 4];
        symbols(&coef, kinds, |t, s, _, _| counts[t][s as usize] += 1);
        (coef, counts)
    });
    let mut counts: Counts = [[0; 257]; 4];
    for (_, c) in &work {
        for (a, b) in counts.iter_mut().flatten().zip(c.iter().flatten()) {
            *a += b;
        }
    }
    let tables: Vec<Table> = counts.iter().take(if p.colour { 4 } else { 2 }).map(Table::best).collect();
    let packed = parallel::map(bands, |i| {
        let mut out: Vec<u8> = Vec::with_capacity(work[i].0.len() / 12);
        let (mut acc, mut n) = (0u64, 0u32);
        let mut put = |code: u32, len: u32, out: &mut Vec<u8>| {
            acc = acc << len | code as u64;
            n += len;
            while n >= 8 {
                n -= 8;
                let b = (acc >> n) as u8;
                out.push(b);
                if b == 0xFF {
                    out.push(0);
                }
            }
        };
        symbols(&work[i].0, kinds, |t, s, extra, len| {
            let (code, l) = tables[t].code[s as usize];
            put(code, l, &mut out);
            put(extra, len, &mut out);
        });
        // Fill the last byte with ones.
        put(0x7F, 7, &mut out);
        out
    });

    let mut f: Vec<u8> = Vec::with_capacity(packed.iter().map(Vec::len).sum::<usize>() + 1200);
    let part = |f: &mut Vec<u8>, mark: u8, data: &[u8]| {
        f.extend([0xFF, mark]);
        f.extend(((data.len() + 2) as u16).to_be_bytes());
        f.extend(data);
    };
    f.extend([0xFF, 0xD8]);
    let dpi = (p.dpi.round().clamp(1., 65_535.) as u16).to_be_bytes();
    part(&mut f, 0xE0, &[b'J', b'F', b'I', b'F', 0, 1, 1, 1, dpi[0], dpi[1], dpi[0], dpi[1], 0, 0]);
    for (i, q) in [&light, &hue].iter().take(if p.colour { 2 } else { 1 }).enumerate() {
        let mut d = vec![i as u8];
        d.extend(ZIGZAG.iter().map(|z| q.file[*z as usize]));
        part(&mut f, 0xDB, &d);
    }
    let mut d = vec![8];
    d.extend((h as u16).to_be_bytes());
    d.extend((w as u16).to_be_bytes());
    if p.colour {
        d.extend([3, 1, if half { 0x22 } else { 0x11 }, 0, 2, 0x11, 1, 3, 0x11, 1]);
    } else {
        d.extend([1, 1, 0x11, 0]);
    }
    part(&mut f, 0xC0, &d);
    for (t, id) in tables.iter().zip([0x00, 0x10, 0x01, 0x11]) {
        let mut d = vec![id];
        d.extend(t.lengths);
        d.extend(&t.symbols);
        part(&mut f, 0xC4, &d);
    }
    if bands > 1 {
        part(&mut f, 0xDD, &((each * across) as u16).to_be_bytes());
    }
    if p.colour {
        part(&mut f, 0xDA, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);
    } else {
        part(&mut f, 0xDA, &[1, 1, 0x00, 0, 63, 0]);
    }
    for (i, b) in packed.iter().enumerate() {
        if i > 0 {
            f.extend([0xFF, 0xD0 + ((i - 1) % 8) as u8]);
        }
        f.extend(b);
    }
    f.extend([0xFF, 0xD9]);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(w: u32, h: u32, colour: bool) -> Picture {
        let mut p = Picture::filled(w, h, colour, 300., 255);
        let c = p.channels();
        for y in 0..h as usize {
            for x in 0..w as usize {
                for k in 0..c {
                    let v = 128. + 90. * ((x as f32 / (9. + k as f32 * 7.)).sin() * (y as f32 / 13.).cos());
                    p.pixels[(y * w as usize + x) * c + k] = if (x / 40 + y / 30) % 3 == 0 { 255 } else { v as u8 };
                }
            }
        }
        p
    }

    #[test]
    fn what_is_written_can_be_read() {
        for (w, h) in [(1, 1), (7, 9), (16, 16), (333, 517), (1000, 40)] {
            for colour in [false, true] {
                for q in [40, 80, 95] {
                    let p = wave(w, h, colour);
                    let f = write(&p, q);
                    let r = Picture::open(&f).unwrap();
                    assert_eq!((r.width, r.height, r.colour, r.dpi), (w, h, colour, 300.));
                    let err: f64 = p.pixels.iter().zip(&r.pixels).map(|(a, b)| (*a as f64 - *b as f64).powi(2)).sum::<f64>() / p.pixels.len() as f64;
                    let limit = if q == 95 { 30. } else if q == 80 { 130. } else { 420. };
                    assert!(err < limit, "{w}x{h} colour {colour} quality {q}: {err}");
                }
            }
        }
    }
}
