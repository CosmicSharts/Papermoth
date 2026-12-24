//! The small binary format that certificates, keys and signatures are written in.

/// One value: its tag, what is in it, and all of its bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Der<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    pub all: &'a [u8],
}

pub const SEQ: u8 = 0x30;
pub const SET: u8 = 0x31;
pub const INT: u8 = 2;
pub const BITS: u8 = 3;
pub const OCTETS: u8 = 4;
pub const OID: u8 = 6;

impl<'a> Der<'a> {
    /// The first value, and what follows it.
    pub fn next(b: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let tag = *b.first()?;
        // Tags of several bytes are not used here.
        if tag & 0x1f == 0x1f {
            return None;
        }
        let l = *b.get(1)? as usize;
        let (len, at) = if l < 0x80 {
            (l, 2)
        } else {
            let n = l & 0x7f;
            if n == 0 || n > 4 {
                return None;
            }
            (b.get(2..2 + n)?.iter().fold(0usize, |s, x| s << 8 | *x as usize), 2 + n)
        };
        let end = at.checked_add(len)?;
        Some((Self { tag, body: b.get(at..end)?, all: b.get(..end)? }, &b[end..]))
    }
    pub fn one(b: &'a [u8]) -> Option<Self> {
        Self::next(b).map(|v| v.0)
    }
    pub fn kids(&self) -> Vec<Der<'a>> {
        let mut v = vec![];
        let mut b = self.body;
        while let Some((d, r)) = Self::next(b) {
            v.push(d);
            b = r;
        }
        v
    }
    pub fn kid(&self, n: usize) -> Option<Der<'a>> {
        self.kids().into_iter().nth(n)
    }
    /// The part marked with `[n]`.
    pub fn part(&self, n: u8) -> Option<Der<'a>> {
        self.kids().into_iter().find(|k| k.tag & 0xdf == 0x80 | n)
    }
    pub fn is(&self, tag: u8) -> Option<Self> {
        (self.tag == tag).then_some(*self)
    }
    /// `1.2.840.113549` and so on; empty when this is no such number.
    pub fn oid(&self) -> String {
        if self.tag != OID || self.body.is_empty() {
            return String::new();
        }
        let mut v: Vec<u64> = vec![];
        let mut n = 0u64;
        for b in self.body {
            n = n << 7 | (*b & 0x7f) as u64;
            if b & 0x80 == 0 {
                if v.is_empty() {
                    let a = (n / 40).min(2);
                    v.push(a);
                    n -= a * 40;
                }
                v.push(n);
                n = 0;
            }
        }
        v.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
    }
    /// A number without its leading zeros.
    pub fn uint(&self) -> &'a [u8] {
        let n = self.body.iter().take_while(|b| **b == 0).count();
        &self.body[n..]
    }
    pub fn small(&self) -> Option<i64> {
        (self.body.len() <= 8 && !self.body.is_empty()).then(|| self.body.iter().fold(if self.body[0] & 0x80 != 0 { -1 } else { 0 }, |s, b| s << 8 | *b as i64))
    }
    /// The bytes of a string of octets, also when it comes in pieces.
    pub fn octets(&self) -> Vec<u8> {
        if self.tag & 0x20 == 0 {
            return self.body.to_vec();
        }
        self.kids().iter().flat_map(|k| k.octets()).collect()
    }
    /// The bytes of a string of bits.
    pub fn bits(&self) -> &'a [u8] {
        self.body.get(1..).unwrap_or(&[])
    }
    pub fn text(&self) -> String {
        match self.tag & 0x1f {
            // Two bytes for each letter.
            30 => String::from_utf16_lossy(&self.body.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
            28 => self.body.chunks_exact(4).filter_map(|c| char::from_u32(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))).collect(),
            _ => match std::str::from_utf8(self.body) {
                Ok(t) => t.to_string(),
                Err(_) => self.body.iter().map(|b| *b as char).collect(),
            },
        }
    }
    /// A moment, in seconds since 1970.
    pub fn time(&self) -> Option<i64> {
        let t = std::str::from_utf8(self.body).ok()?;
        let long = match self.tag {
            23 => {
                let y: u32 = t.get(..2)?.parse().ok()?;
                format!("{}{t}", if y < 50 { 20 } else { 19 })
            }
            24 => t.to_string(),
            _ => return None,
        };
        // Parts of seconds are of no use here.
        let long = match long.split_once('.') {
            Some((a, b)) => format!("{a}{}", b.trim_start_matches(|c: char| c.is_ascii_digit())),
            None => long,
        };
        // `+0400` is written `+04'00'` in PDF files.
        let long = match long.rfind(['+', '-']) {
            Some(i) if long.len() == i + 5 => format!("{}'{}'", &long[..i + 3], &long[i + 3..]),
            _ => long,
        };
        crate::read_date(&long)
    }
}

/// Some programs write values without their length, with a mark at the end. Give all of them a length.
pub fn settled(b: &[u8]) -> Option<Vec<u8>> {
    fn open(b: &[u8], depth: usize) -> bool {
        depth < 40 && b.get(1) == Some(&0x80) || Der::one(b).is_some_and(|d| d.tag & 0x20 != 0 && depth < 40 && d.kids().iter().any(|k| open(k.all, depth + 1)))
    }
    fn one<'a>(b: &'a [u8], out: &mut Vec<u8>, depth: usize) -> Option<&'a [u8]> {
        if depth > 40 {
            return None;
        }
        if b.get(1) == Some(&0x80) {
            let mut body = vec![];
            let mut rest = &b[2..];
            while !rest.starts_with(&[0, 0]) {
                rest = one(rest, &mut body, depth + 1)?;
            }
            out.extend(tlv(b[0], &body));
            return Some(&rest[2..]);
        }
        let (d, rest) = Der::next(b)?;
        if d.tag & 0x20 != 0 && open(d.all, depth) {
            let mut body = vec![];
            let mut r = d.body;
            while !r.is_empty() {
                r = one(r, &mut body, depth + 1)?;
            }
            out.extend(tlv(d.tag, &body));
        } else {
            out.extend(d.all);
        }
        Some(rest)
    }
    let mut out = vec![];
    one(b, &mut out, 0)?;
    Some(out)
}

pub fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    let n = body.len();
    if n < 0x80 {
        v.push(n as u8);
    } else {
        let b = (n as u32).to_be_bytes();
        let skip = b.iter().take_while(|b| **b == 0).count();
        v.push(0x80 | (4 - skip) as u8);
        v.extend(&b[skip..]);
    }
    v.extend(body);
    v
}
pub fn seq(parts: &[&[u8]]) -> Vec<u8> {
    tlv(SEQ, &parts.concat())
}
/// A set, its parts in the order the rules ask for.
pub fn set(mut parts: Vec<Vec<u8>>) -> Vec<u8> {
    parts.sort();
    tlv(SET, &parts.concat())
}
pub fn oid(t: &str) -> Vec<u8> {
    let v: Vec<u64> = t.split('.').filter_map(|n| n.parse().ok()).collect();
    let mut b = vec![];
    let mut put = |n: u64| {
        let mut p = vec![(n & 0x7f) as u8];
        let mut n = n >> 7;
        while n > 0 {
            p.push((n & 0x7f) as u8 | 0x80);
            n >>= 7;
        }
        b.extend(p.iter().rev());
    };
    put(v[0] * 40 + v[1]);
    v[2..].iter().for_each(|n| put(*n));
    tlv(OID, &b)
}
/// A number that is not negative, from its bytes.
pub fn uint(b: &[u8]) -> Vec<u8> {
    let n = b.iter().take_while(|b| **b == 0).count();
    let mut v = vec![];
    if b.get(n).is_none_or(|b| b & 0x80 != 0) {
        v.push(0);
    }
    v.extend(&b[n..]);
    tlv(INT, &v)
}
pub fn num(n: u64) -> Vec<u8> {
    uint(&n.to_be_bytes())
}
pub fn octets(b: &[u8]) -> Vec<u8> {
    tlv(OCTETS, b)
}
pub fn bits(b: &[u8]) -> Vec<u8> {
    tlv(BITS, &[&[0], b].concat())
}
pub fn null() -> Vec<u8> {
    vec![5, 0]
}
pub fn yes() -> Vec<u8> {
    vec![1, 1, 255]
}
pub fn utf8(t: &str) -> Vec<u8> {
    tlv(12, t.as_bytes())
}
/// `[n]` around whole values.
pub fn around(n: u8, body: &[u8]) -> Vec<u8> {
    tlv(0xa0 | n, body)
}
pub fn time(unix: i64) -> Vec<u8> {
    let (y, mo, d, h, mi, s) = crate::civil(unix);
    if (1950..2050).contains(&y) {
        tlv(23, format!("{:02}{mo:02}{d:02}{h:02}{mi:02}{s:02}Z", y % 100).as_bytes())
    } else {
        tlv(24, format!("{y:04}{mo:02}{d:02}{h:02}{mi:02}{s:02}Z").as_bytes())
    }
}
/// The name of a method, and nothing about it.
pub fn method(id: &str, nothing: bool) -> Vec<u8> {
    let o = oid(id);
    if nothing { seq(&[&o, &null()]) } else { seq(&[&o]) }
}

/// Files with `-----BEGIN …-----` hold the same bytes as text.
pub fn pem(b: &[u8]) -> Vec<(String, Vec<u8>)> {
    let t = String::from_utf8_lossy(b);
    let mut v = vec![];
    let mut rest: &str = &t;
    while let Some(i) = rest.find("-----BEGIN ") {
        rest = &rest[i + 11..];
        let Some(e) = rest.find("-----") else { break };
        let title = rest[..e].to_string();
        rest = &rest[e + 5..];
        let Some(e) = rest.find("-----END ") else { break };
        // Lines with a colon tell about older kinds of encryption.
        let body: String = rest[..e].lines().filter(|l| !l.contains(':')).collect();
        if let Some(d) = crate::create::base64(&body) {
            v.push((title, d));
        }
        rest = &rest[e + 9..];
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers_and_lengths() {
        for t in ["1.2.840.113549.1.7.2", "2.16.840.1.101.3.4.2.1", "2.5.4.3", "1.3.6.1.4.1.311.10.3.12"] {
            assert_eq!(Der::one(&oid(t)).unwrap().oid(), t);
        }
        assert_eq!(oid("1.2.840.113549"), [6, 6, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d]);
        let long = octets(&[7; 300]);
        assert_eq!(&long[..4], [4, 0x82, 1, 44]);
        assert_eq!(Der::one(&long).unwrap().body.len(), 300);
        assert_eq!(uint(&[0, 0, 0x80]), [2, 2, 0, 0x80]);
        assert_eq!(num(0), [2, 1, 0]);
        assert_eq!(Der::one(&num(65537)).unwrap().small(), Some(65537));
        for t in [1_798_068_900, 2_600_000_000] {
            assert_eq!(Der::one(&time(t)).unwrap().time(), Some(t));
        }
        // Cut short, or with a length that is a lie.
        for n in 0..long.len() {
            assert!(Der::one(&long[..n]).is_none());
        }
        assert!(Der::one(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]).is_none());
    }
    #[test]
    fn open_ends() {
        // SEQUENCE { INTEGER 5, [0] { OCTET STRING in two pieces } }, all without lengths.
        let b = [0x30, 0x80, 2, 1, 5, 0xa0, 0x80, 0x24, 0x80, 4, 2, 1, 2, 4, 1, 3, 0, 0, 0, 0, 0, 0];
        let s = settled(&b).unwrap();
        let d = Der::one(&s).unwrap();
        assert_eq!(d.kid(0).unwrap().small(), Some(5));
        assert_eq!(d.part(0).unwrap().kid(0).unwrap().octets(), [1, 2, 3]);
        assert_eq!(settled(&s).unwrap(), s);
        assert!(settled(&b[..12]).is_none());
    }
}
