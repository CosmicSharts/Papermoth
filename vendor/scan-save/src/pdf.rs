//! Writes the PDF: every page is its picture, with the words that were read lying unseen behind it, so
//! that people can search, mark and copy them. It keeps to the rules for files that are to be kept for a
//! long time (PDF/A-2u): everything needed is inside, nothing points elsewhere.

use crate::ready::Pack;
use crate::{Date, Ready, font, profile};
use flate2::{Compression, write::ZlibEncoder};
use scan_engine::{Line, Reading};
use std::fmt::Write as _;
use std::io::{self, Write};

/// What the file says about itself. It names no person and no computer.
#[derive(Clone, Debug, Default)]
pub struct Details {
    pub title: String,
    /// The program that made it.
    pub program: String,
    pub made: Date,
}

pub struct Page<'a> {
    pub image: &'a Ready,
    pub text: Option<&'a Reading>,
}

/// Object numbers that are known before the first page is written.
const CATALOG: usize = 1;
const PAGES: usize = 2;
const INFO: usize = 3;
const META: usize = 4;
const PROFILE: usize = 5;
const FONT: usize = 6;
const LETTERS: usize = 7;
const ABOUT: usize = 8;
const FILE: usize = 9;
const NAMES: usize = 10;
const SHAPES: usize = 11;
const FIRST: usize = 12;

/// Writes one page after the other, so that a thick pile needs no more memory than a thin one.
pub struct Pdf<W: Write> {
    out: W,
    at: u64,
    places: Vec<u64>,
    pages: Vec<usize>,
    details: Details,
    /// Characters from right to left and from left to right, to tell which way the document runs.
    ways: (usize, usize),
}

fn packed(d: &[u8]) -> io::Result<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::with_capacity(d.len() / 4 + 64), Compression::new(6));
    z.write_all(d)?;
    z.finish()
}

impl<W: Write> Pdf<W> {
    pub fn new(out: W, details: Details) -> io::Result<Self> {
        let mut p = Pdf { out, at: 0, places: vec![0; FIRST], pages: vec![], details, ways: (0, 0) };
        // The second line tells old programs that this is no plain text.
        p.raw(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(p)
    }

    fn raw(&mut self, d: &[u8]) -> io::Result<()> {
        self.at += d.len() as u64;
        self.out.write_all(d)
    }
    fn next(&mut self) -> usize {
        self.places.push(0);
        self.places.len() - 1
    }
    fn object(&mut self, n: usize, d: &str) -> io::Result<()> {
        self.places[n] = self.at;
        self.raw(format!("{n} 0 obj\n{d}\nendobj\n").as_bytes())
    }
    fn stream(&mut self, n: usize, about: &str, d: &[u8]) -> io::Result<()> {
        self.places[n] = self.at;
        self.raw(format!("{n} 0 obj\n<<{about}/Length {}>>\nstream\n", d.len()).as_bytes())?;
        self.raw(d)?;
        self.raw(b"\nendstream\nendobj\n")
    }

    pub fn page(&mut self, p: &Page) -> io::Result<()> {
        let pic = p.image;
        let (image, content, page) = (self.next(), self.next(), self.next());
        let size = format!("/Type/XObject/Subtype/Image/Width {}/Height {}", pic.width, pic.height);
        match &pic.pack {
            Pack::Fax(d) => self.stream(image, &format!("{size}/ColorSpace/DeviceGray/BitsPerComponent 1/Filter/CCITTFaxDecode/DecodeParms<</K -1/Columns {}/Rows {}>>", pic.width, pic.height), d)?,
            Pack::Jpeg(d) => {
                let space = if pic.colour { "RGB" } else { "Gray" };
                self.stream(image, &format!("{size}/ColorSpace/Device{space}/BitsPerComponent 8/Filter/DCTDecode"), d)?;
            }
        }
        let k = 72. / pic.dpi.max(1.) as f64;
        let (w, h) = (pic.width as f64 * k, pic.height as f64 * k);
        let mut c = format!("q {w:.3} 0 0 {h:.3} 0 0 cm/P Do Q\n");
        let text = p.text.filter(|t| !t.lines.is_empty());
        if let Some(t) = text {
            c.push_str("BT 3 Tr\n");
            for l in &t.lines {
                line(&mut c, l, k, h);
                let n = l.words.iter().map(|w| w.text.chars().count()).sum::<usize>();
                if l.right_to_left { self.ways.0 += n } else { self.ways.1 += n }
            }
            c.push_str("ET\n");
        }
        self.stream(content, "/Filter/FlateDecode", &packed(c.as_bytes())?)?;
        let font = if text.is_some() { format!("/Font<</F {FONT} 0 R>>") } else { String::new() };
        self.object(page, &format!("<</Type/Page/Parent {PAGES} 0 R/MediaBox[0 0 {w:.3} {h:.3}]/Resources<</XObject<</P {image} 0 R>>{font}>>/Contents {content} 0 R>>"))?;
        self.pages.push(page);
        Ok(())
    }

    /// Write the rest and hand back what was written to.
    pub fn finish(mut self) -> io::Result<W> {
        let kids: String = self.pages.iter().map(|p| format!("{p} 0 R ")).collect();
        self.object(PAGES, &format!("<</Type/Pages/Count {}/Kids[{}]>>", self.pages.len(), kids.trim_end()))?;
        let d = self.details.clone();
        self.object(INFO, &format!("<</Title{}/Creator{}/Producer{}/CreationDate(D:{})/ModDate(D:{})>>", text(&d.title), text(&d.program), text(&d.program), d.made.pdf(), d.made.pdf()))?;
        self.stream(META, "/Type/Metadata/Subtype/XML", about(&d).as_bytes())?;
        self.stream(PROFILE, "/N 3/Alternate/DeviceRGB/Filter/FlateDecode", &packed(&profile::srgb())?)?;
        self.object(FONT, &format!("<</Type/Font/Subtype/Type0/BaseFont/Unseen/Encoding/Identity-H/DescendantFonts[{LETTERS} 0 R]/ToUnicode {NAMES} 0 R>>"))?;
        self.object(
            LETTERS,
            &format!("<</Type/Font/Subtype/CIDFontType2/BaseFont/Unseen/CIDSystemInfo<</Registry(Adobe)/Ordering(Identity)/Supplement 0>>/DW 500/FontDescriptor {ABOUT} 0 R/CIDToGIDMap {SHAPES} 0 R>>"),
        )?;
        self.object(
            ABOUT,
            &format!(
                "<</Type/FontDescriptor/FontName/Unseen/Flags 4/FontBBox[0 {} 500 {}]/ItalicAngle 0/Ascent {}/Descent {}/CapHeight 700/StemV 80/MissingWidth 500/FontFile2 {FILE} 0 R>>",
                font::DOWN,
                font::UP,
                font::UP,
                font::DOWN
            ),
        )?;
        let f = font::file();
        self.stream(FILE, &format!("/Length1 {}/Filter/FlateDecode", f.len()), &packed(&f)?)?;
        self.stream(NAMES, "/Filter/FlateDecode", &packed(names().as_bytes())?)?;
        // Every character has the same, empty shape.
        self.stream(SHAPES, "/Filter/FlateDecode", &packed(&[0, 1].repeat(65536))?)?;
        let way = if self.ways.0 > self.ways.1 { "/Direction/R2L" } else { "" };
        let lang = if self.ways == (0, 0) { "" } else if self.ways.0 > self.ways.1 { "/Lang(ar)" } else { "/Lang(en)" };
        self.object(
            CATALOG,
            &format!(
                "<</Type/Catalog/Pages {PAGES} 0 R/Metadata {META} 0 R{lang}/ViewerPreferences<</DisplayDocTitle true{way}>>/OutputIntents[<</Type/OutputIntent/S/GTS_PDFA1/OutputConditionIdentifier(sRGB)/Info(sRGB)/DestOutputProfile {PROFILE} 0 R>>]>>"
            ),
        )?;
        let start = self.at;
        let mut x = format!("xref\n0 {}\n0000000000 65535 f \n", self.places.len());
        for p in &self.places[1..] {
            let _ = write!(x, "{p:010} 00000 n \n");
        }
        // A number for this file: two readings of its own content.
        let id = format!("{:016X}{:016X}", mix(&self.places, 1), mix(&self.places, d.made.pdf().bytes().map(u64::from).sum()));
        let _ = write!(x, "trailer\n<</Size {}/Root {CATALOG} 0 R/Info {INFO} 0 R/ID[<{id}><{id}>]>>\nstartxref\n{start}\n%%EOF\n", self.places.len());
        self.raw(x.as_bytes())?;
        self.out.flush()?;
        Ok(self.out)
    }
}

fn mix(v: &[u64], seed: u64) -> u64 {
    v.iter().fold(0xCBF2_9CE4_8422_2325 ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), |h, v| (h ^ v).wrapping_mul(0x100_0000_01B3).rotate_left(23))
}

/// A line of unseen text over the place where it is seen. Everything goes from left to right, as it looks:
/// the letters of an Arabic word from its last to its first. That is how files with Arabic in them have
/// always been, and every reader turns it round again.
fn line(c: &mut String, l: &Line, k: f64, page: f64) {
    let size = ((l.area.bottom - l.area.top) as f64 * k).clamp(1., 400.);
    let base = page - l.area.bottom as f64 * k - size * font::DOWN as f64 / 1000.;
    let _ = writeln!(c, "/F {size:.2} Tf");
    let mut show = |units: &[u16], from: f64, to: f64| {
        // Letters are half as wide as high; stretch them to the width of the word.
        let stretch = (to - from).max(0.1) / (units.len() as f64 * size * 0.5) * 100.;
        let _ = write!(c, "{stretch:.1} Tz 1 0 0 1 {from:.2} {base:.2} Tm<");
        units.iter().for_each(|u| {
            let _ = write!(c, "{u:04X}");
        });
        c.push_str(">Tj\n");
    };
    let mut words: Vec<_> = l.words.iter().map(|w| (w.area.left as f64 * k, w.area.right as f64 * k, looks(&w.text))).collect();
    words.sort_by(|a, b| a.0.total_cmp(&b.0));
    const SPACE: &[u16] = &[32];
    // Lines end with a space, so that whole sentences can be marked and found.
    if let Some(w) = words.first().filter(|_| l.right_to_left) {
        show(SPACE, w.0 - 0.2 * size, w.0);
    }
    for (i, w) in words.iter().enumerate() {
        show(&w.2, w.0, w.1);
        match words.get(i + 1) {
            Some(n) => show(SPACE, w.1.min(n.0 - 0.05 * size), n.0),
            None if !l.right_to_left => show(SPACE, w.1, w.1 + 0.2 * size),
            None => {}
        }
    }
}

/// The letters of a word from left to right, as they are seen.
fn looks(word: &str) -> Vec<u16> {
    if !backwards(word) {
        return word.encode_utf16().collect();
    }
    // Numbers and Latin letters inside an Arabic word keep their direction.
    let mut parts: Vec<(bool, String)> = vec![];
    for c in word.chars() {
        let ltr = c.is_numeric() || c.is_alphabetic() && !backwards(c.encode_utf8(&mut [0; 4]));
        match parts.last_mut() {
            Some(p) if p.0 == ltr => p.1.push(c),
            _ => parts.push((ltr, c.into())),
        }
    }
    let turned = |c: char| match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '«' => '»',
        '»' => '«',
        c => c,
    };
    let s: String = parts.iter().rev().map(|(ltr, t)| if *ltr { t.clone() } else { t.chars().rev().map(turned).collect() }).collect();
    s.encode_utf16().collect()
}

/// Words in Arabic or Hebrew letters. Numbers run from left to right even between them.
fn backwards(t: &str) -> bool {
    t.chars().any(|c| matches!(c as u32, 0x5BE..=0x60B | 0x60D..=0x65F | 0x66E..=0x6EF | 0x6FA..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

/// A string for the file: plain letters as they are, everything else as UTF-16.
fn text(s: &str) -> String {
    if s.is_ascii() && !s.contains(['(', ')', '\\']) && !s.chars().any(char::is_control) {
        return format!("({s})");
    }
    let mut t = String::from("<FEFF");
    s.encode_utf16().for_each(|u| {
        let _ = write!(t, "{u:04X}");
    });
    t + ">"
}

fn about(d: &Details) -> String {
    let e = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut s = String::from("<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">");
    let _ = write!(
        s,
        "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">\
        <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title><dc:format>application/pdf</dc:format>\
        <xmp:CreatorTool>{}</xmp:CreatorTool><xmp:CreateDate>{}</xmp:CreateDate><xmp:ModifyDate>{}</xmp:ModifyDate>\
        <pdf:Producer>{}</pdf:Producer><pdfaid:part>2</pdfaid:part><pdfaid:conformance>U</pdfaid:conformance></rdf:Description>",
        e(&d.title),
        e(&d.program),
        d.made.xml(),
        d.made.xml(),
        e(&d.program)
    );
    s.push_str("</rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>");
    s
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

#[cfg(test)]
mod tests {
    use super::*;
    use scan_engine::{Area, Picture, Word};

    fn words(l: &[(&str, f32, f32)], rtl: bool) -> Line {
        let words: Vec<Word> = l.iter().map(|w| Word { text: w.0.into(), area: Area { left: w.1, top: 100., right: w.2, bottom: 140. }, certainty: 1. }).collect();
        Line { area: words.iter().fold(words[0].area, |a, w| a.with(&w.area)), words, certainty: 1., right_to_left: rtl }
    }

    #[test]
    fn a_file_in_order() {
        let mut two = Picture::filled(400, 300, false, 100., 255);
        two.pixels[1000..1100].fill(0);
        let t = Reading { lines: vec![words(&[("Hello", 10., 90.), ("(4881)", 100., 200.)], false)] };
        let mut p = Pdf::new(vec![], Details { title: "Größe (1)".into(), program: "Test".into(), ..Default::default() }).unwrap();
        p.page(&Page { image: &Ready::new(&two, 75), text: Some(&t) }).unwrap();
        p.page(&Page { image: &Ready::new(&Picture::filled(80, 60, true, 100., 200), 75), text: None }).unwrap();
        let f = p.finish().unwrap();
        let s = String::from_utf8_lossy(&f);
        assert!(s.contains("/Count 2") && s.contains("CCITTFaxDecode") && s.contains("DCTDecode"));
        // Every place in the list at the end is where that object starts.
        let list = f.windows(5).rposition(|w| w == b"xref\n").unwrap();
        let start = f[..list].windows(5).rposition(|w| w == b"xref\n").unwrap_or(list);
        let tail = String::from_utf8_lossy(&f[start..]);
        for (n, l) in tail.lines().skip(3).take_while(|l| l.ends_with("n ")).enumerate() {
            let at: usize = l[..10].parse().unwrap();
            assert!(f[at..].starts_with(format!("{} 0 obj", n + 1).as_bytes()), "object {}", n + 1);
        }
    }

    #[test]
    fn arabic_is_stored_as_it_looks() {
        let t = |w: &str| String::from_utf16(&looks(w)).unwrap();
        assert_eq!(t("Wall"), "Wall");
        assert_eq!(t("طلب"), "بلط");
        assert_eq!(t("(طلب"), "بلط)");
        assert_eq!(t("رقم4881"), "4881مقر");
        let mut c = String::new();
        line(&mut c, &words(&[("طلب", 300., 380.), ("4881", 200., 280.)], true), 0.72, 500.);
        let at = |n: &str| c.find(n).unwrap_or_else(|| panic!("{n} in {c}"));
        // The number stands on the left and comes first.
        assert!(at("1 0 0 1 144.00") < at("<0034003800380031>") && at("<0034003800380031>") < at("1 0 0 1 216.00"));
        assert!(at("1 0 0 1 216.00") < at("<062806440637>"));
    }
}
