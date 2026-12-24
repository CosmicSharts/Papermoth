//! The plain picture files that Windows drivers write (BMP).

use crate::{Picture, Trouble};

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn i32_at(b: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

pub(super) fn open(b: &[u8], dpi: f32) -> Result<Picture, Trouble> {
    read(b, dpi).ok_or_else(|| Trouble::Strange("the page is not a picture".into()))
}

fn read(b: &[u8], dpi: f32) -> Option<Picture> {
    if !b.starts_with(b"BM") {
        return None;
    }
    let (start, size) = (i32_at(b, 10)? as usize, i32_at(b, 14)? as usize);
    if size < 40 {
        return None;
    }
    let (w, h) = (i32_at(b, 18)?, i32_at(b, 22)?);
    let bits = u16_at(b, 28)?;
    // 3: the colours say themselves where they are, always blue, green, red in what drivers write.
    if !matches!(i32_at(b, 30)?, 0 | 3) || w <= 0 || w > 1 << 20 {
        return None;
    }
    let w = w as usize;
    let table = 14 + size;
    let start = if start < table || start >= b.len() { table } else { start };
    let row = (w * bits).div_ceil(32) * 4;
    // A feeder does not know the length of a sheet beforehand, and some drivers never fill it in.
    let there = (b.len() - start) / row;
    let rows = if h == 0 { there } else { (h.unsigned_abs() as usize).min(there) };
    if rows == 0 {
        return None;
    }
    // Rows stand upside down unless the height is negative.
    let line = |y: usize| {
        let y = if h < 0 { y } else { rows - 1 - y };
        &b[start + y * row..][..row]
    };
    let mut pixels = vec![];
    let mut colour = true;
    match bits {
        24 | 32 => {
            let n = bits / 8;
            pixels.reserve_exact(w * rows * 3);
            for y in 0..rows {
                for p in line(y)[..w * n].chunks_exact(n) {
                    pixels.extend_from_slice(&[p[2], p[1], p[0]]);
                }
            }
        }
        1 | 8 => {
            let count = (start.saturating_sub(table) / 4).min(1 << bits);
            let mut shades: Vec<[u8; 3]> = (0..count).map(|i| [b[table + i * 4 + 2], b[table + i * 4 + 1], b[table + i * 4]]).collect();
            if shades.is_empty() {
                shades = if bits == 1 { vec![[0; 3], [255; 3]] } else { (0..=255).map(|v| [v; 3]).collect() };
            }
            colour = shades.iter().any(|s| s[0].abs_diff(s[1]).max(s[1].abs_diff(s[2])) > 8);
            shades.resize(256, [255; 3]);
            pixels.reserve_exact(w * rows * if colour { 3 } else { 1 });
            for y in 0..rows {
                let l = line(y);
                for x in 0..w {
                    let s = shades[if bits == 8 { l[x] as usize } else { (l[x / 8] >> (7 - x % 8) & 1) as usize }];
                    if colour { pixels.extend_from_slice(&s) } else { pixels.push(s[1]) }
                }
            }
        }
        _ => return None,
    }
    Some(Picture { width: w as u32, height: rows as u32, colour, dpi, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp(w: i32, h: i32, bits: u16, table: &[[u8; 4]], rows: &[u8]) -> Vec<u8> {
        let start = 54 + table.len() * 4;
        let mut b = b"BM".to_vec();
        b.extend([0; 8]);
        b.extend((start as u32).to_le_bytes());
        b.extend(40u32.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(bits.to_le_bytes());
        b.extend([0; 24]);
        table.iter().for_each(|t| b.extend(t));
        b.extend(rows);
        b
    }

    #[test]
    fn colour_upside_down() {
        // Two rows of one pixel, each filled up to four bytes. The lower one comes first.
        let p = open(&bmp(1, 2, 24, &[], &[1, 2, 3, 0, 4, 5, 6, 0]), 300.).unwrap();
        assert_eq!((p.width, p.height, p.colour), (1, 2, true));
        assert_eq!(p.pixels, [6, 5, 4, 3, 2, 1]);
        let p = open(&bmp(1, -2, 24, &[], &[1, 2, 3, 0, 4, 5, 6, 0]), 300.).unwrap();
        assert_eq!(p.pixels, [3, 2, 1, 6, 5, 4]);
    }

    #[test]
    fn grey_without_a_height() {
        let t: Vec<[u8; 4]> = (0..=255).map(|v| [v, v, v, 0]).collect();
        let p = open(&bmp(3, 0, 8, &t, &[9, 8, 7, 0, 6, 5, 4, 0]), 200.).unwrap();
        assert_eq!((p.height, p.colour), (2, false));
        assert_eq!(p.pixels, [6, 5, 4, 9, 8, 7]);
    }

    #[test]
    fn cut_off() {
        assert!(open(b"BM", 200.).is_err());
        assert!(open(&bmp(1000, 1000, 24, &[], &[0; 8]), 200.).is_err());
    }
}
