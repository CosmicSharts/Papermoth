//! Placing pages on sheets of paper: one or several to a sheet, folded into a booklet, or one page over many sheets.

use crate::annots::Kind;
use crate::doc::Doc;
use crate::fonts::{Align, Font, Laid, ins};
use crate::obj::*;
use crate::write::Importer;
use kurbo::{Affine, Point, Rect, Vec2};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fit {
    /// As large as it is.
    Actual,
    /// As large as the paper allows.
    Fit,
    /// Only what is too large is made smaller.
    Shrink,
    By(f64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Both,
    Front,
    Back,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Plan {
    One,
    /// Several pages on a sheet. `down`: column by column; `rtl`: from the right.
    Many { cols: usize, rows: usize, down: bool, rtl: bool, lines: bool },
    /// Two pages on each side, in the order for folding. `right`: bound at the right edge.
    Booklet { right: bool, side: Side },
    /// One page over several sheets that are glued together.
    Poster { scale: f64, overlap: f64, marks: bool },
}

/// What is printed besides the pages themselves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Extras {
    /// Comments, stamps and forms.
    All,
    /// Stamps and what is filled into forms, but no comments.
    Stamps,
    /// Only what is filled into forms.
    Fields,
    /// Only the filled-in fields without the page, for forms that are printed already.
    FieldsOnly,
}

/// Paper as it lies in the printer, upright. Nothing can be printed on its edges.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Paper {
    pub w: f64,
    pub h: f64,
    /// Left, top, right, bottom.
    pub edge: [f64; 4],
}

#[derive(Clone, PartialEq, Debug)]
pub struct Options {
    pub paper: Paper,
    pub fit: Fit,
    /// Turn pages when they fit better that way.
    pub turn: bool,
    pub center: bool,
    pub plan: Plan,
    pub extras: Extras,
}

/// A page on a sheet: from the upright page to the sheet, and the part of the sheet it may use.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub page: usize,
    pub m: Affine,
    pub clip: Rect,
    pub line: bool,
}

/// One side of a sheet. All measures are for the sheet as it is read; `turned` sheets lie sideways in the printer.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sheet {
    pub turned: bool,
    pub spots: Vec<Spot>,
    /// Where to cut.
    pub marks: Vec<(Point, Point)>,
    pub label: String,
}

/// Width, height and edges of the paper as it is read.
fn seen(p: &Paper, turned: bool) -> (f64, f64, [f64; 4]) {
    let [l, t, r, b] = p.edge;
    if turned { (p.h, p.w, [b, l, t, r]) } else { (p.w, p.h, p.edge) }
}
/// The part of the paper that can be printed on.
fn area(p: &Paper, turned: bool) -> Rect {
    let (w, h, [l, t, r, b]) = seen(p, turned);
    Rect::new(l, b, (w - r).max(l + 1.), (h - t).max(b + 1.))
}

/// Put a page of this size into a box.
fn place(page: usize, size: (f64, f64), cell: Rect, k: f64, center: bool, whole: Option<Point>) -> Spot {
    let (w, h) = (size.0 * k, size.1 * k);
    let at = if center {
        let c = whole.unwrap_or(cell.center());
        Point::new(c.x - w / 2., c.y - h / 2.)
    } else {
        Point::new(cell.x0, cell.y1 - h)
    };
    Spot { page, m: Affine::new([k, 0., 0., k, at.x, at.y]), clip: cell, line: false }
}

/// How the pages (counted from 0) lie on the sheets. `size` gives each page's size as it is seen.
pub fn plan(pages: &[usize], size: &dyn Fn(usize) -> (f64, f64), o: &Options) -> Vec<Sheet> {
    let p = &o.paper;
    let fits = |s: (f64, f64), r: Rect| (r.width() / s.0.max(1.)).min(r.height() / s.1.max(1.));
    let scale = |s: (f64, f64), r: Rect| match o.fit {
        Fit::Actual => 1.,
        Fit::Fit => fits(s, r),
        Fit::Shrink => fits(s, r).min(1.),
        Fit::By(k) => k.clamp(0.01, 40.),
    };
    match o.plan {
        Plan::One => pages
            .iter()
            .map(|i| {
                let s = size(*i);
                let turned = o.turn && (s.0 > s.1 * 1.01) != (p.w > p.h * 1.01) && (s.0 - s.1).abs() > 1.;
                let r = area(p, turned);
                let (w, h, _) = seen(p, turned);
                let k = scale(s, r);
                // Pages in their own size stand in the middle of the paper, not of what can be printed.
                let middle = matches!(o.fit, Fit::Actual | Fit::By(_)) || k == 1.;
                let whole = middle.then(|| Point::new(w / 2., h / 2.));
                Sheet { turned, spots: vec![place(*i, s, r, k, o.center, whole)], ..Default::default() }
            })
            .collect(),
        Plan::Many { cols, rows, down, rtl, lines } => {
            let (cols, rows) = (cols.clamp(1, 32), rows.clamp(1, 32));
            const GAP: f64 = 7.;
            let cells = |turned: bool| {
                let r = area(p, turned);
                let (w, h) = ((r.width() - GAP * (cols - 1) as f64) / cols as f64, (r.height() - GAP * (rows - 1) as f64) / rows as f64);
                let mut v = vec![];
                for i in 0..cols * rows {
                    let (c, l) = if down { (i / rows, i % rows) } else { (i % cols, i / cols) };
                    let c = if rtl { cols - 1 - c } else { c };
                    let (x, y) = (r.x0 + c as f64 * (w + GAP), r.y1 - l as f64 * (h + GAP));
                    v.push(Rect::new(x, y - h, x + w.max(1.), y));
                }
                v
            };
            // Lay the sheet whichever way makes the pages larger.
            let first = pages.first().map_or((1., 1.), |i| size(*i));
            let turned = o.turn && fits(first, cells(true)[0]) > fits(first, cells(false)[0]) * 1.001;
            let v = cells(turned);
            pages
                .chunks(v.len())
                .map(|c| Sheet {
                    turned,
                    spots: c.iter().zip(&v).map(|(i, r)| Spot { line: lines, ..place(*i, size(*i), *r, fits(size(*i), *r), true, None) }).collect(),
                    ..Default::default()
                })
                .collect()
        }
        Plan::Booklet { right, side } => {
            let n = pages.len().div_ceil(4) * 4;
            let get = |i: usize| pages.get(i).copied();
            let mut out = vec![];
            let r = area(p, true);
            let (w, _, _) = seen(p, true);
            let half = [Rect::new(r.x0, r.y0, w / 2., r.y1), Rect::new(w / 2., r.y0, r.x1, r.y1)];
            // Both halves in the same size, however uneven the edges of the paper are.
            let wide = half[0].width().min(half[1].width());
            for k in 0..n / 4 {
                let front = (get(n - 1 - 2 * k), get(2 * k));
                let back = (get(2 * k + 1), get(n - 2 - 2 * k));
                for (s, (a, b)) in [(Side::Front, front), (Side::Back, back)] {
                    if side != Side::Both && side != s {
                        continue;
                    }
                    let (a, b) = if right { (b, a) } else { (a, b) };
                    let mut spots = vec![];
                    for (j, x) in [a, b].into_iter().enumerate() {
                        let Some(x) = x else { continue };
                        let z = size(x);
                        let c = Rect::from_center_size(half[j].center(), (wide, r.height()));
                        let k = fits(z, c);
                        let mut q = place(x, z, c, k, true, None);
                        // Towards the fold, so that the pages meet there.
                        let (w, x0) = (z.0 * k, w / 2.);
                        let at = if j == 0 { x0 - w } else { x0 };
                        let c = q.m.as_coeffs();
                        q.m = Affine::new([c[0], c[1], c[2], c[3], at, c[5]]);
                        q.clip = half[j];
                        spots.push(q);
                    }
                    out.push(Sheet { turned: true, spots, ..Default::default() });
                }
            }
            out
        }
        Plan::Poster { scale, overlap, marks } => {
            let mut out = vec![];
            let lap = overlap.clamp(0., p.w.min(p.h) / 3.);
            for i in pages {
                let s = size(*i);
                let (w, h) = (s.0 * scale, s.1 * scale);
                let count = |turned: bool| {
                    let r = area(p, turned);
                    let n = |all: f64, one: f64| if all <= one { 1 } else { ((all - lap) / (one - lap).max(1.) - 1e-6).ceil().max(1.) as usize };
                    (n(w, r.width()), n(h, r.height()))
                };
                let (a, b) = (count(false), count(true));
                let turned = o.turn && b.0 * b.1 < a.0 * a.1;
                let (cols, rows) = if turned { b } else { a };
                let r = area(p, turned);
                // What is left over is shared out evenly on all sides.
                let (tw, th) = (r.width() - lap, r.height() - lap);
                let (ox, oy) = ((cols as f64 * tw + lap - w) / 2., (rows as f64 * th + lap - h) / 2.);
                for y in 0..rows {
                    for x in 0..cols {
                        let at = Point::new(r.x0 + ox - x as f64 * tw, r.y1 - oy - h + y as f64 * th);
                        let mut t = Sheet { turned, spots: vec![Spot { page: *i, m: Affine::new([scale, 0., 0., scale, at.x, at.y]), clip: r, line: false }], ..Default::default() };
                        if marks && cols * rows > 1 {
                            t.label = format!("Page {}, row {}, column {}", i + 1, y + 1, x + 1);
                            // Cut along these, then lay the sheet on the overlap of its neighbor.
                            const L: f64 = 10.;
                            let c = r.inset(-lap / 2.);
                            for (px, py) in [(c.x0, c.y0), (c.x1, c.y0), (c.x0, c.y1), (c.x1, c.y1)] {
                                let q = Point::new(px, py);
                                t.marks.push((q - Vec2::new(L, 0.), q + Vec2::new(L, 0.)));
                                t.marks.push((q - Vec2::new(0., L), q + Vec2::new(0., L)));
                            }
                        }
                        out.push(t);
                    }
                }
            }
            out
        }
    }
}

/// Make the sheets. `upright`: they are meant for reading on the screen, so turned ones say so.
/// `off` are the layers that are not shown. `step` answers false to stop.
pub fn make(doc: &Doc, sheets: &[Sheet], o: &Options, off: &FxHashSet<Id>, upright: bool, step: &mut dyn FnMut() -> bool) -> Option<Doc> {
    let ids = doc.page_ids();
    let mut used: Vec<usize> = sheets.iter().flat_map(|s| s.spots.iter().map(|p| p.page)).collect();
    used.sort_unstable();
    used.dedup();
    let mut from = doc.clone();
    if from.has_form() {
        from.draw_missing_fields();
    }
    for i in &used {
        let id = *ids.get(*i)?;
        if o.extras == Extras::FieldsOnly {
            from.set_page_content(id, b"");
        }
        let extras = o.extras;
        from.flatten(id, &|a| {
            // Only what is meant for paper.
            a.flags & 4 != 0
                && match a.kind {
                    Kind::Widget => true,
                    Kind::Stamp => matches!(extras, Extras::All | Extras::Stamps),
                    Kind::Redact => false,
                    _ => extras == Extras::All,
                }
        });
        if !step() {
            return None;
        }
    }
    let mut d = Doc::blank();
    let mut im = Importer::for_pages(&from);
    let mut forms: FxHashMap<usize, Id> = Default::default();
    let mut pages = vec![];
    let gray = d.add(dict! {"Type" => name("ExtGState"), "CA" => 1.0});
    for s in sheets {
        let mut c: Vec<u8> = vec![];
        let mut x = Dict::new();
        if s.turned {
            // The top of what is read lies at the left edge of the paper.
            ins(&mut c, &[0., 1., -1., 0., o.paper.w, 0.], "cm");
        }
        for (n, q) in s.spots.iter().enumerate() {
            let form = match forms.get(&q.page) {
                Some(f) => *f,
                None => {
                    let f = d.import_page_form_with(&mut im, ids[q.page]);
                    forms.insert(q.page, f);
                    f
                }
            };
            let key = format!("P{n}");
            c.extend(b"q\n");
            ins(&mut c, &[q.clip.x0, q.clip.y0, q.clip.width(), q.clip.height()], "re W n");
            ins(&mut c, &q.m.as_coeffs(), "cm");
            c.extend(format!("/{key} Do\nQ\n").as_bytes());
            x.set(&key, form);
            if q.line {
                let (w, h) = from.page_size(ids[q.page]);
                let r = q.m.transform_rect_bbox(Rect::new(0., 0., w, h));
                c.extend(b"q 0.5 w 0.6 G\n");
                ins(&mut c, &[r.x0, r.y0, r.width(), r.height()], "re S");
                c.extend(b"Q\n");
            }
        }
        if !s.marks.is_empty() {
            c.extend(b"q 0.4 w 0.4 G\n");
            for (a, b) in &s.marks {
                ins(&mut c, &[a.x, a.y], "m");
                ins(&mut c, &[b.x, b.y], "l S");
            }
            c.extend(b"Q\n");
        }
        let mut res = dict! {"XObject" => x, "ExtGState" => dict!{"G" => gray}};
        if !s.label.is_empty() {
            let f = Font::pick("Helvetica", false, false);
            let l = Laid::new(&s.label, &f, 7., f64::INFINITY, Align::Left, 1.);
            let mut pen = crate::draw::Pen::new();
            let r = area(&o.paper, s.turned);
            pen.fill([0.4; 3]).text(&mut d, &l, &s.label, r.x0 + 14., r.y0 + 4.);
            c.extend(&pen.out);
            for (k, v) in pen.resources().iter() {
                res.set_name(k.clone(), v.clone());
            }
        }
        let c = d.add(Stream::new(Dict::new(), &c));
        let mut page = dict! {"Type" => name("Page"), "MediaBox" => Rect::new(0., 0., o.paper.w, o.paper.h), "Resources" => res, "Contents" => c};
        if upright && s.turned {
            page.set("Rotate", 90);
        }
        pages.push(d.add(page));
        if !step() {
            return None;
        }
    }
    // Layers that are switched off must not come out of the printer.
    let hidden: Vec<Obj> = off.iter().filter_map(|i| im.map.get(i)).map(|i| Obj::Ref(*i)).collect();
    if !hidden.is_empty() {
        let all: Vec<Obj> = doc.layers().iter().filter_map(|l| im.map.get(&l.id?).copied()).map(Obj::Ref).collect();
        let root = d.root();
        d.edit(root, |c| {
            c.set("OCProperties", dict! {"OCGs" => all, "D" => dict!{"OFF" => hidden}});
        });
    }
    d.insert_pages(0, &pages);
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Painter;

    const A4: Paper = Paper { w: 595., h: 842., edge: [12.; 4] };
    fn options(plan: Plan) -> Options {
        Options { paper: A4, fit: Fit::Shrink, turn: true, center: true, plan, extras: Extras::All }
    }
    fn on(s: &Sheet) -> Vec<usize> {
        s.spots.iter().map(|p| p.page).collect()
    }

    #[test]
    fn booklet_order() {
        let size = |_: usize| (420., 595.);
        let b = |right, side| plan(&(0..6).collect::<Vec<_>>(), &size, &options(Plan::Booklet { right, side }));
        let v = b(false, Side::Both);
        // Six pages need two sheets; two sides stay half empty.
        assert_eq!(v.iter().map(on).collect::<Vec<_>>(), [vec![0], vec![1], vec![5, 2], vec![3, 4]]);
        assert!(v.iter().all(|s| s.turned));
        // Page 1 is on the right half of the first sheet.
        let r = v[0].spots[0].m.transform_rect_bbox(Rect::new(0., 0., 420., 595.));
        assert!((r.x0 - 421.).abs() < 0.01 && r.x1 <= 842., "{r:?}");
        assert_eq!(b(false, Side::Front).iter().map(on).collect::<Vec<_>>(), [vec![0], vec![5, 2]]);
        assert_eq!(b(true, Side::Back).iter().map(on).collect::<Vec<_>>(), [vec![1], vec![4, 3]]);
    }

    #[test]
    fn pages_find_their_place() {
        // A large sideways page is turned and made to fit.
        let v = plan(&[0], &|_| (1191., 842.), &options(Plan::One));
        assert!(v[0].turned);
        let r = v[0].spots[0].m.transform_rect_bbox(Rect::new(0., 0., 1191., 842.));
        assert!(r.width() <= 842. - 24. + 0.01 && r.height() <= 595. - 24. + 0.01 && r.height() > 560., "{r:?}");
        // A small one stays as it is, in the middle.
        let v = plan(&[0], &|_| (200., 300.), &options(Plan::One));
        assert_eq!(v[0].spots[0].m.as_coeffs(), [1., 0., 0., 1., 197.5, 271.]);
        // Two on a sheet: sideways, the second one on the right.
        let v = plan(&[0, 1, 2], &|_| (595., 842.), &options(Plan::Many { cols: 2, rows: 1, down: false, rtl: false, lines: true }));
        assert_eq!((v.len(), v[0].turned), (2, true));
        assert!(v[0].spots[1].m.translation().x > 421.);
        // Four, first down and then from the right.
        let v = plan(&[0, 1, 2, 3], &|_| (595., 842.), &options(Plan::Many { cols: 2, rows: 2, down: true, rtl: true, lines: false }));
        let at: Vec<Vec2> = v[0].spots.iter().map(|s| s.m.translation()).collect();
        assert!(!v[0].turned && at[0].x > at[2].x && at[0].y > at[1].y && (at[0].x - at[1].x).abs() < 0.01);
    }

    #[test]
    fn a_poster_covers_everything() {
        let o = options(Plan::Poster { scale: 2., overlap: 20., marks: true });
        let size = |_: usize| (595., 842.);
        assert_eq!(plan(&[3], &size, &Options { turn: false, ..o.clone() }).len(), 9);
        // Sideways it takes one sheet less.
        let v = plan(&[3], &size, &o);
        assert_eq!((v.len(), v[0].turned), (8, true));
        // Every point of the page is on some sheet, and neighbors share a strip.
        for p in [Point::new(1., 1.), Point::new(594., 841.), Point::new(297., 421.), Point::new(200., 700.)] {
            let n = v.iter().filter(|s| s.spots[0].clip.contains(s.spots[0].m * p)).count();
            assert!((1..=4).contains(&n), "{p:?} is on {n} sheets");
        }
        assert!(v[0].label.contains("Page 4") && v[0].marks.len() == 8);
        assert_eq!(plan(&[0], &|_| (200., 200.), &o).len(), 1);
    }

    #[test]
    fn sheets_look_right() {
        let mut d = Doc::blank();
        for c in ["1 0 0 rg", "0 0 1 rg"] {
            let p = d.insert_blank(usize::MAX, 595., 842.);
            d.set_page_content(p, format!("{c} 0 0 595 842 re f").as_bytes());
        }
        let o = options(Plan::Many { cols: 2, rows: 1, down: false, rtl: false, lines: false });
        let v = plan(&[0, 1], &|_| (595., 842.), &o);
        let e = make(&d, &v, &o, &Default::default(), true, &mut || true).unwrap();
        assert_eq!(e.page_size(e.page_ids()[0]), (842., 595.));
        let mut p = Painter::new();
        let t = p.whole(&e, e.page_ids()[0], 0.5, &Default::default());
        let at = |x: usize, y: usize| &t.rgba[(y * t.w + x) * 4..][..3];
        assert_eq!((at(100, 150), at(320, 150)), (&[255u8, 0, 0][..], &[0u8, 0, 255][..]));
        // For the printer the same sheet stands upright, its top at the left.
        let e = make(&d, &v, &o, &Default::default(), false, &mut || true).unwrap();
        assert_eq!(e.page_size(e.page_ids()[0]), (595., 842.));
        let t = p.whole(&e, e.page_ids()[0], 0.5, &Default::default());
        let at = |x: usize, y: usize| &t.rgba[(y * t.w + x) * 4..][..3];
        assert_eq!((at(150, 320), at(150, 100)), (&[255u8, 0, 0][..], &[0u8, 0, 255][..]));
    }
}
