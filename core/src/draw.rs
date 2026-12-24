//! Writing drawing instructions, and adding them to pages.

use crate::doc::Doc;
use crate::fonts::{Shelf, ins};
use crate::obj::*;
use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Vec2};

pub type Rgb = [f32; 3];

/// Builds a stream of drawing instructions.
#[derive(Default)]
pub struct Pen {
    pub out: Vec<u8>,
    pub shelf: Shelf,
    /// Graphics states and pictures that were used.
    pub states: Dict,
    pub objects: Dict,
}

impl Pen {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn op(&mut self, v: &[f64], op: &str) -> &mut Self {
        ins(&mut self.out, v, op);
        self
    }
    pub fn save(&mut self) -> &mut Self {
        self.op(&[], "q")
    }
    pub fn restore(&mut self) -> &mut Self {
        self.op(&[], "Q")
    }
    pub fn turn(&mut self, m: Affine) -> &mut Self {
        self.op(&m.as_coeffs(), "cm")
    }
    pub fn fill(&mut self, c: Rgb) -> &mut Self {
        if c[0] == c[1] && c[1] == c[2] {
            self.op(&[c[0] as f64], "g")
        } else {
            self.op(&c.map(|c| c as f64), "rg")
        }
    }
    pub fn line(&mut self, c: Rgb) -> &mut Self {
        if c[0] == c[1] && c[1] == c[2] {
            self.op(&[c[0] as f64], "G")
        } else {
            self.op(&c.map(|c| c as f64), "RG")
        }
    }
    pub fn width(&mut self, w: f64) -> &mut Self {
        self.op(&[w], "w")
    }
    pub fn round(&mut self) -> &mut Self {
        self.out.extend(b"1 J 1 j\n");
        self
    }
    pub fn dash(&mut self, d: &[f64]) -> &mut Self {
        self.out.push(b'[');
        for (i, v) in d.iter().enumerate() {
            if i > 0 {
                self.out.push(b' ');
            }
            crate::fonts::num(&mut self.out, *v);
        }
        self.out.extend(b"] 0 d\n");
        self
    }
    pub fn path(&mut self, p: &BezPath) -> &mut Self {
        let mut at = Point::ZERO;
        for e in p.elements() {
            match *e {
                PathEl::MoveTo(a) => {
                    self.op(&[a.x, a.y], "m");
                    at = a;
                }
                PathEl::LineTo(a) => {
                    self.op(&[a.x, a.y], "l");
                    at = a;
                }
                PathEl::QuadTo(b, c) => {
                    let p1 = at + (b - at) * (2. / 3.);
                    let p2 = c + (b - c) * (2. / 3.);
                    self.op(&[p1.x, p1.y, p2.x, p2.y, c.x, c.y], "c");
                    at = c;
                }
                PathEl::CurveTo(a, b, c) => {
                    self.op(&[a.x, a.y, b.x, b.y, c.x, c.y], "c");
                    at = c;
                }
                PathEl::ClosePath => {
                    self.op(&[], "h");
                }
            }
        }
        self
    }
    pub fn shape(&mut self, s: &impl Shape) -> &mut Self {
        let p = s.to_path(0.05);
        self.path(&p)
    }
    pub fn rect(&mut self, r: Rect) -> &mut Self {
        self.op(&[r.x0, r.y0, r.width(), r.height()], "re")
    }
    pub fn poly(&mut self, p: &[Point], close: bool) -> &mut Self {
        for (i, a) in p.iter().enumerate() {
            self.op(&[a.x, a.y], if i == 0 { "m" } else { "l" });
        }
        if close {
            self.op(&[], "h");
        }
        self
    }
    /// Finish a path: filled, drawn, or both.
    pub fn paint(&mut self, fill: bool, line: bool) -> &mut Self {
        self.op(&[], match (fill, line) {
            (true, true) => "B",
            (true, false) => "f",
            (false, true) => "S",
            _ => "n",
        })
    }
    /// Set how see-through things are, and whether they darken what lies below.
    pub fn alpha(&mut self, a: f32, multiply: bool) -> &mut Self {
        if a >= 1. && !multiply {
            return self;
        }
        let mut d = dict! {"Type" => name("ExtGState"), "ca" => a, "CA" => a};
        if multiply {
            d.set("BM", name("Multiply"));
        }
        let k = format!("G{}", self.states.len());
        self.states.set(&k, d);
        self.out.extend(format!("/{k} gs\n").as_bytes());
        self
    }
    /// Draw a picture or group object.
    pub fn object(&mut self, id: Id) -> &mut Self {
        let have = self.objects.iter().find(|(_, v)| v.as_ref_id() == Some(id)).map(|(k, _)| k.text());
        let k = have.unwrap_or_else(|| {
            let k = format!("X{}", self.objects.len());
            self.objects.set(&k, id);
            k
        });
        self.out.extend(format!("/{k} Do\n").as_bytes());
        self
    }
    /// Write shaped text; the first base line starts at (`x`, `y`).
    pub fn text(&mut self, doc: &mut Doc, l: &crate::fonts::Laid, text: &str, x: f64, y: f64) -> &mut Self {
        self.out.extend(b"BT\n");
        l.write(doc, &mut self.out, &mut self.shelf, &Dict::new(), text, x, y);
        self.out.extend(b"ET\n");
        self
    }
    /// One line of text at a point.
    pub fn say(&mut self, doc: &mut Doc, text: &str, font: &crate::fonts::Font, size: f64, x: f64, y: f64) -> &mut Self {
        let l = crate::fonts::Laid::new(text, font, size, f64::INFINITY, crate::fonts::Align::Left, 1.2);
        self.text(doc, &l, text, x, y)
    }
    pub fn resources(&self) -> Dict {
        let mut r = Dict::new();
        for (k, d) in [("Font", self.shelf.dict()), ("ExtGState", self.states.clone()), ("XObject", self.objects.clone())] {
            if !d.is_empty() {
                r.set(k, d);
            }
        }
        r
    }
    /// The instructions as a group object that can be drawn elsewhere.
    pub fn form(&self, bbox: Rect) -> Stream {
        Stream::new(
            dict! {
                "Type" => name("XObject"), "Subtype" => name("Form"), "FormType" => 1,
                "BBox" => bbox, "Resources" => self.resources(),
            },
            &self.out,
        )
    }
}

impl Doc {
    pub fn add_resource(&mut self, page: Id, kind: &str, key: &Name, v: impl Into<Obj>) {
        let mut r = self.resources(page);
        let mut sub = self.dict_of(&r, kind);
        sub.set_name(key.clone(), v);
        r.set(kind, sub);
        self.edit(page, |d| {
            d.set("Resources", r);
        });
    }
    /// A resource name that the page does not use yet.
    pub fn free_key(&self, page: Id, kind: &str, prefix: &str) -> Name {
        let sub = self.dict_of(&self.resources(page), kind);
        (1..)
            .map(|i| Name::from(format!("{prefix}{i}").as_str()))
            .find(|n| sub.get_name(n).is_none())
            .expect("a free name")
    }
    /// The streams that make up a page.
    pub fn contents(&self, page: Id) -> Vec<Obj> {
        let d = self.page_dict(page);
        match d.get("Contents") {
            Some(o) => match &*self.res(o) {
                Obj::Arr(a) => a.clone(),
                Obj::Null => vec![],
                _ => vec![o.clone()],
            },
            None => vec![],
        }
    }
    /// All the instructions of a page, joined as the reader sees them.
    pub fn page_content(&self, page: Id) -> Vec<u8> {
        let mut v = vec![];
        for (i, c) in self.contents(page).iter().enumerate() {
            if i > 0 {
                v.push(b'\n');
            }
            let d = match c {
                Obj::Ref(i) => self.data(*i),
                Obj::Stream(s) => self.stream_data(s),
                _ => None,
            };
            v.extend(d.unwrap_or_default());
        }
        v
    }
    /// Replace all the instructions of a page.
    pub fn set_page_content(&mut self, page: Id, data: &[u8]) {
        let id = self.add(Stream::new(Dict::new(), data));
        self.edit(page, |d| {
            d.set("Contents", id);
        });
    }
    /// Draw a group over (or under) everything on a page, tagged so that it can be found again.
    pub fn stamp_page(&mut self, page: Id, form: Id, m: Affine, under: bool, tag: Option<&str>) {
        let key = self.free_key(page, "XObject", "Rc");
        self.add_resource(page, "XObject", &key, form);
        let mut b = vec![];
        if let Some(t) = tag {
            b.extend(format!("/Artifact <</Papermoth /{t}>> BDC\n").as_bytes());
        }
        b.extend(b"q\n");
        ins(&mut b, &m.as_coeffs(), "cm");
        b.extend(format!("/{} Do\nQ\n", key.text()).as_bytes());
        if tag.is_some() {
            b.extend(b"EMC\n");
        }
        self.add_content(page, &b, under);
    }
    /// Add instructions before or after those of the page, each side kept to itself.
    pub fn add_content(&mut self, page: Id, data: &[u8], under: bool) {
        let mut v = self.contents(page);
        // Whatever state the page leaves behind must not reach what is added.
        let guarded = v.first().and_then(Obj::as_ref_id).and_then(|i| self.data(i)).is_some_and(|d| d == b"q\n");
        if !guarded {
            let a = self.add(Stream::new(Dict::new(), b"q\n"));
            let b = self.add(Stream::new(Dict::new(), b"\nQ\n"));
            v.insert(0, a.into());
            v.push(b.into());
        }
        let id = self.add(Stream::new(Dict::new(), data));
        if under {
            // After the first `q`, so that the guard stays in front.
            let mut wrapped = data.to_vec();
            wrapped.push(b'\n');
            self.set(id, Stream::new(Dict::new(), &wrapped));
            v.insert(1, id.into());
        } else {
            v.push(id.into());
        }
        self.edit(page, |d| {
            d.set("Contents", v);
        });
    }
    /// Remove what `stamp_page` drew with this tag. True if there was any.
    pub fn unstamp_page(&mut self, page: Id, tag: &str) -> bool {
        let want = format!("/Artifact <</Papermoth /{tag}>> BDC");
        let v = self.contents(page);
        let keep: Vec<Obj> = v
            .iter()
            .filter(|c| {
                !c.as_ref_id().and_then(|i| self.data(i)).is_some_and(|d| d.starts_with(want.as_bytes()))
            })
            .cloned()
            .collect();
        if keep.len() == v.len() {
            return false;
        }
        self.edit(page, |d| {
            d.set("Contents", keep);
        });
        true
    }
}

/// An arrow head or other mark at the end of a line that comes from `from` and ends at `to`.
pub fn line_end(p: &mut Pen, style: End, from: Point, to: Point, w: f64, fill: Option<Rgb>, line: Rgb) {
    let d = to - from;
    if d.hypot() < 1e-6 || style == End::None {
        return;
    }
    let u = d / d.hypot();
    let n = Vec2::new(-u.y, u.x);
    let s = (w * 4.).max(6.);
    let inner = fill.unwrap_or(line);
    match style {
        End::None => {}
        End::Open | End::Closed => {
            let a = to - u * s * 1.1 + n * s * 0.5;
            let b = to - u * s * 1.1 - n * s * 0.5;
            p.fill(inner);
            p.poly(&[a, to, b], style == End::Closed).paint(style == End::Closed, true);
        }
        End::OpenBack | End::ClosedBack => {
            let a = to + u * s * 1.1 + n * s * 0.5;
            let b = to + u * s * 1.1 - n * s * 0.5;
            p.fill(inner);
            p.poly(&[a, to, b], style == End::ClosedBack).paint(style == End::ClosedBack, true);
        }
        End::Circle => {
            p.fill(inner).shape(&kurbo::Circle::new(to, s * 0.45)).paint(true, true);
        }
        End::Square => {
            p.fill(inner);
            let k = s * 0.42;
            p.poly(&[to + u * k + n * k, to + u * k - n * k, to - u * k - n * k, to - u * k + n * k], true).paint(true, true);
        }
        End::Diamond => {
            p.fill(inner);
            let k = s * 0.55;
            p.poly(&[to + u * k, to + n * k, to - u * k, to - n * k], true).paint(true, true);
        }
        End::Butt => {
            p.poly(&[to + n * s * 0.5, to - n * s * 0.5], false).paint(false, true);
        }
        End::Slash => {
            let v = (n * 0.87 + u * 0.5) * s * 0.55;
            p.poly(&[to + v, to - v], false).paint(false, true);
        }
    }
}

/// How a line ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum End {
    #[default]
    None,
    Open,
    Closed,
    Circle,
    Square,
    Diamond,
    Butt,
    Slash,
    OpenBack,
    ClosedBack,
}

impl End {
    pub const ALL: [(End, &'static str, &'static str); 10] = [
        (End::None, "None", "None"),
        (End::Open, "OpenArrow", "Open arrow"),
        (End::Closed, "ClosedArrow", "Closed arrow"),
        (End::Circle, "Circle", "Circle"),
        (End::Square, "Square", "Square"),
        (End::Diamond, "Diamond", "Diamond"),
        (End::Butt, "Butt", "Bar"),
        (End::Slash, "Slash", "Slash"),
        (End::OpenBack, "ROpenArrow", "Open arrow, backwards"),
        (End::ClosedBack, "RClosedArrow", "Closed arrow, backwards"),
    ];
    pub fn from_name(s: &str) -> Self {
        Self::ALL.iter().find(|e| e.1 == s).map_or(End::None, |e| e.0)
    }
    pub fn key(self) -> &'static str {
        Self::ALL.iter().find(|e| e.0 == self).map_or("None", |e| e.1)
    }
}

/// The outline of a cloud along a closed line.
pub fn cloud(p: &[Point], size: f64) -> BezPath {
    let mut out = BezPath::new();
    if p.len() < 3 {
        return out;
    }
    // Bumps must swell outwards, whichever way round the points run.
    let area: f64 = (0..p.len()).map(|i| p[i].to_vec2().cross(p[(i + 1) % p.len()].to_vec2())).sum();
    let pts: Vec<Point> = if area > 0. { p.to_vec() } else { p.iter().rev().copied().collect() };
    let step = size.max(2.) * 1.5;
    let mut knots = vec![];
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let n = (a.distance(b) / step).round().max(1.) as usize;
        for k in 0..n {
            knots.push(a.lerp(b, k as f64 / n as f64));
        }
    }
    let n = knots.len();
    out.move_to(knots[0]);
    for i in 0..n {
        let (a, b) = (knots[i], knots[(i + 1) % n]);
        let d = b - a;
        let o = Vec2::new(d.y, -d.x) * 0.72;
        out.curve_to(a + o - d * 0.12, b + o + d * 0.12, b);
    }
    out.close_path();
    out
}

/// A smooth line through points drawn by hand.
pub fn smooth(p: &[Point]) -> BezPath {
    let mut b = BezPath::new();
    let Some(first) = p.first() else { return b };
    b.move_to(*first);
    if p.len() == 1 {
        b.line_to(*first + Vec2::new(0.01, 0.));
        return b;
    }
    if p.len() == 2 {
        b.line_to(p[1]);
        return b;
    }
    for i in 0..p.len() - 1 {
        let p0 = p[i.saturating_sub(1)];
        let (p1, p2) = (p[i], p[i + 1]);
        let p3 = p[(i + 2).min(p.len() - 1)];
        b.curve_to(p1 + (p2 - p0) / 6., p2 - (p3 - p1) / 6., p2);
    }
    b
}

/// Leave out points that add nothing to the shape of a line.
pub fn thin_out(p: &[Point], tol: f64) -> Vec<Point> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut stack = vec![(0, p.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let l = kurbo::Line::new(p[a], p[b]);
        let (mut far, mut at) = (0., a);
        for (i, q) in p.iter().enumerate().take(b).skip(a + 1) {
            let d = kurbo::ParamCurveNearest::nearest(&l, *q, 1e-3).distance_sq.sqrt();
            if d > far {
                (far, at) = (d, i);
            }
        }
        if far > tol {
            keep[at] = true;
            stack.extend([(a, at), (at, b)]);
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}
