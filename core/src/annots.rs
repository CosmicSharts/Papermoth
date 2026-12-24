//! Comments, marks, stamps and links: reading, writing and drawing them.

use crate::doc::Doc;
use crate::draw::{End, Pen, Rgb, cloud, line_end, smooth};
use crate::fonts::{Align, Font, Laid, Std, StdFont};
use crate::obj::*;
use crate::outline::{self, Target};
use kurbo::{Affine, BezPath, Point, Rect, Shape, Vec2};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Kind {
    #[default]
    Note,
    Link,
    Text,
    Line,
    Square,
    Circle,
    Polygon,
    PolyLine,
    Highlight,
    Underline,
    Squiggly,
    StrikeOut,
    Caret,
    Stamp,
    Ink,
    Popup,
    File,
    Widget,
    Redact,
    Other,
}

const KINDS: [(Kind, &str, &str); 19] = [
    (Kind::Note, "Text", "Note"),
    (Kind::Link, "Link", "Link"),
    (Kind::Text, "FreeText", "Text box"),
    (Kind::Line, "Line", "Line"),
    (Kind::Square, "Square", "Rectangle"),
    (Kind::Circle, "Circle", "Oval"),
    (Kind::Polygon, "Polygon", "Polygon"),
    (Kind::PolyLine, "PolyLine", "Connected lines"),
    (Kind::Highlight, "Highlight", "Highlight"),
    (Kind::Underline, "Underline", "Underline"),
    (Kind::Squiggly, "Squiggly", "Wavy underline"),
    (Kind::StrikeOut, "StrikeOut", "Strikethrough"),
    (Kind::Caret, "Caret", "Inserted text"),
    (Kind::Stamp, "Stamp", "Stamp"),
    (Kind::Ink, "Ink", "Pencil"),
    (Kind::Popup, "Popup", "Popup"),
    (Kind::File, "FileAttachment", "Attached file"),
    (Kind::Widget, "Widget", "Form field"),
    (Kind::Redact, "Redact", "Marked for redaction"),
];

impl Kind {
    pub fn from_name(s: &str) -> Self {
        KINDS.iter().find(|k| k.1 == s).map_or(Self::Other, |k| k.0)
    }
    pub fn key(self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self).map_or("Text", |k| k.1)
    }
    pub fn title(self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self).map_or("Comment", |k| k.2)
    }
    /// Marks that lie on words.
    pub fn on_text(self) -> bool {
        matches!(self, Self::Highlight | Self::Underline | Self::Squiggly | Self::StrikeOut)
    }
    /// Something a person said, rather than part of the document.
    pub fn is_comment(self) -> bool {
        !matches!(self, Self::Link | Self::Widget | Self::Popup | Self::Other | Self::Redact)
    }
}

/// How written text looks.
#[derive(Clone, PartialEq, Debug)]
pub struct TextLook {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub size: f64,
    pub color: Rgb,
    pub align: Align,
}

impl Default for TextLook {
    fn default() -> Self {
        Self { family: "Helvetica".into(), bold: false, italic: false, size: 12., color: [0.; 3], align: Align::Left }
    }
}

impl TextLook {
    pub fn font(&self) -> Font {
        Font::pick(&self.family, self.bold, self.italic)
    }
}

/// A comment or other thing that lies on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Annot {
    pub id: Id,
    pub page: Id,
    pub kind: Kind,
    pub rect: Rect,
    pub contents: String,
    pub author: String,
    pub subject: String,
    pub created: Option<i64>,
    pub modified: Option<i64>,
    pub color: Option<Rgb>,
    pub fill: Option<Rgb>,
    pub opacity: f32,
    pub width: f64,
    pub dash: Vec<f64>,
    pub flags: u32,
    /// For marks on words: corners in the order bottom left, bottom right, top right, top left.
    pub quads: Vec<[Point; 4]>,
    /// The two ends of a line, or the corners of a polygon.
    pub points: Vec<Point>,
    pub ink: Vec<Vec<Point>>,
    pub ends: (End, End),
    /// Size of the bumps of a cloud; 0 for a plain edge.
    pub cloud: f64,
    pub reply_to: Option<Id>,
    /// Belongs together with the comment it replies to (as the caret with its strikethrough).
    pub grouped: bool,
    /// A status given to the comment it replies to: `Accepted`, `Completed`, `Marked`, …
    pub state: Option<String>,
    /// The kind of icon, or the name of a stamp.
    pub icon: String,
    pub look: TextLook,
    /// The line from a text box to what it is about.
    pub callout: Vec<Point>,
    pub intent: String,
    /// The box the text stands in, within `rect` (which also holds the callout line).
    pub text_box: Option<Rect>,
    pub target: Option<Target>,
    pub locked: bool,
    /// For measuring lines: units per point, and the unit.
    pub scale: Option<(f64, String)>,
    /// Degrees by which a stamp is turned.
    pub turn: f64,
    /// Words that will stand over a redacted place, in `look`, and whether they fill it.
    pub over: String,
    pub repeat: bool,
}

impl Default for Annot {
    fn default() -> Self {
        Self {
            id: Id::default(),
            page: Id::default(),
            kind: Kind::Note,
            rect: Rect::ZERO,
            contents: String::new(),
            author: String::new(),
            subject: String::new(),
            created: None,
            modified: None,
            color: Some([1., 0.82, 0.]),
            fill: None,
            opacity: 1.,
            width: 1.,
            dash: vec![],
            flags: 4,
            quads: vec![],
            points: vec![],
            ink: vec![],
            ends: Default::default(),
            cloud: 0.,
            reply_to: None,
            grouped: false,
            state: None,
            icon: String::new(),
            look: TextLook::default(),
            callout: vec![],
            intent: String::new(),
            text_box: None,
            target: None,
            locked: false,
            scale: None,
            turn: 0.,
            over: String::new(),
            repeat: false,
        }
    }
}

fn pts(v: &[f64]) -> Vec<Point> {
    v.chunks_exact(2).map(|c| Point::new(c[0], c[1])).collect()
}
fn flat(p: &[Point]) -> Obj {
    let r = |v: f64| (v * 100.).round() / 100.;
    nums(&p.iter().flat_map(|p| [r(p.x), r(p.y)]).collect::<Vec<_>>())
}

/// Read a color given as gray, RGB or CMYK numbers.
pub fn color_of(v: &[f64]) -> Option<Rgb> {
    if v.is_empty() {
        return None;
    }
    let c = crate::content::device_rgb(&v.iter().map(|f| *f as f32).collect::<Vec<_>>());
    Some(c.map(|c| c as f32 / 255.))
}

/// Read `/Helv 12 Tf 0 g`: font name, size, color.
pub fn read_da(s: &str) -> (String, f64, Rgb) {
    let mut v: Vec<f64> = vec![];
    let (mut font, mut size, mut color) = (String::new(), 0., [0.; 3]);
    for t in s.split_whitespace() {
        match t {
            "Tf" => size = v.last().copied().unwrap_or(0.),
            "g" | "rg" | "k" => color = color_of(&v).unwrap_or([0.; 3]),
            t if t.starts_with('/') => {
                font = t[1..].to_string();
                v.clear();
            }
            t => match t.parse() {
                Ok(f) => v.push(f),
                Err(_) => v.clear(),
            },
        }
        if matches!(t, "Tf" | "g" | "rg" | "k") {
            v.clear();
        }
    }
    (font, size, color)
}

fn hex(c: Rgb) -> String {
    let b = c.map(|v| (v * 255.).round() as u8);
    format!("#{:02X}{:02X}{:02X}", b[0], b[1], b[2])
}

/// Read the parts of a style such as `font: bold 12pt Arial; color:#FF0000; text-align:center`.
pub(crate) fn read_style(s: &str, l: &mut TextLook) {
    for part in s.split(';') {
        let Some((k, v)) = part.split_once(':') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "font" => {
                let mut fam: Vec<&str> = vec![];
                for t in v.split_whitespace() {
                    let n = t.trim_end_matches("pt").parse::<f64>();
                    match t {
                        "bold" => l.bold = true,
                        "italic" => l.italic = true,
                        "normal" => {}
                        _ if n.is_ok() => l.size = n.unwrap_or(l.size),
                        t => fam.push(t),
                    }
                }
                let f = fam.join(" ");
                let f = f.split(',').next().unwrap_or("").trim_matches(['\'', '"', ' ']);
                if !f.is_empty() {
                    l.family = f.to_string();
                }
            }
            "font-family" => l.family = v.split(',').next().unwrap_or("").trim_matches(['\'', '"', ' ']).to_string(),
            "font-size" => l.size = v.trim_end_matches("pt").parse().unwrap_or(l.size),
            "font-weight" => l.bold = v == "bold" || v.parse::<f64>().is_ok_and(|w| w >= 600.),
            "font-style" => l.italic = v == "italic",
            "color" if v.len() == 7 && v.starts_with('#') => {
                let h = |i: usize| u8::from_str_radix(v.get(i..i + 2).unwrap_or("0"), 16).unwrap_or(0) as f32 / 255.;
                l.color = [h(1), h(3), h(5)];
            }
            "text-align" => {
                l.align = match v {
                    "center" => Align::Center,
                    "right" => Align::Right,
                    _ => Align::Left,
                }
            }
            _ => {}
        }
    }
}

impl Doc {
    /// The things that lie on a page, in drawing order.
    pub fn annot_ids(&self, page: Id) -> Vec<Id> {
        let d = self.page_dict(page);
        self.key(&d, "Annots").as_arr().unwrap_or(&[]).iter().filter_map(Obj::as_ref_id).collect()
    }

    /// Give every annotation of a page a number of its own (a few files write them in place).
    pub fn number_annots(&mut self, page: Id) {
        let d = self.page_dict(page);
        let a = self.key(&d, "Annots");
        let Some(a) = a.as_arr().filter(|a| a.iter().any(|o| o.as_dict().is_some())).map(<[Obj]>::to_vec) else {
            return;
        };
        let v: Vec<Obj> =
            a.into_iter().map(|o| if o.as_dict().is_some() { Obj::Ref(self.add(o)) } else { o }).collect();
        self.set_annots(page, v);
    }

    fn set_annots(&mut self, page: Id, v: Vec<Obj>) {
        self.edit(page, |d| {
            if v.is_empty() {
                d.remove("Annots");
            } else {
                d.set("Annots", v);
            }
        });
    }

    pub fn annots(&self, page: Id) -> Vec<Annot> {
        let mut names = None;
        self.annot_ids(page).into_iter().filter_map(|i| self.read_annot(page, i, &mut names)).collect()
    }
    pub fn annot(&self, page: Id, id: Id) -> Option<Annot> {
        self.read_annot(page, id, &mut None)
    }

    fn read_annot(&self, page: Id, id: Id, names: &mut Option<std::sync::Arc<FxHashMap<Vec<u8>, Obj>>>) -> Option<Annot> {
        let o = self.get(id);
        let d = o.as_dict()?;
        let kind = Kind::from_name(&self.name_of(d, "Subtype")?);
        let bs = self.dict_of(d, "BS");
        let border = self.floats(&self.key(d, "Border"));
        let t = |k: &str| self.text(d, k).unwrap_or_default();
        let c = |k: &str| color_of(&self.floats(&self.key(d, k)));
        let dash = if bs.is("S", "D") {
            let v = self.floats(&self.key(&bs, "D"));
            if v.is_empty() { vec![3.] } else { v }
        } else {
            vec![]
        };
        let quads = pts(&self.floats(&self.key(d, "QuadPoints")))
            .chunks_exact(4)
            .map(|q| {
                // The standard and most programs disagree about the order of the corners.
                let mut v = [q[0], q[1], q[2], q[3]];
                let top = |a: Point, b: Point| (a.y + b.y) / 2.;
                if top(v[0], v[1]) >= top(v[2], v[3]) {
                    v = [q[2], q[3], q[1], q[0]];
                }
                v
            })
            .collect();
        let ends = self.key(d, "LE");
        let end = |i: usize| match &*ends {
            Obj::Arr(a) => a.get(i).and_then(Obj::as_name).map_or(End::None, |n| End::from_name(&n.text())),
            Obj::Name(n) if i == 1 || kind == Kind::Text => End::from_name(&n.text()),
            _ => End::None,
        };
        let ends = (end(0), end(1));
        let mut look = TextLook::default();
        let mut edge = None;
        if kind == Kind::Text {
            let (f, s, col) = read_da(&t("DA"));
            look.size = if s > 0. { s } else { 12. };
            look.color = col;
            look.family = match f.to_lowercase() {
                f if f.contains("tim") || f.contains("tiro") => "Times",
                f if f.contains("cour") => "Courier",
                _ => "Helvetica",
            }
            .into();
            let l = f.to_lowercase();
            look.bold = l.contains("bo") && !l.contains("book");
            look.italic = l.contains("it") || l.contains("ob");
            look.align = match self.int(d, "Q") {
                Some(1) => Align::Center,
                Some(2) => Align::Right,
                _ => Align::Left,
            };
            if let Some(s) = self.text(d, "DS") {
                edge = Some(col).filter(|_| s.contains("color:"));
                read_style(&s, &mut look);
            }
        }
        if kind == Kind::Redact {
            let (_, s, col) = read_da(&t("DA"));
            look.size = s;
            look.color = if d.has("DA") { col } else { [1.; 3] };
        }
        let rect = self.rect(d, "Rect").unwrap_or_default();
        let rd = self.floats(&self.key(d, "RD"));
        let target = if d.has("Dest") || d.has("A") {
            let n = names.get_or_insert_with(|| outline::named_dests(self));
            outline::target_of(self, d, n)
        } else {
            None
        };
        let flags = self.int(d, "F").unwrap_or(0) as u32;
        let state = self.text(d, "State").filter(|_| kind == Kind::Note);
        let points = match kind {
            Kind::Line => pts(&self.floats(&self.key(d, "L"))),
            _ => pts(&self.floats(&self.key(d, "Vertices"))),
        };
        Some(Annot {
            id,
            page,
            kind,
            rect,
            contents: t("Contents").replace("\r\n", "\n").replace('\r', "\n"),
            author: t("T"),
            subject: t("Subj"),
            created: self.text(d, "CreationDate").and_then(|s| crate::read_date(&s)),
            modified: self.text(d, "M").and_then(|s| crate::read_date(&s)),
            color: c("C"),
            fill: edge.or_else(|| c("IC")),
            opacity: self.num(d, "CA").unwrap_or(1.) as f32,
            width: self.num(&bs, "W").or(border.get(2).copied()).unwrap_or(1.),
            dash,
            flags,
            quads,
            points,
            ink: self
                .key(d, "InkList")
                .as_arr()
                .unwrap_or(&[])
                .iter()
                .map(|l| pts(&self.floats(&self.res(l))))
                .collect(),
            ends,
            cloud: {
                let be = self.dict_of(d, "BE");
                if be.is("S", "C") { self.num(&be, "I").unwrap_or(1.) } else { 0. }
            },
            reply_to: d.id("IRT"),
            grouped: d.is("RT", "Group"),
            state,
            icon: self.name_of(d, "Name").unwrap_or_default(),
            look,
            callout: pts(&self.floats(&self.key(d, "CL"))),
            intent: self.name_of(d, "IT").unwrap_or_default(),
            text_box: (kind == Kind::Text && rd.len() == 4)
                .then(|| Rect::new(rect.x0 + rd[0], rect.y0 + rd[1], rect.x1 - rd[2], rect.y1 - rd[3])),
            target,
            locked: flags & 128 != 0,
            scale: self.read_measure(d),
            turn: self.num(d, "Rotation").unwrap_or(0.),
            over: t("OverlayText"),
            repeat: self.key(d, "Repeat").as_bool().unwrap_or(false),
        })
    }

    fn read_measure(&self, d: &Dict) -> Option<(f64, String)> {
        let m = self.dict_of(d, "Measure");
        let k = if m.has("D") { "D" } else { "X" };
        let a = self.key(&m, k);
        let first = self.res(a.as_arr()?.first()?);
        let f = first.as_dict()?;
        let x = self.key(&m, "X");
        let per = x.as_arr().and_then(|a| a.first().map(|o| self.res(o))).and_then(|o| o.as_dict().and_then(|d| self.num(d, "C")));
        Some((per.or_else(|| self.num(f, "C"))?, self.text(f, "U").unwrap_or_default()))
    }

    /// Add something to a page. Returns its number.
    pub fn add_annot(&mut self, page: Id, a: &Annot) -> Id {
        let id = self.reserve();
        self.put_annot(id, page, a, false);
        self.number_annots(page);
        let d = self.page_dict(page);
        let mut v = self.key(&d, "Annots").as_arr().unwrap_or(&[]).to_vec();
        v.push(Obj::Ref(id));
        self.set_annots(page, v);
        id
    }
    /// Change something that is there already.
    pub fn set_annot(&mut self, a: &Annot) {
        self.put_annot(a.id, a.page, a, true);
    }

    fn put_annot(&mut self, id: Id, page: Id, a: &Annot, exists: bool) {
        let old = self.get(id);
        let mut d = old.as_dict().cloned().unwrap_or_default();
        d.set("Type", name("Annot"));
        d.set("Subtype", name(a.kind.key()));
        d.set("P", page);
        if !d.has("NM") {
            let r = crate::crypt::random::<12>();
            d.set("NM", text(&r.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        }
        d.set("F", a.flags & !128 | if a.locked { 128 } else { 0 });
        d.set("M", text(&a.modified.map_or_else(crate::now, crate::pdf_date)));
        if a.kind.is_comment() && !d.has("CreationDate") {
            d.set("CreationDate", text(&a.created.map_or_else(crate::now, crate::pdf_date)));
        }
        let mut put = |k: &str, v: Option<Obj>| {
            match v {
                Some(v) => {
                    d.set(k, v);
                }
                None => {
                    d.remove(k);
                }
            };
        };
        let s = |t: &str| (!t.is_empty()).then(|| text(t));
        let c = |c: Option<Rgb>| c.map(|c| nums(&c.map(|c| (c as f64 * 1000.).round() / 1000.)));
        put("Contents", s(&a.contents));
        put("RC", None);
        put("T", s(&a.author));
        put("Subj", s(if a.subject.is_empty() && a.kind.is_comment() { a.kind.title() } else { &a.subject }));
        put("C", c(a.color));
        put("CA", (a.opacity < 1.).then(|| (a.opacity as f64).into()));
        put("IRT", a.reply_to.map(Obj::Ref));
        put("RT", (a.reply_to.is_some() && a.grouped).then(|| name("Group")));
        put("IT", (!a.intent.is_empty()).then(|| name(&a.intent)));
        if let Some(st) = &a.state {
            put("State", Some(text(st)));
            put("StateModel", Some(text(if matches!(st.as_str(), "Marked" | "Unmarked") { "Marked" } else { "Review" })));
        }
        if !a.icon.is_empty() {
            put("Name", Some(name(&a.icon)));
        }
        put("Rotation", (a.turn != 0.).then(|| a.turn.into()));
        let edged = matches!(
            a.kind,
            Kind::Line | Kind::Square | Kind::Circle | Kind::Polygon | Kind::PolyLine | Kind::Ink | Kind::Text | Kind::Link
        );
        if edged {
            let mut bs = dict! {"W" => a.width, "S" => name(if a.dash.is_empty() { "S" } else { "D" })};
            if !a.dash.is_empty() {
                bs.set("D", nums(&a.dash));
            }
            put("BS", Some(bs.into()));
            put("Border", (a.kind == Kind::Link).then(|| nums(&[0., 0., a.width])));
        }
        if matches!(a.kind, Kind::Line | Kind::Square | Kind::Circle | Kind::Polygon | Kind::PolyLine | Kind::Redact) {
            put("IC", c(a.fill));
        }
        if a.kind == Kind::Redact {
            put("OverlayText", s(&a.over));
            put("Repeat", a.repeat.then(|| true.into()));
            let [r, g, b] = a.look.color;
            put("DA", (!a.over.is_empty()).then(|| text(&format!("{r:.3} {g:.3} {b:.3} rg /Helv 0 Tf"))));
            put("Q", (!a.over.is_empty()).then(|| 1.into()));
        }
        if matches!(a.kind, Kind::Square | Kind::Circle | Kind::Polygon | Kind::Text) {
            put("BE", (a.cloud > 0.).then(|| dict! {"S" => name("C"), "I" => a.cloud}.into()));
        }
        match a.kind {
            Kind::Highlight | Kind::Underline | Kind::Squiggly | Kind::StrikeOut | Kind::Redact | Kind::Link
                if !a.quads.is_empty() =>
            {
                // The order that programs expect: top left, top right, bottom left, bottom right.
                let v: Vec<Point> = a.quads.iter().flat_map(|q| [q[3], q[2], q[0], q[1]]).collect();
                put("QuadPoints", Some(flat(&v)));
            }
            Kind::Line => {
                put("L", Some(flat(&a.points)));
                put("LE", Some(vec![name(a.ends.0.key()), name(a.ends.1.key())].into()));
            }
            Kind::Polygon => put("Vertices", Some(flat(&a.points))),
            Kind::PolyLine => {
                put("Vertices", Some(flat(&a.points)));
                put("LE", Some(vec![name(a.ends.0.key()), name(a.ends.1.key())].into()));
            }
            Kind::Ink => put("InkList", Some(a.ink.iter().map(|l| flat(l)).collect::<Vec<_>>().into())),
            Kind::Text => {
                let l = &a.look;
                let f = match (l.family.as_str(), l.bold, l.italic) {
                    ("Times", false, false) => "TiRo",
                    ("Times", true, false) => "TiBo",
                    ("Times", false, true) => "TiIt",
                    ("Times", true, true) => "TiBI",
                    ("Courier", false, false) => "Cour",
                    ("Courier", true, false) => "CoBo",
                    ("Courier", false, true) => "CoOb",
                    ("Courier", true, true) => "CoBO",
                    (_, false, false) => "Helv",
                    (_, true, false) => "HeBo",
                    (_, false, true) => "HeOb",
                    (_, true, true) => "HeBO",
                };
                // The first color is that of the edge; the words have theirs in the style that follows.
                let [r, g, b] = a.fill.filter(|_| a.intent != "FreeTextTypeWriter").unwrap_or(l.color);
                put("DA", Some(text(&format!("{r:.3} {g:.3} {b:.3} rg /{f} {} Tf", l.size))));
                let (w, i) = (if l.bold { "bold " } else { "" }, if l.italic { "italic " } else { "" });
                let al = match l.align {
                    Align::Center => "center",
                    Align::Right => "right",
                    _ => "left",
                };
                put("DS", Some(text(&format!(
                    "font: {i}{w}{}pt '{}',sans-serif; text-align:{al}; color:{}", l.size, l.family, hex(l.color)
                ))));
                put("Q", Some(match l.align {
                    Align::Center => 1,
                    Align::Right => 2,
                    _ => 0,
                }.into()));
                put("CL", (!a.callout.is_empty()).then(|| flat(&a.callout)));
                put("LE", (!a.callout.is_empty()).then(|| name(a.ends.0.key())));
                if a.callout.is_empty() {
                    put("RD", None);
                }
            }
            _ => {}
        }
        if a.kind == Kind::Link {
            put("Dest", None);
            put("A", None);
            match &a.target {
                Some(Target::Page(t)) => put("Dest", Some(t.to_obj())),
                Some(t) => put("A", Some(outline::action(t))),
                None => {}
            }
        }
        if let Some((per, unit)) = &a.scale {
            let f = |c: f64, u: &str| vec![Obj::Dict(dict! {"Type" => name("NumberFormat"), "U" => text(u), "C" => c, "D" => 100, "F" => name("D")})];
            put("Measure", Some(dict! {
                "Type" => name("Measure"), "Subtype" => name("RL"), "R" => text(&format!("1 pt = {per:.5} {unit}")),
                "X" => f(*per, unit), "D" => f(1., unit), "A" => f(1., &format!("sq {unit}")),
            }.into()));
            put("Cap", (a.kind == Kind::Line).then_some(Obj::Bool(true)));
        }
        // What it looks like. Things drawn by others are left as they are unless they changed.
        let skip = matches!(a.kind, Kind::Widget | Kind::Popup | Kind::Other | Kind::Link)
            || a.kind == Kind::Stamp && exists
            || a.state.is_some();
        let mut rect = a.rect;
        if !skip {
            let (form, r) = self.picture(a);
            rect = r;
            let ap = self.add(form);
            d.set("AP", dict! {"N" => ap});
            d.remove("AS");
        }
        if a.kind == Kind::Text
            && !a.callout.is_empty()
            && let Some(b) = a.text_box
        {
            d.set("RD", nums(&[b.x0 - rect.x0, b.y0 - rect.y0, rect.x1 - b.x1, rect.y1 - b.y1]));
        }
        d.set("Rect", rect);
        self.set(id, d);
    }

    /// Draw a comment. Returns the drawing and the box it fills, in page space.
    fn picture(&mut self, a: &Annot) -> (Stream, Rect) {
        let mut p = Pen::new();
        let color = a.color.unwrap_or([0.; 3]);
        let mut r = a.rect;
        let grow = |p: &[Point], by: f64| {
            let mut b = p.first().map_or(Rect::ZERO, |q| Rect::from_points(*q, *q));
            p.iter().for_each(|q| b = b.union_pt(*q));
            b.inflate(by, by)
        };
        let all: Vec<Point> = a.quads.iter().flatten().copied().collect();
        match a.kind {
            Kind::Highlight => {
                r = grow(&all, 2.);
                p.alpha(a.opacity, true).fill(color);
                for q in &a.quads {
                    let h = (q[3] - q[0]).hypot();
                    let out = (q[1] - q[0]) / (q[1] - q[0]).hypot().max(1e-6) * h * 0.16;
                    let mut b = BezPath::new();
                    b.move_to(q[0]);
                    b.line_to(q[1]);
                    b.curve_to(q[1].lerp(q[2], 0.2) + out, q[1].lerp(q[2], 0.8) + out, q[2]);
                    b.line_to(q[3]);
                    b.curve_to(q[3].lerp(q[0], 0.2) - out, q[3].lerp(q[0], 0.8) - out, q[0]);
                    p.path(&b).paint(true, false);
                    r = r.union(b.bounding_box());
                }
            }
            Kind::Underline | Kind::StrikeOut | Kind::Squiggly => {
                r = grow(&all, 2.);
                p.alpha(a.opacity, false).line(color);
                for q in &a.quads {
                    let up = q[3] - q[0];
                    let h = up.hypot();
                    p.width((h * 0.07).clamp(0.4, 3.));
                    let at = if a.kind == Kind::StrikeOut { 0.42 } else { 0.08 };
                    let (s, e) = (q[0] + up * at, q[1] + (q[2] - q[1]) * at);
                    if a.kind == Kind::Squiggly {
                        let n = ((e - s).hypot() / (h * 0.16)).ceil().max(2.) as usize;
                        let v: Vec<Point> = (0..=n)
                            .map(|i| s.lerp(e, i as f64 / n as f64) + up * if i % 2 == 0 { -0.04 } else { 0.05 })
                            .collect();
                        p.poly(&v, false).paint(false, true);
                    } else {
                        p.poly(&[s, e], false).paint(false, true);
                    }
                }
            }
            Kind::Redact => {
                let q: Vec<[Point; 4]> = if a.quads.is_empty() {
                    let c = a.rect;
                    vec![[Point::new(c.x0, c.y0), Point::new(c.x1, c.y0), Point::new(c.x1, c.y1), Point::new(c.x0, c.y1)]]
                } else {
                    a.quads.clone()
                };
                r = grow(&q.iter().flatten().copied().collect::<Vec<_>>(), 1.);
                p.alpha(0.18, false).fill([0.85, 0.1, 0.1]);
                q.iter().for_each(|q| {
                    p.poly(q, true);
                });
                p.paint(true, false);
                let mut e = Pen { out: std::mem::take(&mut p.out), ..p };
                e.alpha(0.999, false).line([0.85, 0.1, 0.1]).width(0.9);
                q.iter().for_each(|q| {
                    e.poly(q, true);
                });
                e.paint(false, true);
                p = e;
            }
            Kind::Caret => {
                p.alpha(a.opacity, false).fill(color);
                let c = a.rect;
                let m = c.center().x;
                let mut b = BezPath::new();
                b.move_to((c.x0, c.y0));
                b.curve_to((m - c.width() * 0.12, c.y0), (m, c.y0 + c.height() * 0.4), (m, c.y1));
                b.curve_to((m, c.y0 + c.height() * 0.4), (m + c.width() * 0.12, c.y0), (c.x1, c.y0));
                b.close_path();
                p.path(&b).paint(true, false);
            }
            Kind::Note => {
                r = Rect::from_origin_size((a.rect.x0, a.rect.y1 - 20.), (20., 20.));
                p.alpha(a.opacity, false);
                note_icon(&mut p, &a.icon, r, a.color.unwrap_or([1., 0.82, 0.]));
            }
            Kind::File => {
                p.alpha(a.opacity, false).line([0.2; 3]).round().width(1.6);
                let c = a.rect;
                let m = Affine::translate(c.origin().to_vec2()) * Affine::scale_non_uniform(c.width() / 14., c.height() / 20.);
                let mut b = BezPath::new();
                b.move_to((10., 13.));
                b.line_to((10., 5.));
                b.curve_to((10., 1.), (4., 1.), (4., 5.));
                b.line_to((4., 15.));
                b.curve_to((4., 20.), (12., 20.), (12., 15.));
                b.line_to((12., 5.));
                p.path(&(m * b)).paint(false, true);
            }
            Kind::Square | Kind::Circle => {
                p.alpha(a.opacity, false).line(color).width(a.width);
                if let Some(f) = a.fill {
                    p.fill(f);
                }
                if !a.dash.is_empty() {
                    p.dash(&a.dash);
                }
                let draw = a.width > 0. && a.color.is_some();
                if a.cloud > 0. {
                    let c = r.inset(-(3. * a.cloud + a.width));
                    let v: Vec<Point> = if a.kind == Kind::Square {
                        vec![Point::new(c.x0, c.y0), Point::new(c.x1, c.y0), Point::new(c.x1, c.y1), Point::new(c.x0, c.y1)]
                    } else {
                        (0..48)
                            .map(|i| {
                                let t = i as f64 / 48. * std::f64::consts::TAU;
                                c.center() + Vec2::new(t.cos() * c.width() / 2., t.sin() * c.height() / 2.)
                            })
                            .collect()
                    };
                    p.path(&cloud(&v, 4. * a.cloud)).paint(a.fill.is_some(), draw);
                } else {
                    let c = r.inset(-a.width / 2.);
                    if a.kind == Kind::Square {
                        p.rect(c);
                    } else {
                        p.shape(&kurbo::Ellipse::from_rect(c));
                    }
                    p.paint(a.fill.is_some(), draw);
                }
            }
            Kind::Polygon | Kind::PolyLine => {
                r = grow(&a.points, a.width + if a.cloud > 0. { 4. * a.cloud + 2. } else { 1. } + if a.ends == Default::default() { 0. } else { a.width * 5. + 6. });
                p.alpha(a.opacity, false).line(color).width(a.width);
                if let Some(f) = a.fill {
                    p.fill(f);
                }
                if !a.dash.is_empty() {
                    p.dash(&a.dash);
                }
                let closed = a.kind == Kind::Polygon;
                if closed && a.cloud > 0. {
                    p.path(&cloud(&a.points, 4. * a.cloud));
                } else {
                    p.poly(&a.points, closed);
                }
                p.paint(closed && a.fill.is_some(), a.width > 0.);
                let n = a.points.len();
                if !closed && n > 1 {
                    p.dash(&[]);
                    line_end(&mut p, a.ends.0, a.points[1], a.points[0], a.width, a.fill, color);
                    line_end(&mut p, a.ends.1, a.points[n - 2], a.points[n - 1], a.width, a.fill, color);
                }
                if a.scale.is_some() && !a.contents.is_empty() {
                    let c = grow(&a.points, 0.).center();
                    let f = Font::SANS;
                    let w = Laid::new(&a.contents, &f, 9., f64::INFINITY, Align::Left, 1.2).widest();
                    p.fill([1.; 3]).rect(Rect::new(c.x - w / 2. - 2., c.y - 3., c.x + w / 2. + 2., c.y + 8.)).paint(true, false);
                    p.fill(color);
                    p.say(self, &a.contents, &f, 9., c.x - w / 2., c.y);
                    r = r.union(Rect::new(c.x - w / 2. - 2., c.y - 3., c.x + w / 2. + 2., c.y + 8.));
                }
            }
            Kind::Line => {
                let (s, e) = (a.points.first().copied().unwrap_or_default(), a.points.get(1).copied().unwrap_or_default());
                r = grow(&[s, e], a.width * 5. + 8.);
                p.alpha(a.opacity, false).line(color).width(a.width);
                if !a.dash.is_empty() {
                    p.dash(&a.dash);
                }
                let d = e - s;
                let u = d / d.hypot().max(1e-6);
                let back = |k: End| if k == End::Closed { (a.width * 4.).max(6.) } else { 0. };
                let (s2, e2) = (s + u * back(a.ends.0), e - u * back(a.ends.1));
                let label = a.scale.is_some() && !a.contents.is_empty();
                if label {
                    let f = Font::SANS;
                    let w = Laid::new(&a.contents, &f, 9., f64::INFINITY, Align::Left, 1.2).widest() + 6.;
                    let c = s.midpoint(e);
                    if d.hypot() > w + 12. {
                        p.poly(&[s2, c - u * w / 2.], false).poly(&[c + u * w / 2., e2], false).paint(false, true);
                    } else {
                        p.poly(&[s2, e2], false).paint(false, true);
                    }
                    p.save();
                    let mut ang = d.atan2();
                    if ang.abs() > std::f64::consts::FRAC_PI_2 + 0.01 {
                        ang += std::f64::consts::PI;
                    }
                    let y = if d.hypot() > w + 12. { -3. } else { 3. + a.width };
                    p.turn(Affine::translate(c.to_vec2()) * Affine::rotate(ang));
                    p.fill(color);
                    p.say(self, &a.contents, &f, 9., -(w - 6.) / 2., y);
                    p.restore();
                    r = r.union(Rect::from_center_size(c, (w + 24., w + 24.)));
                } else {
                    p.poly(&[s2, e2], false).paint(false, true);
                }
                p.dash(&[]);
                line_end(&mut p, a.ends.0, e, s, a.width, a.fill, color);
                line_end(&mut p, a.ends.1, s, e, a.width, a.fill, color);
            }
            Kind::Ink => {
                let v: Vec<Point> = a.ink.iter().flatten().copied().collect();
                r = grow(&v, a.width + 1.);
                p.alpha(a.opacity, a.intent == "InkHighlight").line(color).width(a.width).round();
                for l in &a.ink {
                    p.path(&smooth(l)).paint(false, true);
                }
            }
            Kind::Text => {
                let b = a.text_box.filter(|_| !a.callout.is_empty()).unwrap_or(a.rect);
                r = b;
                if !a.callout.is_empty() {
                    r = r.union(grow(&a.callout, a.width * 5. + 7.));
                }
                p.alpha(a.opacity, false);
                let edge = a.width > 0. && a.intent != "FreeTextTypeWriter";
                let line = a.fill.unwrap_or(a.look.color);
                if edge {
                    p.line(line).width(a.width);
                    if !a.dash.is_empty() {
                        p.dash(&a.dash);
                    }
                }
                if !a.callout.is_empty() {
                    p.poly(&a.callout, false).paint(false, true);
                    if a.callout.len() > 1 {
                        p.save().dash(&[]);
                        line_end(&mut p, a.ends.0, a.callout[1], a.callout[0], a.width, Some(line), line);
                        p.restore();
                    }
                }
                // For text boxes the color entry is the background, as other programs have it.
                let paper = a.color.filter(|_| a.intent != "FreeTextTypeWriter");
                if paper.is_some() || edge {
                    if let Some(c) = paper {
                        p.fill(c);
                    }
                    p.rect(b.inset(-a.width / 2.)).paint(paper.is_some(), edge);
                }
                let f = a.look.font();
                let (m, w, h) = a.text_area();
                let l = Laid::new(&a.contents, &f, a.look.size, w, a.look.align, 1.2);
                p.save();
                p.rect(b);
                p.out.extend(b"W n\n");
                p.fill(a.look.color);
                p.turn(m * Affine::new([1., 0., 0., -1., 0., h]));
                p.text(self, &l, &a.contents, 0., h - a.look.size * f.ascent().min(1.));
                p.restore();
            }
            Kind::Stamp => {
                stamp_face(self, &mut p, a);
            }
            _ => {}
        }
        let mut s = p.form(r);
        if a.kind == Kind::Highlight || a.opacity < 1. {
            s.dict.set("Group", dict! {"S" => name("Transparency")});
        }
        (s, r)
    }

    /// Change what an existing annotation looks like to a picture made elsewhere.
    pub fn set_annot_form(&mut self, id: Id, form: Id) {
        self.edit(id, |d| {
            d.set("AP", dict! {"N" => form});
            d.remove("AS");
        });
    }

    /// The drawing of an annotation in its present state, and the matrix that puts it on the page.
    pub fn annot_form(&self, id: Id) -> Option<(Id, Affine)> {
        let o = self.get(id);
        let d = o.as_dict()?;
        let ap = self.dict_of(d, "AP");
        let n = ap.get("N")?;
        let form = match &*self.res(n) {
            Obj::Stream(_) => n.as_ref_id()?,
            Obj::Dict(states) => states.get(&self.name_of(d, "AS")?)?.as_ref_id()?,
            _ => return None,
        };
        let f = self.get(form);
        let fd = f.as_dict()?;
        let bbox = self.rect(fd, "BBox")?;
        let m = self.floats(&self.key(fd, "Matrix"));
        let m = if m.len() == 6 { Affine::new([m[0], m[1], m[2], m[3], m[4], m[5]]) } else { Affine::IDENTITY };
        let t = m.transform_rect_bbox(bbox);
        let r = self.rect(d, "Rect")?;
        if t.width() < 1e-6 || t.height() < 1e-6 {
            return None;
        }
        let (sx, sy) = (r.width() / t.width(), r.height() / t.height());
        Some((form, Affine::new([sx, 0., 0., sy, r.x0 - t.x0 * sx, r.y0 - t.y0 * sy])))
    }

    /// Remove annotations, with their popups and replies.
    pub fn delete_annots(&mut self, page: Id, ids: &[Id]) {
        self.number_annots(page);
        let all = self.annot_ids(page);
        let mut gone: FxHashSet<Id> = ids.iter().copied().collect();
        loop {
            let n = gone.len();
            for a in &all {
                let o = self.get(*a);
                let Some(d) = o.as_dict() else { continue };
                if gone.contains(a) {
                    gone.extend(d.id("Popup"));
                } else if [d.id("IRT"), d.id("Parent").filter(|_| d.is("Subtype", "Popup"))]
                    .into_iter()
                    .flatten()
                    .any(|i| gone.contains(&i))
                {
                    gone.insert(*a);
                }
            }
            if gone.len() == n {
                break;
            }
        }
        for g in &gone {
            self.drop_widget(*g);
        }
        let keep: Vec<Obj> = all.iter().filter(|a| !gone.contains(a)).map(|a| Obj::Ref(*a)).collect();
        self.set_annots(page, keep);
        gone.into_iter().for_each(|g| self.delete(g));
    }

    /// Turn annotations into plain page content.
    pub fn flatten(&mut self, page: Id, which: &dyn Fn(&Annot) -> bool) -> usize {
        self.number_annots(page);
        let v: Vec<Annot> = self.annots(page).into_iter().filter(|a| which(a)).collect();
        let mut n = 0;
        for a in &v {
            if matches!(a.kind, Kind::Popup | Kind::Link) || a.state.is_some() {
                continue;
            }
            if a.flags & 2 == 0
                && let Some((form, m)) = self.annot_form(a.id)
            {
                self.edit(form, |d| {
                    d.set("Type", name("XObject"));
                    d.set("Subtype", name("Form"));
                });
                self.stamp_page(page, form, m, false, None);
                n += 1;
            }
        }
        let ids: Vec<Id> = v.iter().filter(|a| a.kind != Kind::Link).map(|a| a.id).collect();
        self.delete_annots(page, &ids);
        n
    }

    /// Move an annotation. Its picture stays as it is, whoever drew it.
    pub fn shift_annot(&mut self, _page: Id, id: Id, by: Vec2) {
        let o = self.get(id);
        let Some(d) = o.as_dict() else { return };
        let mut set = vec![];
        for k in ["QuadPoints", "L", "Vertices", "CL"] {
            let v = self.floats(&self.key(d, k));
            if !v.is_empty() {
                set.push((k, flat(&pts(&v).iter().map(|p| *p + by).collect::<Vec<_>>())));
            }
        }
        if let Some(a) = self.key(d, "InkList").as_arr() {
            let v: Vec<Obj> =
                a.iter().map(|l| flat(&pts(&self.floats(&self.res(l))).iter().map(|p| *p + by).collect::<Vec<_>>())).collect();
            set.push(("InkList", v.into()));
        }
        let r = self.rect(d, "Rect").unwrap_or_default() + by;
        self.edit(id, |d| {
            d.set("Rect", r);
            for (k, v) in set {
                d.set(k, v);
            }
            if !d.is("Subtype", "Widget") {
                d.set("M", text(&crate::now()));
            }
        });
    }

    /// Put a copy of an annotation on a page, on top of the others.
    pub fn copy_annot(&mut self, _from: Id, id: Id, to: Id) -> Id {
        let o = self.get(id);
        let mut d = o.as_dict().cloned().unwrap_or_default();
        for k in ["NM", "Popup", "IRT", "RT", "StructParent"] {
            d.remove(k);
        }
        d.set("P", to);
        let r = crate::crypt::random::<12>();
        d.set("NM", text(&r.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        // The picture is shared until one of the two is changed.
        let new = self.add(d);
        self.number_annots(to);
        let p = self.page_dict(to);
        let mut v = self.key(&p, "Annots").as_arr().unwrap_or(&[]).to_vec();
        v.push(Obj::Ref(new));
        self.set_annots(to, v);
        new
    }

    /// Put a copy of an annotation or field of another document (or an older state of this one)
    /// on a page.
    pub fn import_annot(&mut self, from: &Doc, id: Id, to: Id) -> Id {
        let o = from.get(id);
        let mut d = o.as_dict().cloned().unwrap_or_default();
        // A field takes along what it inherits, under a name of its own.
        let widget = d.is("Subtype", "Widget");
        if widget {
            let mut up = d.id("Parent");
            let mut n = 0;
            while let Some(u) = up.filter(|_| n < 32) {
                let p = from.get(u);
                let Some(p) = p.as_dict() else { break };
                for (k, v) in p.iter() {
                    let k = k.text();
                    if !matches!(k.as_str(), "Kids" | "Parent" | "T") && !d.has(&k) {
                        d.set(&k, v.clone());
                    }
                }
                up = p.id("Parent");
                n += 1;
            }
        }
        for k in ["NM", "Popup", "IRT", "RT", "StructParent", "Parent", "P", "Kids"] {
            d.remove(k);
        }
        let mut im = crate::write::Importer::new(from);
        im.skip.extend(from.page_ids().iter().copied());
        im.skip.insert(from.root());
        let v = im.value(self, &Obj::from(d));
        let mut d = v.as_dict().cloned().unwrap_or_default();
        d.set("P", to);
        let r = crate::crypt::random::<12>();
        d.set("NM", text(&r.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        if widget {
            let stem = from.text(o.as_dict().unwrap(), "T").unwrap_or_else(|| "Field".into());
            let t = self.free_field_name(&stem);
            d.set("T", text(&t));
        }
        let new = self.add(d);
        self.number_annots(to);
        let p = self.page_dict(to);
        let mut v = self.key(&p, "Annots").as_arr().unwrap_or(&[]).to_vec();
        v.push(Obj::Ref(new));
        self.set_annots(to, v);
        if widget {
            crate::forms::hook_field(self, new);
        }
        new
    }

    /// Turn the picture of a stamp around its middle, by degrees against the clock.
    pub fn turn_stamp(&mut self, id: Id, by: f64) {
        let o = self.get(id);
        let Some(d) = o.as_dict() else { return };
        let Some((form, place)) = self.annot_form(id) else { return };
        let f = self.get(form);
        let Some(s) = f.as_stream() else { return };
        let bbox = self.rect(&s.dict, "BBox").unwrap_or_default();
        let m = self.floats(&self.key(&s.dict, "Matrix"));
        let m = if m.len() == 6 { Affine::new([m[0], m[1], m[2], m[3], m[4], m[5]]) } else { Affine::IDENTITY };
        let r = self.rect(d, "Rect").unwrap_or_default();
        // From the drawing to the page as it is now, then around the middle.
        let now = place * m;
        let c = r.center().to_vec2();
        let new = Affine::translate(c) * Affine::rotate(by.to_radians()) * Affine::translate(-c) * now;
        let c6 = new.as_coeffs();
        let new = Affine::new([c6[0], c6[1], c6[2], c6[3], 0., 0.]);
        let mut st = (**s).clone();
        st.dict.set("Matrix", new);
        let turn = (self.num(d, "Rotation").unwrap_or(0.) + by).rem_euclid(360.);
        let t = new.transform_rect_bbox(bbox);
        let rect = Rect::from_center_size(r.center(), t.size());
        let ap = self.add(st);
        self.edit(id, |d| {
            d.set("AP", dict! {"N" => ap});
            d.remove("AS");
            d.set("Rect", rect);
            d.set("Rotation", turn);
        });
    }

    /// Bring a mark in front of all others, or behind them.
    pub fn restack_annot(&mut self, page: Id, id: Id, front: bool) {
        self.number_annots(page);
        let mut v: Vec<Id> = self.annot_ids(page).into_iter().filter(|a| *a != id).collect();
        if front {
            v.push(id);
        } else {
            v.insert(0, id);
        }
        self.set_annots(page, v.into_iter().map(Obj::Ref).collect());
    }
}

/// A box turned by quarter turns: from its own corner, width and height to the page.
pub fn turned_box(b: Rect, turn: f64) -> (Affine, f64, f64) {
    match (turn.rem_euclid(360.) / 90.).round() as i32 % 4 {
        1 => (Affine::new([0., 1., -1., 0., b.x1, b.y0]), b.height(), b.width()),
        2 => (Affine::new([-1., 0., 0., -1., b.x1, b.y1]), b.width(), b.height()),
        3 => (Affine::new([0., -1., 1., 0., b.x0, b.y1]), b.height(), b.width()),
        _ => (Affine::translate((b.x0, b.y0)), b.width(), b.height()),
    }
}

impl Annot {
    /// Where the words of a text box stand: from a corner at the top left, with y going down, to
    /// the page; and the width and height there is for them.
    pub fn text_area(&self) -> (Affine, f64, f64) {
        let b = self.text_box.filter(|_| !self.callout.is_empty()).unwrap_or(self.rect);
        let pad = if self.intent == "FreeTextTypeWriter" { 0. } else { self.width + 2. };
        let (m, w, h) = turned_box(b, self.turn);
        (m * Affine::new([1., 0., 0., -1., pad, h - pad]), (w - 2. * pad).max(4.), (h - 2. * pad).max(4.))
    }
    /// The corners of a box as a quad.
    pub fn quad_of(r: Rect) -> [Point; 4] {
        [Point::new(r.x0, r.y0), Point::new(r.x1, r.y0), Point::new(r.x1, r.y1), Point::new(r.x0, r.y1)]
    }
    /// Move or stretch everything about it.
    pub fn transform(&mut self, m: Affine) {
        self.rect = m.transform_rect_bbox(self.rect);
        self.text_box = self.text_box.map(|b| m.transform_rect_bbox(b));
        for p in self
            .points
            .iter_mut()
            .chain(self.callout.iter_mut())
            .chain(self.quads.iter_mut().flatten())
            .chain(self.ink.iter_mut().flatten())
        {
            *p = m * *p;
        }
    }
    /// The status set by the newest of these replies, if any: accepted, completed, ticked …
    pub fn last_state<'a>(id: Id, all: &'a [Annot], marked: bool) -> Option<&'a Annot> {
        all.iter()
            .filter(|a| a.reply_to == Some(id))
            .filter(|a| a.state.as_deref().is_some_and(|s| matches!(s, "Marked" | "Unmarked") == marked))
            .max_by_key(|a| a.modified)
    }
}

/// Names of the pictures for a note.
pub const NOTE_ICONS: [(&str, &str); 8] = [
    ("Comment", "Comment"),
    ("Note", "Note"),
    ("Key", "Key"),
    ("Help", "Question"),
    ("Check", "Check"),
    ("Cross", "Cross"),
    ("Star", "Star"),
    ("Insert", "Insert text"),
];

fn note_icon(p: &mut Pen, icon: &str, r: Rect, c: Rgb) {
    let m = Affine::translate(r.origin().to_vec2()) * Affine::scale(r.width() / 20.);
    let dark = c.map(|v| v * 0.45);
    p.line(dark).fill(c).width(1.).round();
    let mut b = BezPath::new();
    match icon {
        "Key" => {
            b.extend(kurbo::Circle::new((7., 13.), 4.5).to_path(0.1));
            p.path(&(m * b)).paint(true, true);
            p.width(2.2).poly(&[m * Point::new(10., 10.), m * Point::new(17., 3.)], false).paint(false, true);
            p.poly(&[m * Point::new(14., 6.), m * Point::new(17., 8.5)], false).paint(false, true);
        }
        "Check" | "Cross" => {
            p.width(3.4).line(c);
            if icon == "Check" {
                p.poly(&[m * Point::new(3.5, 10.), m * Point::new(8., 4.5), m * Point::new(16.5, 16.)], false).paint(false, true);
            } else {
                p.poly(&[m * Point::new(4., 4.), m * Point::new(16., 16.)], false);
                p.poly(&[m * Point::new(4., 16.), m * Point::new(16., 4.)], false).paint(false, true);
            }
        }
        "Star" => {
            for i in 0..10 {
                let t = std::f64::consts::PI * (0.5 + i as f64 / 5.);
                let q = Point::new(10., 9.6) + Vec2::from_angle(t) * if i % 2 == 0 { 9. } else { 3.8 };
                if i == 0 { b.move_to(q) } else { b.line_to(q) }
            }
            b.close_path();
            p.path(&(m * b)).paint(true, true);
        }
        "Insert" => {
            b.move_to((2., 3.));
            b.line_to((10., 17.));
            b.line_to((18., 3.));
            b.close_path();
            p.path(&(m * b)).paint(true, true);
        }
        "Note" => {
            b.move_to((3., 1.5));
            b.line_to((12.5, 1.5));
            b.line_to((17., 6.));
            b.line_to((17., 18.5));
            b.line_to((3., 18.5));
            b.close_path();
            b.move_to((12.5, 1.5));
            b.line_to((12.5, 6.));
            b.line_to((17., 6.));
            p.path(&(m * b)).paint(true, true);
            for y in [9.5, 12.5, 15.5] {
                p.poly(&[m * Point::new(5.5, y), m * Point::new(14.5, y)], false);
            }
            p.paint(false, true);
        }
        _ => {
            // A speech bubble.
            b.move_to((2., 18.));
            b.line_to((18., 18.));
            b.line_to((18., 6.));
            b.line_to((10., 6.));
            b.line_to((5.5, 1.5));
            b.line_to((5.5, 6.));
            b.line_to((2., 6.));
            b.close_path();
            p.path(&(m * b)).paint(true, true);
            if icon == "Help" {
                let mut q = BezPath::new();
                q.move_to((7.8, 14.));
                q.curve_to((8., 17.), (12.4, 17.), (12.2, 13.8));
                q.curve_to((12., 12.4), (10., 12.2), (10., 10.4));
                q.move_to((10., 8.4));
                q.line_to((10., 8.));
                p.width(1.5).path(&(m * q)).paint(false, true);
            } else {
                for y in [9.2, 12., 14.8] {
                    p.poly(&[m * Point::new(4.8, y), m * Point::new(15.2, y)], false);
                }
                p.paint(false, true);
            }
        }
    }
}

/// The ready-made stamps: name, words, color, and whether it says who and when.
pub const STAMPS: [(&str, &str, Rgb, bool); 18] = [
    ("Approved", "APPROVED", [0.13, 0.45, 0.2], false),
    ("NotApproved", "NOT APPROVED", [0.72, 0.1, 0.1], false),
    ("Draft", "DRAFT", [0.72, 0.1, 0.1], false),
    ("Final", "FINAL", [0.13, 0.45, 0.2], false),
    ("Completed", "COMPLETED", [0.13, 0.45, 0.2], false),
    ("Confidential", "CONFIDENTIAL", [0.15, 0.3, 0.6], false),
    ("ForPublicRelease", "FOR PUBLIC RELEASE", [0.15, 0.3, 0.6], false),
    ("NotForPublicRelease", "NOT FOR PUBLIC RELEASE", [0.72, 0.1, 0.1], false),
    ("ForComment", "FOR COMMENT", [0.15, 0.3, 0.6], false),
    ("Void", "VOID", [0.72, 0.1, 0.1], false),
    ("Paid", "PAID", [0.13, 0.45, 0.2], false),
    ("Copy", "COPY", [0.35, 0.35, 0.4], false),
    ("SignHere", "SIGN HERE", [0.78, 0.45, 0.], false),
    ("InitialHere", "INITIAL HERE", [0.78, 0.45, 0.], false),
    ("DynApproved", "APPROVED", [0.13, 0.45, 0.2], true),
    ("DynReviewed", "REVIEWED", [0.15, 0.3, 0.6], true),
    ("DynReceived", "RECEIVED", [0.15, 0.3, 0.6], true),
    ("DynRevised", "REVISED", [0.72, 0.1, 0.1], true),
];

/// The size a ready-made or worded stamp takes at first.
pub fn stamp_size(words: &str, second: bool) -> (f64, f64) {
    let f = Font::Std(StdFont { family: Std::Sans, bold: true, italic: false });
    let w = Laid::new(words, &f, 22., f64::INFINITY, Align::Left, 1.2).widest();
    ((w + 26.).max(if second { 170. } else { 60. }), if second { 50. } else { 36. })
}

fn stamp_face(doc: &mut Doc, p: &mut Pen, a: &Annot) {
    let known = STAMPS.iter().find(|s| s.0 == a.icon);
    let words = known.map_or(a.subject.as_str(), |s| s.1);
    let color = a.color.or(known.map(|k| k.2)).unwrap_or([0.72, 0.1, 0.1]);
    let second = known.is_some_and(|k| k.3);
    p.alpha(a.opacity, false);
    let (m, w, h) = turned_box(a.rect, a.turn);
    p.save().turn(m);
    let r = Rect::new(0., 0., w, h);
    let lw = (r.height() * 0.05).clamp(0.8, 4.);
    let c = r.inset(-lw);
    let round = kurbo::RoundedRect::from_rect(c, r.height() * 0.12);
    p.fill(color.map(|v| 1. - (1. - v) * 0.1)).line(color).width(lw);
    p.shape(&round).paint(true, true);
    let f = Font::Std(StdFont { family: Std::Sans, bold: true, italic: false });
    let one = Laid::new(words, &f, 1., f64::INFINITY, Align::Left, 1.2).widest().max(0.1);
    let room = if second { 0.52 } else { 0.72 };
    let size = ((c.width() - 8. * lw).max(1.) / one).min(c.height() * room / 0.75);
    p.fill(color);
    let y = if second { c.y0 + c.height() * 0.44 } else { c.center().y - size * 0.36 };
    p.say(doc, words, &f, size, c.center().x - one * size / 2., y);
    if second {
        let g = Font::Std(StdFont { family: Std::Sans, bold: false, italic: true });
        let t = &a.contents;
        let w1 = Laid::new(t, &g, 1., f64::INFINITY, Align::Left, 1.2).widest().max(0.1);
        let s = ((c.width() - 6. * lw) / w1).min(c.height() * 0.2);
        p.say(doc, t, &g, s, c.center().x - w1 * s / 2., c.y0 + c.height() * 0.17);
    }
    p.restore();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Paint, Painter};
    #[test]
    fn default_look() {
        assert_eq!(read_da("0 0 1 rg /Helv 12 Tf"), ("Helv".into(), 12., [0., 0., 1.]));
        assert_eq!(read_da("/F1 0 Tf 0.5 g").2, [128. / 255.; 3]);
        let mut l = TextLook::default();
        read_style("font: italic bold 14pt 'Times New Roman',serif; color:#FF0000; text-align:center", &mut l);
        assert_eq!((l.family.as_str(), l.size, l.bold, l.italic, l.align), ("Times New Roman", 14., true, true, Align::Center));
    }
    /// A marker dyes the paper, and the words under it stay black.
    #[test]
    fn highlight_lets_words_through() {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 200., 200.);
        d.add_content(p, b"0 g 40 90 60 20 re f", false);
        let r = Rect::new(20., 80., 180., 120.);
        d.add_annot(p, &Annot { kind: Kind::Highlight, rect: r, quads: vec![Annot::quad_of(r)], color: Some([1., 0.9, 0.]), ..Default::default() });
        let t = Painter::new().whole(&d, p, 1., &Paint::default());
        let at = |x: usize, y: usize| {
            let i = (y * t.w as usize + x) * 4;
            [t.rgba[i], t.rgba[i + 1], t.rgba[i + 2]]
        };
        assert!(at(70, 100).iter().all(|v| *v < 40), "the words: {:?}", at(70, 100));
        let c = at(150, 100);
        assert!(c[0] > 230 && c[1] > 190 && c[2] < 150, "the paper: {c:?}");
        assert_eq!(at(150, 20), [255; 3]);
    }
    #[test]
    fn every_kind_draws_and_survives() {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 400., 400.);
        let mut n = 0;
        for (k, ..) in KINDS {
            if matches!(k, Kind::Widget | Kind::Popup) {
                continue;
            }
            let r = Rect::new(20. + (n % 5) as f64 * 70., 300. - (n / 5) as f64 * 80., 75. + (n % 5) as f64 * 70., 340. - (n / 5) as f64 * 80.);
            let a = Annot {
                kind: k, rect: r, contents: "A word".into(), author: "Test".into(), quads: vec![Annot::quad_of(r)],
                points: vec![r.origin(), Point::new(r.x1, r.y1), Point::new(r.x1, r.y0)][..if k == Kind::Line { 2 } else { 3 }].to_vec(),
                ink: vec![vec![r.origin(), r.center(), Point::new(r.x1, r.y0)]], icon: if k == Kind::Stamp { "Draft".into() } else { String::new() },
                ends: (End::Open, End::Closed), created: Some(1000), modified: Some(1000), ..Default::default()
            };
            let id = d.add_annot(p, &a);
            let b = d.annot(p, id).unwrap();
            assert_eq!(b.kind, k);
            assert_eq!(b.contents, "A word");
            if k != Kind::Link {
                let paint = Paint { only: Some(id), paper: false, ..Default::default() };
                let t = Painter::new().whole(&d, p, 1., &paint);
                let ink = t.rgba.chunks(4).filter(|c| c[3] > 20).count();
                assert!(ink > 15, "{k:?} draws {ink} pixels");
            }
            n += 1;
        }
        let e = Doc::open(d.to_bytes(&Default::default()), "").unwrap();
        let p = e.page_ids()[0];
        assert_eq!(e.annots(p).len(), n);
        let mut e = e;
        e.flatten(p, &|a| a.kind != Kind::Link);
        assert_eq!(e.annots(p).len(), 1);
    }
}
