//! A small description of the usual screen colours (sRGB), which files made for keeping must carry.

pub fn srgb() -> Vec<u8> {
    let fixed = |v: f64| ((v * 65536.).round() as i32).to_be_bytes();
    let xyz = |v: [f64; 3]| {
        let mut d = b"XYZ \0\0\0\0".to_vec();
        v.iter().for_each(|v| d.extend_from_slice(&fixed(*v)));
        d
    };
    let text = "sRGB";
    let mut desc = b"desc\0\0\0\0".to_vec();
    desc.extend_from_slice(&(text.len() as u32 + 1).to_be_bytes());
    desc.extend_from_slice(text.as_bytes());
    // The end of the text, and the same text for two other systems, both empty.
    desc.extend_from_slice(&[0; 1 + 8 + 3 + 67]);
    let mut right = b"text\0\0\0\0".to_vec();
    right.extend_from_slice(b"No copyright, use freely\0");
    let mut curve = b"curv\0\0\0\0".to_vec();
    let n = 256u32;
    curve.extend_from_slice(&n.to_be_bytes());
    for i in 0..n {
        let v = i as f64 / (n - 1) as f64;
        let l = if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        curve.extend_from_slice(&((l * 65535.).round() as u16).to_be_bytes());
    }
    let data = [
        (vec![*b"desc"], desc),
        (vec![*b"cprt"], right),
        (vec![*b"wtpt"], xyz([0.9642, 1., 0.8249])),
        (vec![*b"rXYZ"], xyz([0.43607, 0.22249, 0.01392])),
        (vec![*b"gXYZ"], xyz([0.38515, 0.71687, 0.09708])),
        (vec![*b"bXYZ"], xyz([0.14307, 0.06061, 0.7141])),
        (vec![*b"rTRC", *b"gTRC", *b"bTRC"], curve),
    ];
    let count: usize = data.iter().map(|d| d.0.len()).sum();
    let mut list = (count as u32).to_be_bytes().to_vec();
    let mut body = vec![];
    let start = 128 + 4 + count * 12;
    for (tags, d) in &data {
        for t in tags {
            list.extend_from_slice(t);
            list.extend_from_slice(&((start + body.len()) as u32).to_be_bytes());
            list.extend_from_slice(&(d.len() as u32).to_be_bytes());
        }
        body.extend_from_slice(d);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    let size = start + body.len();
    let mut out = (size as u32).to_be_bytes().to_vec();
    out.extend_from_slice(b"\0\0\0\0");
    out.extend_from_slice(&[2, 0x10, 0, 0]);
    out.extend_from_slice(b"mntrRGB XYZ ");
    for v in [2026u16, 1, 1, 0, 0, 0] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(b"acsp");
    out.extend_from_slice(&[0; 28]);
    for v in [0.9642, 1., 0.8249] {
        out.extend_from_slice(&fixed(v));
    }
    out.resize(128, 0);
    out.extend_from_slice(&list);
    out.extend_from_slice(&body);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn says_its_own_size() {
        let p = super::srgb();
        assert_eq!(u32::from_be_bytes([p[0], p[1], p[2], p[3]]) as usize, p.len());
        assert_eq!(&p[36..40], b"acsp");
    }
}
