//! A font without any shapes. The words behind a scanned page have to be written in some font, but must
//! not be seen; this one has a single, empty letter half as wide as it is high.

fn tag(out: &mut Vec<u8>, v: &[u16]) {
    v.iter().for_each(|v| out.extend_from_slice(&v.to_be_bytes()));
}

fn sum(d: &[u8]) -> u32 {
    d.chunks(4).fold(0u32, |s, c| {
        let mut w = [0; 4];
        w[..c.len()].copy_from_slice(c);
        s.wrapping_add(u32::from_be_bytes(w))
    })
}

/// How far letters reach above and below the line, in thousandths of the size.
pub const UP: i32 = 800;
pub const DOWN: i32 = -200;

/// The font as a TrueType file.
pub fn file() -> Vec<u8> {
    let name = |id: u16, at: u16, n: u16| [3u16, 1, 0x409, id, n * 2, at * 2];
    let text: Vec<u16> = "Unseen".encode_utf16().collect();
    let mut names = vec![];
    let n = text.len() as u16;
    tag(&mut names, &[0, 4, 6 + 4 * 12]);
    for id in [1, 4, 6] {
        tag(&mut names, &name(id, 0, n));
    }
    tag(&mut names, &name(2, n, 7));
    tag(&mut names, &text);
    tag(&mut names, &"Regular".encode_utf16().collect::<Vec<_>>());

    let mut os2 = vec![];
    tag(&mut os2, &[3, 500, 400, 5, 0, 650, 600, 0, 75, 650, 600, 0, 350, 50, 250, 0]);
    os2.extend_from_slice(&[0; 10]);
    os2.extend_from_slice(&[0; 16]);
    os2.extend_from_slice(b"    ");
    tag(&mut os2, &[0x40, 0x20, 0x20, UP as u16, DOWN as u16, 0, UP as u16, (-DOWN) as u16, 0, 0, 0, 0, 500, 700, 0, 0x20, 1]);

    let mut cmap = vec![];
    // One table that knows nothing but the space.
    tag(&mut cmap, &[0, 1, 3, 1, 0, 12, 4, 32, 0, 4, 4, 1, 0, 0x20, 0xFFFF, 0, 0x20, 0xFFFF, (1i16 - 0x20) as u16, 1, 0, 0]);

    let mut head = vec![];
    tag(&mut head, &[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0x000B, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 500, 1000, 0, 8, 2, 0, 0]);
    let mut hhea = vec![];
    tag(&mut hhea, &[1, 0, UP as u16, DOWN as u16, 0, 500, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]);
    let mut maxp = vec![];
    tag(&mut maxp, &[1, 0, 2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut hmtx = vec![];
    tag(&mut hmtx, &[500, 0, 0]);
    let mut post = vec![];
    tag(&mut post, &[3, 0, 0, 0, 0xFF9C, 50, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);

    let tables: [(&[u8; 4], Vec<u8>); 10] = [
        (b"OS/2", os2),
        (b"cmap", cmap),
        (b"glyf", vec![0; 4]),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", vec![0; 6]),
        (b"maxp", maxp),
        (b"name", names),
        (b"post", post),
    ];
    let mut out = vec![];
    tag(&mut out, &[1, 0, tables.len() as u16, 128, 3, 32]);
    let mut at = 12 + tables.len() * 16;
    let mut head_at = 0;
    for (t, d) in &tables {
        out.extend_from_slice(*t);
        for v in [sum(d), at as u32, d.len() as u32] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        if *t == b"head" {
            head_at = at;
        }
        at += d.len().next_multiple_of(4);
    }
    for (_, d) in &tables {
        out.extend_from_slice(d);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let all = 0xB1B0_AFBAu32.wrapping_sub(sum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&all.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sums_are_right() {
        let f = super::file();
        assert_eq!(super::sum(&f), 0xB1B0_AFBA);
        assert!(f.len() < 900, "{}", f.len());
    }
}
