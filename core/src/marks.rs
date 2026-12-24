//! Watermarks, headers, footers, numbering and backgrounds: things put on many pages at once.

use crate::content::{Ins, Lexer, op};
use crate::doc::Doc;
use crate::draw::Pen;
use crate::fonts::{Align, Font, Laid};
use crate::obj::*;
use kurbo::{Affine, Rect, Vec2};
use std::collections::BTreeMap;

/// What a mark says about itself, so that it can be found and taken off again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    Watermark,
    Header,
    Bates,
    Background,
}
impl Mark {
    pub fn tag(self) -> &'static str {
        match self {
            Mark::Watermark => "PapermothWatermark",
            Mark::Header => "PapermothHeader",
            Mark::Bates => "PapermothBates",
            Mark::Background => "PapermothBackground",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub size: f64,
    pub color: [f32; 3],
}
impl Default for Look {
    fn default() -> Self {
        Self { family: "Helvetica".into(), bold: false, italic: false, size: 9., color: [0.; 3] }
    }
}
impl Look {
    pub fn font(&self) -> Font {
        Font::pick(&self.family, self.bold, self.italic)
    }
}

/// Words that change from page to page.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub file: String,
    pub title: String,
    pub author: String,
    /// The date and time to print, as they should be read.
    pub date: String,
    pub time: String,
    /// The first Bates number, its length, and what stands around it.
    pub start: u64,
    pub digits: usize,
    pub prefix: String,
    pub suffix: String,
    /// Number of the first page, for `{page}`.
    pub first: usize,
}

impl Facts {
    /// Fill in the words for the `nth` of `of` pages.
    pub fn fill(&self, t: &str, nth: usize, of: usize, label: &str) -> String {
        if !t.contains('{') {
            return t.to_string();
        }
        let mut out = String::new();
        let mut rest = t;
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            let Some(e) = rest[i..].find('}') else {
                out.push_str(&rest[i..]);
                return out;
            };
            match rest[i + 1..i + e].trim().to_lowercase().as_str() {
                "page" => out.push_str(&(self.first.max(1) + nth).to_string()),
                "pages" => out.push_str(&(self.first.max(1) - 1 + of).to_string()),
                "label" => out.push_str(label),
                "date" => out.push_str(&self.date),
                "time" => out.push_str(&self.time),
                "file" => out.push_str(&self.file),
                "title" => out.push_str(&self.title),
                "author" => out.push_str(&self.author),
                "bates" => {
                    let n = self.start + nth as u64;
                    out.push_str(&format!("{}{n:0w$}{}", self.prefix, self.suffix, w = self.digits.max(1)));
                }
                _ => out.push_str(&rest[i..=i + e]),
            }
            rest = &rest[i + e + 1..];
        }
        out.push_str(rest);
        out
    }
}

/// Words in the six places at the top and bottom of pages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    /// Top left, middle and right; bottom left, middle and right.
    pub words: [String; 6],
    pub look: Look,
    /// Left, top, right, bottom, in points.
    pub margin: [f64; 4],
    /// Left and right change places on even pages.
    pub mirror: bool,
}

impl Header {
    /// One page's words, in points of the page as it is seen, y down.
    fn draw(&self, doc: &mut Doc, page: Id, nth: usize, of: usize, facts: &Facts, label: &str) -> Option<Stream> {
        let (w, h) = doc.page_size(page);
        let font = self.look.font();
        let size = self.look.size;
        let mut pen = Pen::new();
        pen.fill(self.look.color);
        let mut any = false;
        for (i, t) in self.words.iter().enumerate() {
            let t = facts.fill(t, nth, of, label);
            if t.trim().is_empty() {
                continue;
            }
            any = true;
            let l = Laid::new(&t, &font, size, f64::INFINITY, Align::Left, 1.2);
            let across = match i % 3 {
                1 => (w - l.widest()) / 2.,
                k if (k == 0) != (self.mirror && nth % 2 == 1) => self.margin[0],
                _ => w - self.margin[2] - l.widest(),
            };
            // The form is drawn the right way up, with y from the bottom.
            let y = if i < 3 { h - self.margin[1] - font.ascent() * size } else { self.margin[3] + l.height() - font.ascent() * size };
            pen.text(doc, &l, &t, across, y);
        }
        any.then(|| pen.form(Rect::new(0., 0., w, h)))
    }
}

/// The way to a page as it is seen, with y up: turned pages get their marks the right way up.
fn upright(doc: &Doc, page: Id) -> Affine {
    let (_, h) = doc.page_size(page);
    doc.page_matrix(page).inverse() * Affine::new([1., 0., 0., -1., 0., h])
}

/// Put headers and footers on pages. `from` is the place in the numbering of the first page.
pub fn add_header(doc: &mut Doc, pages: &[Id], h: &Header, kind: Mark, facts: &Facts, from: usize, of: usize) {
    let labels = doc.page_labels();
    let all = doc.page_ids();
    for (n, p) in pages.iter().enumerate() {
        let label = all.iter().position(|q| q == p).and_then(|i| labels.as_ref().and_then(|l| l.get(i).cloned())).unwrap_or_default();
        let Some(mut f) = h.draw(doc, *p, from + n, of, facts, &label) else { continue };
        let top = h.words[..3].iter().any(|w| !w.trim().is_empty());
        f.dict.set("PieceInfo", dict! {"ADBE_CompoundType" => dict! {
            "Private" => name(if top { "Header" } else { "Footer" }), "LastModified" => text(&crate::now()),
        }});
        let id = doc.add(f);
        let m = upright(doc, *p);
        doc.stamp_page(*p, id, m, false, Some(kind.tag()));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Words(String),
    /// A form that is already in the document (a picture, or a page of another file), with its size.
    Form(Id, f64, f64),
}

/// Something large behind or over the contents of pages.
#[derive(Clone, Debug, PartialEq)]
pub struct Watermark {
    pub what: Source,
    pub look: Look,
    /// Size against the page: 1 reaches from edge to edge. `None` keeps the size as it is.
    pub fit: Option<f64>,
    /// Degrees, against the clock.
    pub angle: f64,
    pub opacity: f32,
    pub under: bool,
    /// -1 left or bottom, 0 middle, 1 right or top.
    pub place: (i8, i8),
    /// Moved from there, in points.
    pub shift: (f64, f64),
    /// Repeated over the page.
    pub tile: bool,
}
impl Default for Watermark {
    fn default() -> Self {
        Self {
            what: Source::Words("DRAFT".into()),
            look: Look { size: 72., bold: true, color: [0.75, 0.1, 0.1], ..Look::default() },
            fit: Some(0.8),
            angle: 45.,
            opacity: 0.25,
            under: false,
            place: (0, 0),
            shift: (0., 0.),
            tile: false,
        }
    }
}

pub fn add_watermark(doc: &mut Doc, pages: &[Id], w: &Watermark, kind: Mark, facts: &Facts, from: usize, of: usize) {
    // Words that are the same everywhere are written once.
    let same = !matches!(&w.what, Source::Words(t) if t.contains('{'));
    let mut made: Option<(Id, f64, f64)> = None;
    for (n, p) in pages.iter().enumerate() {
        let (id, bw, bh) = match (&w.what, made) {
            (_, Some(m)) if same => m,
            (Source::Form(id, a, b), _) => (*id, *a, *b),
            (Source::Words(t), _) => {
                let t = facts.fill(t, from + n, of, "");
                let font = w.look.font();
                let l = Laid::new(&t, &font, w.look.size, f64::INFINITY, Align::Center, 1.15);
                let (lw, lh) = (l.widest().max(1.), l.height().max(1.));
                let mut pen = Pen::new();
                pen.fill(w.look.color);
                pen.text(doc, &l, &t, 0., lh - font.ascent() * w.look.size);
                (doc.add(pen.form(Rect::new(0., 0., lw, lh))), lw, lh)
            }
        };
        made = Some((id, bw, bh));
        let (pw, ph) = doc.page_size(*p);
        let a = w.angle.to_radians();
        let (s, c) = a.sin_cos();
        let (fw, fh) = (bw * c.abs() + bh * s.abs(), bw * s.abs() + bh * c.abs());
        let k = w.fit.map_or(1., |f| f * (pw / fw).min(ph / fh));
        let (fw, fh) = (fw * k, fh * k);
        let mid = |k: i8, whole: f64, part: f64| match k {
            -1 => part / 2. + 18.,
            0 => whole / 2.,
            _ => whole - part / 2. - 18.,
        };
        let (x, y) = (mid(w.place.0, pw, fw) + w.shift.0, mid(w.place.1, ph, fh) + w.shift.1);
        let mut spots = vec![Vec2::new(x, y)];
        if w.tile {
            spots.clear();
            let (dx, dy) = (fw * 1.25 + 24., fh * 1.25 + 24.);
            let mut row = 0;
            let mut yy = dy / 2. - 12.;
            while yy < ph + fh / 2. && spots.len() < 400 {
                let mut xx = dx / 2. - if row % 2 == 1 { dx / 2. } else { 0. };
                while xx < pw + fw / 2. {
                    spots.push(Vec2::new(xx, yy));
                    xx += dx;
                }
                yy += dy;
                row += 1;
            }
        }
        // One form around all of it carries the opacity.
        let mut pen = Pen::new();
        if w.opacity < 0.999 {
            pen.alpha(w.opacity, false);
        }
        for v in spots {
            let m = Affine::translate(v) * Affine::rotate(a) * Affine::scale(k) * Affine::translate((-bw / 2., -bh / 2.));
            pen.save().turn(m).object(id).restore();
        }
        let mut f = pen.form(Rect::new(0., 0., pw, ph));
        f.dict.set("PieceInfo", dict! {"ADBE_CompoundType" => dict! {
            "Private" => name(if kind == Mark::Background { "Background" } else { "Watermark" }), "LastModified" => text(&crate::now()),
        }});
        let f = doc.add(f);
        let m = upright(doc, *p);
        doc.stamp_page(*p, f, m, w.under, Some(kind.tag()));
    }
}

/// A plain color behind the contents of pages.
pub fn add_background(doc: &mut Doc, pages: &[Id], color: [f32; 3]) {
    let mut made: BTreeMap<(u64, u64), Id> = BTreeMap::new();
    for p in pages {
        let (w, h) = doc.page_size(*p);
        let id = *made.entry((w.to_bits(), h.to_bits())).or_insert_with(|| {
            let mut pen = Pen::new();
            pen.fill(color).rect(Rect::new(0., 0., w, h)).paint(true, false);
            let f = pen.form(Rect::new(0., 0., w, h));
            doc.add(f)
        });
        let m = upright(doc, *p);
        doc.stamp_page(*p, id, m, true, Some(Mark::Background.tag()));
    }
}

/// Whether a page has marks of a kind, ours or Acrobat's.
pub fn has(doc: &Doc, page: Id, kind: Mark) -> bool {
    let c = doc.page_content(page);
    let find = |w: &[u8]| memchr::memmem::find(&c, w).is_some();
    find(kind.tag().as_bytes())
        || find(b"/Artifact")
            && match kind {
                Mark::Watermark => find(b"/Watermark"),
                Mark::Header => find(b"/Header") || find(b"/Footer"),
                Mark::Background => find(b"/Background"),
                Mark::Bates => find(b"/BatesN"),
            }
}

/// Take marks off again. Returns how many pages had them.
pub fn remove(doc: &mut Doc, pages: &[Id], kind: Mark) -> usize {
    let mut n = 0;
    for p in pages {
        let mut any = false;
        while doc.unstamp_page(*p, kind.tag()) {
            any = true;
        }
        if let Some(c) = without_artifacts(&doc.page_content(*p), kind) {
            doc.set_page_content(*p, &c);
            any = true;
        }
        n += any as usize;
    }
    n
}

/// Acrobat wraps what it adds in `/Artifact <</Type /Pagination /Subtype /Watermark …>> BDC … EMC`.
fn without_artifacts(data: &[u8], kind: Mark) -> Option<Vec<u8>> {
    memchr::memmem::find(data, b"/Artifact")?;
    let mut lx = Lexer::new(data);
    let mut i = Ins::default();
    let mut out = vec![];
    let mut at = 0;
    let mut depth = 0;
    let mut from: Option<(usize, usize)> = None;
    while lx.next(&mut i) {
        if i.op == op::BDC || i.op == op::BMC {
            depth += 1;
            if from.is_none()
                && i.args.first().and_then(Obj::as_name).is_some_and(|n| n == "Artifact")
                && let Some(Obj::Dict(d)) = i.args.get(1)
            {
                let sub = d.name("Subtype").map(|n| n.text()).unwrap_or_default();
                let t = d.name("Type").map(|n| n.text()).unwrap_or_default();
                let ours = d.name("Papermoth").is_some_and(|n| n == kind.tag())
                    || match kind {
                        Mark::Watermark => sub == "Watermark",
                        Mark::Header => sub == "Header" || sub == "Footer",
                        Mark::Background => sub == "Background" || t == "Background",
                        Mark::Bates => sub == "BatesN",
                    };
                if ours {
                    from = Some((i.span.start, depth));
                }
            }
        } else if i.op == op::EMC {
            if let Some((s, d)) = from
                && d == depth
            {
                out.extend(&data[at..s]);
                at = i.span.end;
                from = None;
            }
            depth = depth.saturating_sub(1);
        }
    }
    if at == 0 {
        return None;
    }
    out.extend(&data[at..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Paint, Painter};
    #[test]
    fn words_change_with_pages() {
        let f = Facts { file: "a.pdf".into(), start: 7, digits: 6, prefix: "AB-".into(), first: 1, ..Facts::default() };
        assert_eq!(f.fill("Page {page} of {pages}", 2, 9, ""), "Page 3 of 9");
        assert_eq!(f.fill("{Bates} {file} {what}", 1, 9, ""), "AB-000008 a.pdf {what}");
    }
    #[test]
    fn put_on_and_take_off() {
        let mut d = Doc::blank();
        for i in 0..3 {
            let p = d.insert_blank(i, 300., 400.);
            if i == 1 {
                d.rotate_page(p, 90);
            }
        }
        let v = d.page_ids().to_vec();
        let mut h = Header { margin: [36., 24., 36., 24.], ..Header::default() };
        h.words[0] = "Left".into();
        h.words[5] = "Page {page} of {pages}".into();
        add_header(&mut d, &v, &h, Mark::Header, &Facts { first: 1, ..Facts::default() }, 0, 3);
        add_watermark(&mut d, &v, &Watermark::default(), Mark::Watermark, &Facts::default(), 0, 3);
        add_background(&mut d, &v, [0.9, 0.95, 1.]);
        let mut pt = Painter::new();
        for (i, p) in v.iter().enumerate() {
            let t = pt.text(&d, *p, &Default::default()).0.plain();
            assert!(t.contains("Left") && t.contains(&format!("Page {} of 3", i + 1)) && t.contains("DRAFT"), "{t}");
            // The first word is at the top left as the page is seen, also when it is turned.
            let s = pt.scene(&d, *p, false, &Default::default());
            let l = s.glyphs.iter().find(|g| s.str(g) == "L").unwrap();
            let at = d.page_matrix(*p) * l.p;
            assert!((at.x - 36.).abs() < 1. && at.y > 24. && at.y < 36., "{at:?}");
            let g = pt.whole(&d, *p, 1., &Paint::default());
            assert_eq!(&g.rgba[..3], &[230, 242, 255]);
        }
        assert!(has(&d, v[0], Mark::Watermark));
        assert_eq!(remove(&mut d, &v, Mark::Watermark), 3);
        assert_eq!(remove(&mut d, &v, Mark::Background), 3);
        assert!(!has(&d, v[0], Mark::Watermark));
        let t = pt.text(&d, v[1], &Default::default()).0.plain();
        assert!(t.contains("Left") && !t.contains("DRAFT"));
    }
    #[test]
    fn those_of_acrobat() {
        let c = b"q 1 0 0 1 0 0 cm Q /Artifact <</Subtype /Watermark /Type /Pagination >>BDC q /Fm0 Do Q EMC BT ET";
        let o = without_artifacts(c, Mark::Watermark).unwrap();
        assert_eq!(String::from_utf8(o).unwrap(), "q 1 0 0 1 0 0 cm Q  BT ET");
        assert!(without_artifacts(c, Mark::Header).is_none());
    }
}
