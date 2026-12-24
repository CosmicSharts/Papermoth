//! Zip files, as Word and Excel use them.

use flate2::read::DeflateDecoder;
use std::io::Read;

/// All files inside, with their names.
pub fn read(b: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let u16_at = |i: usize| b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as usize);
    let u32_at = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize);
    // The list at the end is the truth; what stands before each file may leave out its size.
    let end = (0..b.len().saturating_sub(21)).rev().take(70_000).find(|i| b[*i..].starts_with(b"PK\x05\x06"))?;
    let n = u16_at(end + 10)?;
    let mut at = u32_at(end + 16)?;
    let mut out = vec![];
    let mut total = 0usize;
    for _ in 0..n {
        if !b.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (how, packed, full) = (u16_at(at + 10)?, u32_at(at + 20)?, u32_at(at + 24)?);
        let (ln, le, lc) = (u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?);
        let head = u32_at(at + 42)?;
        let name = String::from_utf8_lossy(b.get(at + 46..at + 46 + ln)?).into_owned();
        at += 46 + ln + le + lc;
        let start = head + 30 + u16_at(head + 26)? + u16_at(head + 28)?;
        let data = b.get(start..start + packed)?;
        // A small file must not blow up into an endless one.
        total += full;
        if total > 2_000_000_000 {
            return None;
        }
        let v = match how {
            0 => data.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(full.min(1 << 26));
                DeflateDecoder::new(data).take(full as u64 + 1).read_to_end(&mut v).ok()?;
                v
            }
            _ => return None,
        };
        out.push((name, v));
    }
    Some(out)
}

pub fn write(files: &[(&str, &[u8])]) -> Vec<u8> {
    use flate2::{Compression, Crc, write::DeflateEncoder};
    use std::io::Write;
    let mut out = vec![];
    let mut list = vec![];
    for (n, d) in files {
        let mut crc = Crc::new();
        crc.update(d);
        let mut e = DeflateEncoder::new(vec![], Compression::default());
        let _ = e.write_all(d);
        let z = e.finish().unwrap_or_default();
        let (how, z) = if z.len() < d.len() { (8u16, z) } else { (0, d.to_vec()) };
        let at = out.len() as u32;
        // Version, flags (names are UTF-8), method, time and day (1 January 1980).
        let mut h = vec![];
        h.extend(20u16.to_le_bytes());
        h.extend(0x800u16.to_le_bytes());
        h.extend(how.to_le_bytes());
        h.extend(0u16.to_le_bytes());
        h.extend(0x21u16.to_le_bytes());
        h.extend(crc.sum().to_le_bytes());
        h.extend((z.len() as u32).to_le_bytes());
        h.extend((d.len() as u32).to_le_bytes());
        h.extend((n.len() as u16).to_le_bytes());
        h.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&h);
        out.extend(n.as_bytes());
        out.extend(&z);
        list.extend(b"PK\x01\x02");
        list.extend(20u16.to_le_bytes());
        list.extend(&h);
        list.extend([0; 10]);
        list.extend(at.to_le_bytes());
        list.extend(n.as_bytes());
    }
    let (at, len) = (out.len() as u32, list.len() as u32);
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend(len.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// Undo gzip.
pub fn unpack(b: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut v = vec![];
    let _ = flate2::read::GzDecoder::new(b).read_to_end(&mut v);
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn there_and_back() {
        let long = "word ".repeat(1000);
        let z = super::write(&[("a/b.xml", long.as_bytes()), ("é.txt", b"x")]);
        let r = super::read(&z).unwrap();
        assert_eq!(r[0], ("a/b.xml".to_string(), long.into_bytes()));
        assert_eq!(r[1], ("é.txt".to_string(), b"x".to_vec()));
        assert!(z.len() < 1000);
    }
}
