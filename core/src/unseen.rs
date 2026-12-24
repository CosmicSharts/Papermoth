//! Words behind scanned pages: text that is not seen, but can be found, marked and copied.

use crate::doc::Doc;
use crate::fonts::ins;
use crate::obj::*;
use crate::script;
use kurbo::{Affine, Rect};
use std::fmt::Write as _;

/// A word and where it stands on the page as it is seen: points from the top left.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub area: Rect,
}

/// A line, its words in reading order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub words: Vec<Word>,
    pub area: Rect,
    pub rtl: bool,
}

/// What the words are marked with, so that they can be found and taken away again.
const MARK: &[u8] = b"/Span <</Papermoth /Words>> BDC";
const UP: i32 = 800;
const DOWN: i32 = -200;

impl Doc {
    /// Put the words that were read behind the pages. Those from an earlier time go away.
    pub fn add_unseen(&mut self, pages: &[(Id, Vec<Row>)]) {
        let mut font = None;
        for (page, rows) in pages {
            self.drop_unseen(*page);
            if rows.iter().all(|r| r.words.is_empty()) {
                continue;
            }
            let font = *font.get_or_insert_with(|| self.unseen_font());
            let (w, h) = self.page_size(*page);
            let mut c = String::from("BT 3 Tr\n");
            rows.iter().for_each(|r| row(&mut c, r, h));
            c.push_str("ET\n");
            let form = self.add(Stream::new(
                dict! {"Type" => name("XObject"), "Subtype" => name("Form"), "BBox" => Rect::new(0., 0., w, h), "Resources" => dict!{"Font" => dict!{"F" => font}}},
                c.as_bytes(),
            ));
            let key = self.free_key(*page, "XObject", "Rc");
            self.add_resource(*page, "XObject", &key, form);
            let m = self.page_matrix(*page).inverse() * Affine::new([1., 0., 0., -1., 0., h]);
            let mut b = MARK.to_vec();
            b.extend(b"\nq\n");
            ins(&mut b, &m.as_coeffs(), "cm");
            b.extend(format!("/{} Do\nQ\nEMC\n", key.text()).as_bytes());
            self.add_content(*page, &b, true);
        }
    }

    pub fn has_unseen(&self, page: Id) -> bool {
        self.contents(page).iter().any(|c| c.as_ref_id().and_then(|i| self.data(i)).is_some_and(|d| d.starts_with(MARK)))
    }

    /// Take away the words that `add_unseen` put behind a page.
    pub fn drop_unseen(&mut self, page: Id) -> bool {
        let v = self.contents(page);
        let keep: Vec<Obj> = v.iter().filter(|c| !c.as_ref_id().and_then(|i| self.data(i)).is_some_and(|d| d.starts_with(MARK))).cloned().collect();
        let any = keep.len() < v.len();
        if any {
            self.edit(page, |d| {
                d.set("Contents", keep);
            });
        }
        any
    }

    /// A font whose letters have no shape, all half as wide as high. Its codes are the characters themselves.
    fn unseen_font(&mut self) -> Id {
        let f = file();
        let mut dict = Dict::new();
        dict.set("Length1", f.len() as i64);
        let file = self.add(Stream::new(dict, &f));
        let about = self.add(dict! {
            "Type" => name("FontDescriptor"), "FontName" => name("Unseen"), "Flags" => 4, "FontBBox" => vec![Obj::from(0), DOWN.into(), 500.into(), UP.into()],
            "ItalicAngle" => 0, "Ascent" => UP, "Descent" => DOWN, "CapHeight" => 700, "StemV" => 80, "MissingWidth" => 500, "FontFile2" => file,
        });
        // Every character has the same, empty shape.
        let shapes = self.add(Stream::new(Dict::new(), &[0, 1].repeat(65536)));
        let letters = self.add(dict! {
            "Type" => name("Font"), "Subtype" => name("CIDFontType2"), "BaseFont" => name("Unseen"),
            "CIDSystemInfo" => dict!{"Registry" => text("Adobe"), "Ordering" => text("Identity"), "Supplement" => 0},
            "DW" => 500, "FontDescriptor" => about, "CIDToGIDMap" => shapes,
        });
        let names = self.add(Stream::new(Dict::new(), names().as_bytes()));
        self.add(dict! {
            "Type" => name("Font"), "Subtype" => name("Type0"), "BaseFont" => name("Unseen"), "Encoding" => name("Identity-H"),
            "DescendantFonts" => vec![Obj::Ref(letters)], "ToUnicode" => names,
        })
    }
}

/// One line. Everything goes from left to right, as it looks: the letters of an Arabic word from its last to its first.
/// That is how files with Arabic in them have always been, and every reader turns it round again.
fn row(c: &mut String, r: &Row, page: f64) {
    let size = (r.area.y1 - r.area.y0).clamp(1., 400.);
    let base = page - r.area.y1 - size * DOWN as f64 / 1000.;
    let _ = writeln!(c, "/F {size:.2} Tf");
    let mut show = |units: &[u16], from: f64, to: f64| {
        // Letters are half as wide as high; stretch them to the width of the word.
        let stretch = (to - from).max(0.1) / (units.len().max(1) as f64 * size * 0.5) * 100.;
        let _ = write!(c, "{stretch:.1} Tz 1 0 0 1 {from:.2} {base:.2} Tm<");
        units.iter().for_each(|u| {
            let _ = write!(c, "{u:04X}");
        });
        c.push_str(">Tj\n");
    };
    let mut words: Vec<_> = r.words.iter().filter(|w| !w.text.is_empty()).map(|w| (w.area.x0, w.area.x1, looks(&w.text))).collect();
    words.sort_by(|a, b| a.0.total_cmp(&b.0));
    const SPACE: &[u16] = &[32];
    // Lines end with a space, so that whole sentences can be marked and found.
    if let Some(w) = words.first().filter(|_| r.rtl) {
        show(SPACE, w.0 - 0.2 * size, w.0);
    }
    for (i, w) in words.iter().enumerate() {
        show(&w.2, w.0, w.1);
        match words.get(i + 1) {
            Some(n) => show(SPACE, w.1.min(n.0 - 0.05 * size), n.0),
            None if !r.rtl => show(SPACE, w.1, w.1 + 0.2 * size),
            None => {}
        }
    }
}

/// The letters of a word from left to right, as they are seen.
fn looks(word: &str) -> Vec<u16> {
    if !word.chars().any(script::is_rtl) {
        return word.encode_utf16().collect();
    }
    // Numbers and Latin letters inside an Arabic word keep their direction.
    let mut parts: Vec<(bool, String)> = vec![];
    for c in word.chars() {
        let ltr = c.is_numeric() || c.is_alphabetic() && !script::is_rtl(c);
        match parts.last_mut() {
            Some(p) if p.0 == ltr => p.1.push(c),
            _ => parts.push((ltr, c.into())),
        }
    }
    let s: String = parts.iter().rev().map(|(ltr, t)| if *ltr { t.clone() } else { t.chars().rev().map(script::mirror).collect() }).collect();
    s.encode_utf16().collect()
}

/// Says that every number in the text is simply the character with that number.
fn names() -> String {
    let mut s = String::from(
        "/CIDInit/ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo<</Registry(Adobe)/Ordering(UCS)/Supplement 0>>def\n/CMapName/Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000><FFFF>\nendcodespacerange\n",
    );
    for part in (0..256u32).collect::<Vec<_>>().chunks(100) {
        let _ = writeln!(s, "{} beginbfrange", part.len());
        for h in part {
            let _ = writeln!(s, "<{h:02X}00><{h:02X}FF><{h:02X}00>");
        }
        s.push_str("endbfrange\n");
    }
    s.push_str("endcmap\nCMapName currentdict/CMap defineresource pop\nend\nend\n");
    s
}

// ---- The font ----------------------------------------------------------------------------

fn put(out: &mut Vec<u8>, v: &[u16]) {
    v.iter().for_each(|v| out.extend_from_slice(&v.to_be_bytes()));
}
fn sum(d: &[u8]) -> u32 {
    d.chunks(4).fold(0u32, |s, c| {
        let mut w = [0; 4];
        w[..c.len()].copy_from_slice(c);
        s.wrapping_add(u32::from_be_bytes(w))
    })
}
/// A TrueType file with one letter that is empty.
fn file() -> Vec<u8> {
    let title: Vec<u16> = "Unseen".encode_utf16().collect();
    let n = title.len() as u16;
    let entry = |id: u16, at: u16, n: u16| [3u16, 1, 0x409, id, n * 2, at * 2];
    let mut names = vec![];
    put(&mut names, &[0, 4, 6 + 4 * 12]);
    for id in [1, 4, 6] {
        put(&mut names, &entry(id, 0, n));
    }
    put(&mut names, &entry(2, n, 7));
    put(&mut names, &title);
    put(&mut names, &"Regular".encode_utf16().collect::<Vec<_>>());

    let mut os2 = vec![];
    put(&mut os2, &[3, 500, 400, 5, 0, 650, 600, 0, 75, 650, 600, 0, 350, 50, 250, 0]);
    os2.extend_from_slice(&[0; 26]);
    os2.extend_from_slice(b"    ");
    put(&mut os2, &[0x40, 0x20, 0x20, UP as u16, DOWN as u16, 0, UP as u16, (-DOWN) as u16, 0, 0, 0, 0, 500, 700, 0, 0x20, 1]);
    // One table that knows nothing but the space.
    let mut cmap = vec![];
    put(&mut cmap, &[0, 1, 3, 1, 0, 12, 4, 32, 0, 4, 4, 1, 0, 0x20, 0xFFFF, 0, 0x20, 0xFFFF, (1i16 - 0x20) as u16, 1, 0, 0]);
    let mut head = vec![];
    put(&mut head, &[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0x000B, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 500, 1000, 0, 8, 2, 0, 0]);
    let mut hhea = vec![];
    put(&mut hhea, &[1, 0, UP as u16, DOWN as u16, 0, 500, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]);
    let mut maxp = vec![];
    put(&mut maxp, &[1, 0, 2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut hmtx = vec![];
    put(&mut hmtx, &[500, 0, 0]);
    let mut post = vec![];
    put(&mut post, &[3, 0, 0, 0, 0xFF9C, 50, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);

    let tables: [(&[u8; 4], Vec<u8>); 10] = [
        (b"OS/2", os2), (b"cmap", cmap), (b"glyf", vec![0; 4]), (b"head", head), (b"hhea", hhea),
        (b"hmtx", hmtx), (b"loca", vec![0; 6]), (b"maxp", maxp), (b"name", names), (b"post", post),
    ];
    let mut out = vec![];
    put(&mut out, &[1, 0, tables.len() as u16, 128, 3, 32]);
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
    use super::*;
    use crate::images::Pixels;
    use crate::render::Painter;
    use crate::search::{Query, find};

    fn word(t: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> Word {
        Word { text: t.into(), area: Rect::new(x0, y0, x1, y1) }
    }
    fn rows() -> Vec<Row> {
        vec![
            Row { words: vec![word("Hello", 50., 40., 100., 54.), word("world", 106., 40., 160., 54.)], area: Rect::new(50., 40., 160., 54.), rtl: false },
            // Read from the right: the first word stands on the right.
            Row { words: vec![word("السلام", 150., 80., 200., 96.), word("عليكم", 95., 80., 143., 96.)], area: Rect::new(95., 80., 200., 96.), rtl: true },
        ]
    }

    #[test]
    fn found_but_not_seen() {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 300., 200.);
        let pic = d.add_pixels(&Pixels { w: 30, h: 20, n: 1, data: (0..600).map(|i| (i % 251) as u8).collect() });
        d.stamp_page(p, pic, Affine::new([300., 0., 0., 200., 0., 0.]), false, None);
        let mut painter = Painter::new();
        for turn in [0, 90, 180, 270] {
            let mut e = d.clone();
            e.rotate_page(p, turn);
            let before = painter.whole(&e, p, 1., &Default::default());
            e.add_unseen(&[(p, rows())]);
            assert!(e.has_unseen(p));
            assert_eq!(painter.whole(&e, p, 1., &Default::default()).rgba, before.rgba, "nothing may be seen, turned by {turn}");
            let t = painter.text(&e, p, &Default::default()).0;
            let plain = t.plain();
            assert!(plain.contains("Hello world"), "{turn}: {plain:?}");
            assert!(plain.contains("السلام عليكم"), "{turn}: {plain:?}");
            let q = Query { words: "world".into(), ..Default::default() };
            let hits = find(&t, &q);
            assert_eq!(hits.len(), 1);
            // The letters stand where they were read, also on a turned page.
            let r = t.quads(hits[0].clone())[0];
            let m = e.page_matrix(p);
            let b = r.iter().fold(Rect::from_points(m * r[0], m * r[0]), |b, q| b.union_pt(m * *q));
            assert!((b.x0 - 106.).abs() < 1.5 && (b.x1 - 160.).abs() < 1.5 && b.y0 > 36. && b.y1 < 58., "{turn}: {b:?}");
            // A second reading takes the place of the first.
            e.add_unseen(&[(p, vec![rows().remove(0)])]);
            assert!(!painter.text(&e, p, &Default::default()).0.plain().contains("السلام"));
            assert!(e.drop_unseen(p) && !e.has_unseen(p) && painter.text(&e, p, &Default::default()).0.plain().trim().is_empty());
        }
    }

    #[test]
    fn a_sound_font() {
        let f = file();
        assert_eq!(sum(&f), 0xB1B0_AFBA);
        assert!(f.len() < 900);
        assert_eq!(String::from_utf16(&looks("(مادة12)")).unwrap(), "(12ةدام)");
    }
}
