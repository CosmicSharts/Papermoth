//! Reading the drawing instructions of a page, remembering which instruction drew what.

use crate::obj::*;
use hayro_font::{CharCode, Font, FontCache};
use hayro_interpret::InterpreterSettings;
use hayro_interpret::color::ColorSpace;
use hayro_interpret::hayro_cmap::BfString;
use hayro_syntax::object::{
    Dict as HDict, Name as HName, Object as HObject, ObjectIdentifier, Stream as HStream,
};
use hayro_syntax::page::{Page, Resources};
use kurbo::{Affine, BezPath, Point, Rect, Shape, Vec2};
use rustc_hash::FxHashSet;
use smallvec::SmallVec;
use std::ops::Range;

/// An operator: up to three letters.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Opr(pub [u8; 3]);

impl Opr {
    pub const fn new(s: &[u8]) -> Self {
        let mut o = [0; 3];
        let mut i = 0;
        while i < s.len() && i < 3 {
            o[i] = s[i];
            i += 1;
        }
        Self(o)
    }
    pub fn as_bytes(&self) -> &[u8] {
        let n = self.0.iter().position(|b| *b == 0).unwrap_or(3);
        &self.0[..n]
    }
}

/// One instruction: operands, operator, and where it stands in the stream.
#[derive(Debug, Default)]
pub struct Ins {
    pub args: Vec<Obj>,
    pub op: Opr,
    pub span: Range<usize>,
    /// The encoded data of an inline image (`BI … ID … EI`); its dictionary is in `args[0]`.
    pub inline: Option<Range<usize>>,
}

impl Ins {
    fn num(&self, i: usize) -> f64 {
        self.args.get(i).and_then(Obj::as_f64).unwrap_or(0.)
    }
    fn nums<const N: usize>(&self) -> [f64; N] {
        std::array::from_fn(|i| self.num(i))
    }
    fn name(&self, i: usize) -> Option<&Name> {
        self.args.get(i).and_then(Obj::as_name)
    }
}

const fn white(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}
const fn special(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Reads instructions one after another.
pub struct Lexer<'a> {
    pub d: &'a [u8],
    pub at: usize,
}

enum Tok {
    Obj(Obj),
    Op(Opr),
    ArrEnd,
    DictEnd,
}

impl<'a> Lexer<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Self { d, at: 0 }
    }
    fn skip(&mut self) {
        while let Some(&b) = self.d.get(self.at) {
            if white(b) {
                self.at += 1;
            } else if b == b'%' {
                while self.d.get(self.at).is_some_and(|b| *b != b'\n' && *b != b'\r') {
                    self.at += 1;
                }
            } else {
                break;
            }
        }
    }
    fn tok(&mut self, depth: u32) -> Option<Tok> {
        self.skip();
        let d = self.d;
        let b = *d.get(self.at)?;
        Some(match b {
            b'0'..=b'9' | b'+' | b'-' | b'.' => Tok::Obj(self.number()),
            b'/' => {
                self.at += 1;
                Tok::Obj(Obj::Name(self.name()))
            }
            b'(' => Tok::Obj(Obj::Str(self.string())),
            b'<' if d.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                let mut out = Dict::new();
                while depth < 40 {
                    match self.tok(depth + 1) {
                        Some(Tok::Obj(Obj::Name(k))) => match self.tok(depth + 1) {
                            Some(Tok::Obj(v)) => {
                                out.set_name(k, v);
                            }
                            Some(Tok::DictEnd) | None => break,
                            _ => {}
                        },
                        Some(Tok::DictEnd) | None => break,
                        _ => {}
                    }
                }
                Tok::Obj(Obj::Dict(out))
            }
            b'<' => {
                self.at += 1;
                let mut v = vec![];
                let mut hi: Option<u8> = None;
                while let Some(&b) = d.get(self.at) {
                    self.at += 1;
                    let x = match b {
                        b'0'..=b'9' => b - b'0',
                        b'a'..=b'f' => b - b'a' + 10,
                        b'A'..=b'F' => b - b'A' + 10,
                        b'>' => break,
                        _ => continue,
                    };
                    match hi.take() {
                        Some(h) => v.push(h << 4 | x),
                        None => hi = Some(x),
                    }
                }
                if let Some(h) = hi {
                    v.push(h << 4);
                }
                Tok::Obj(Obj::Str(v))
            }
            b'>' => {
                self.at += if d.get(self.at + 1) == Some(&b'>') { 2 } else { 1 };
                Tok::DictEnd
            }
            b'[' => {
                self.at += 1;
                let mut out = vec![];
                while depth < 40 {
                    let was = self.at;
                    match self.tok(depth + 1) {
                        Some(Tok::Obj(o)) => out.push(o),
                        Some(Tok::ArrEnd) | None => break,
                        Some(Tok::Op(_)) => {
                            // An array that was never closed: leave the operator to be read.
                            self.at = was;
                            break;
                        }
                        Some(Tok::DictEnd) => {}
                    }
                }
                Tok::Obj(Obj::Arr(out))
            }
            b']' => {
                self.at += 1;
                Tok::ArrEnd
            }
            b')' | b'{' | b'}' => {
                self.at += 1;
                return self.tok(depth);
            }
            _ => {
                let s = self.at;
                while d.get(self.at).is_some_and(|b| !white(*b) && !special(*b)) {
                    self.at += 1;
                }
                match &d[s..self.at] {
                    b"true" => Tok::Obj(Obj::Bool(true)),
                    b"false" => Tok::Obj(Obj::Bool(false)),
                    b"null" => Tok::Obj(Obj::Null),
                    w => Tok::Op(Opr::new(w)),
                }
            }
        })
    }
    fn number(&mut self) -> Obj {
        let d = self.d;
        let s = self.at;
        let mut neg = false;
        while let Some(b @ (b'+' | b'-')) = d.get(self.at) {
            neg |= *b == b'-';
            self.at += 1;
        }
        let mut int: i64 = 0;
        let mut frac = 0f64;
        let mut scale = 1f64;
        let mut real = false;
        while let Some(&b) = d.get(self.at) {
            match b {
                b'0'..=b'9' if real => {
                    scale /= 10.;
                    frac = frac * 10. + (b - b'0') as f64;
                }
                b'0'..=b'9' => int = int.saturating_mul(10).saturating_add((b - b'0') as i64),
                b'.' if !real => real = true,
                // `12-34` is read as 12 by other programs.
                b'-' if self.at > s => {}
                _ => break,
            }
            self.at += 1;
        }
        if self.at == s {
            self.at += 1;
        }
        if real {
            let v = int as f64 + frac * scale;
            Obj::Real(if neg { -v } else { v })
        } else {
            Obj::Int(if neg { -int } else { int })
        }
    }
    fn name(&mut self) -> Name {
        let d = self.d;
        let mut n = SmallVec::<[u8; 16]>::new();
        while let Some(&b) = d.get(self.at) {
            if white(b) || special(b) {
                break;
            }
            self.at += 1;
            let hex = |i: usize| d.get(i).and_then(|b| (*b as char).to_digit(16));
            if b == b'#'
                && let (Some(h), Some(l)) = (hex(self.at), hex(self.at + 1))
            {
                n.push((h * 16 + l) as u8);
                self.at += 2;
            } else {
                n.push(b);
            }
        }
        Name(n)
    }
    fn string(&mut self) -> Vec<u8> {
        let d = self.d;
        self.at += 1;
        let mut v = vec![];
        let mut depth = 1;
        while let Some(&b) = d.get(self.at) {
            self.at += 1;
            match b {
                b'(' => {
                    depth += 1;
                    v.push(b);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    v.push(b);
                }
                b'\\' => {
                    let Some(&c) = d.get(self.at) else { break };
                    self.at += 1;
                    match c {
                        b'n' => v.push(b'\n'),
                        b'r' => v.push(b'\r'),
                        b't' => v.push(b'\t'),
                        b'b' => v.push(8),
                        b'f' => v.push(12),
                        b'0'..=b'7' => {
                            let mut n = (c - b'0') as u32;
                            for _ in 0..2 {
                                match d.get(self.at) {
                                    Some(&c @ b'0'..=b'7') => {
                                        n = n * 8 + (c - b'0') as u32;
                                        self.at += 1;
                                    }
                                    _ => break,
                                }
                            }
                            v.push(n as u8);
                        }
                        b'\r' => {
                            if d.get(self.at) == Some(&b'\n') {
                                self.at += 1;
                            }
                        }
                        b'\n' => {}
                        c => v.push(c),
                    }
                }
                b'\r' => {
                    if d.get(self.at) == Some(&b'\n') {
                        self.at += 1;
                    }
                    v.push(b'\n');
                }
                b => v.push(b),
            }
        }
        v
    }

    /// Read the next instruction into `ins`; false at the end.
    pub fn next(&mut self, ins: &mut Ins) -> bool {
        ins.args.clear();
        ins.inline = None;
        self.skip();
        let start = self.at;
        loop {
            match self.tok(0) {
                None => return false,
                Some(Tok::Obj(o)) => {
                    // Broken streams can pile up operands without end.
                    if ins.args.len() < 512 {
                        ins.args.push(o);
                    }
                }
                Some(Tok::ArrEnd | Tok::DictEnd) => {}
                Some(Tok::Op(op)) => {
                    ins.op = op;
                    if op == op::BI {
                        self.inline(ins);
                    }
                    ins.span = start..self.at;
                    return true;
                }
            }
        }
    }
    fn inline(&mut self, ins: &mut Ins) {
        let mut d = Dict::new();
        loop {
            match self.tok(0) {
                Some(Tok::Obj(Obj::Name(k))) => {
                    if let Some(Tok::Obj(v)) = self.tok(0) {
                        d.set_name(long_key(&k), v);
                    }
                }
                Some(Tok::Op(o)) if o == op::ID => break,
                None => return,
                _ => {}
            }
        }
        if self.d.get(self.at).is_some_and(|b| white(*b)) {
            self.at += 1;
        }
        let s = self.at;
        // Raw data has a known length; otherwise look for the end marker.
        let plain = if d.has("Filter") { None } else { raw_len(&d) };
        let mut i = plain.map_or(s, |n| (s + n).min(self.d.len()));
        let end = loop {
            match self.d[i.min(self.d.len())..].windows(2).position(|w| w == b"EI") {
                None => break self.d.len(),
                Some(k) => {
                    let e = i + k;
                    let before = e == s || white(self.d[e - 1]) || plain.is_some();
                    let after = self.d.get(e + 2).is_none_or(|b| white(*b));
                    // What follows must read like instructions, not like image data.
                    let text = self.d[e + 2..self.d.len().min(e + 12)]
                        .iter()
                        .all(|b| white(*b) || (32..127).contains(b));
                    if before && after && text {
                        break e;
                    }
                    i = e + 2;
                }
            }
        };
        self.at = (end + 2).min(self.d.len());
        ins.args.push(Obj::Dict(d));
        ins.inline = Some(s..end);
    }
}

fn long_key(k: &Name) -> Name {
    match k.as_bytes() {
        b"BPC" => "BitsPerComponent",
        b"CS" => "ColorSpace",
        b"D" => "Decode",
        b"DP" => "DecodeParms",
        b"F" => "Filter",
        b"H" => "Height",
        b"IM" => "ImageMask",
        b"I" => "Interpolate",
        b"W" => "Width",
        _ => return k.clone(),
    }
    .into()
}

fn raw_len(d: &Dict) -> Option<usize> {
    let n = |k| d.get(k).and_then(Obj::as_i64).filter(|v| (0..100_000).contains(v)).map(|v| v as usize);
    let (w, h) = (n("Width")?, n("Height")?);
    let bpc = if d.get("ImageMask").and_then(Obj::as_bool) == Some(true) { 1 } else { n("BitsPerComponent")? };
    let comps = match d.get("ColorSpace") {
        None => 1,
        Some(Obj::Name(c)) => match c.as_bytes() {
            b"G" | b"DeviceGray" | b"CalGray" => 1,
            b"RGB" | b"DeviceRGB" | b"CalRGB" => 3,
            b"CMYK" | b"DeviceCMYK" => 4,
            _ => return None,
        },
        Some(Obj::Arr(_)) => 1,
        _ => return None,
    };
    Some((w * comps * bpc).div_ceil(8) * h)
}

/// Operators by name.
#[allow(missing_docs, non_upper_case_globals)]
pub mod op {
    use super::Opr;
    macro_rules! ops { ($($n:ident $s:literal)*) => { $(pub const $n: Opr = Opr::new($s);)* } }
    ops! {
        q b"q" Q b"Q" cm b"cm" w b"w" J b"J" j b"j" M b"M" d b"d" ri b"ri" i b"i" gs b"gs"
        m b"m" l b"l" c b"c" v b"v" y b"y" h b"h" re b"re"
        S b"S" s b"s" f b"f" F b"F" f_star b"f*" B b"B" B_star b"B*" b b"b" b_star b"b*" n b"n"
        W b"W" W_star b"W*"
        BT b"BT" ET b"ET" Tc b"Tc" Tw b"Tw" Tz b"Tz" TL b"TL" Tf b"Tf" Tr b"Tr" Ts b"Ts"
        Td b"Td" TD b"TD" Tm b"Tm" T_star b"T*" Tj b"Tj" TJ b"TJ" quote b"'" dquote b"\""
        CS b"CS" cs b"cs" SC b"SC" SCN b"SCN" sc b"sc" scn b"scn" G b"G" g b"g" RG b"RG" rg b"rg"
        K b"K" k b"k" sh b"sh" BI b"BI" ID b"ID" EI b"EI" Do b"Do"
        MP b"MP" DP b"DP" BMC b"BMC" BDC b"BDC" EMC b"EMC" BX b"BX" EX b"EX"
    }
}

/// A font as used on a page.
#[derive(Clone, Debug, Default)]
pub struct FontInfo {
    /// The name by which the instructions call it.
    pub key: Option<Name>,
    pub id: Option<Id>,
    /// Its own name, without the letters that mark a subset.
    pub name: String,
    pub embedded: bool,
    pub subset: bool,
    pub composite: bool,
    pub type3: bool,
    pub vertical: bool,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
    /// Height above and depth below the line, for a size of 1.
    pub ascent: f32,
    pub descent: f32,
    /// Width of a space for a size of 1.
    pub space: f32,
}

/// One letter as drawn.
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub run: u32,
    /// Counting the letters of the instruction from zero.
    pub nth: u32,
    pub code: u32,
    pub code_len: u8,
    /// Its text, as a range of `Scene::text`.
    pub text: (u32, u32),
    /// Origin in page space.
    pub p: Point,
    /// Width of the letter for a size of 1 (already squeezed), and the step to the next.
    pub w: f32,
    pub step: f32,
}

/// The letters drawn by one instruction.
#[derive(Clone, Debug)]
pub struct Run {
    pub stream: u16,
    pub span: Range<usize>,
    pub font: u16,
    /// Text state when the instruction ran.
    pub ts: TextState,
    /// Text matrix at the start, and the matrix to page space.
    pub tm: Affine,
    pub ctm: Affine,
    /// Letter space (size of 1) to page space, without the position.
    pub right: Vec2,
    pub up: Vec2,
    pub fill: [u8; 3],
    /// Where its color was set: the kind of color, and the color itself.
    pub ink: (Range<u32>, Range<u32>),
    pub alpha: f32,
    pub glyphs: Range<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextState {
    pub size: f64,
    pub char_gap: f64,
    pub word_gap: f64,
    /// Horizontal squeeze, 1 = none.
    pub wide: f64,
    pub lead: f64,
    pub rise: f64,
    pub mode: u8,
}

impl Default for TextState {
    fn default() -> Self {
        Self { size: 0., char_gap: 0., word_gap: 0., wide: 1., lead: 0., rise: 0., mode: 0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ItemKind {
    Image { id: Option<Id>, key: Option<Name>, w: u32, h: u32, mask: bool },
    Path { fill: bool, stroke: bool },
    Shade,
    Form { stream: u16, id: Option<Id>, key: Name },
}

/// A picture, shape or group drawn on the page.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: ItemKind,
    pub stream: u16,
    pub span: Range<usize>,
    pub ctm: Affine,
    /// What can be seen of it, in page space.
    pub bbox: Rect,
    pub fill: [u8; 3],
    pub line: [u8; 3],
    pub line_width: f64,
    /// The number of runs drawn before it, to know what lies on top.
    pub after_run: u32,
}

/// A straight, level or upright line, in page space (used to find tables).
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub a: Point,
    pub b: Point,
    pub width: f64,
}

/// Where instructions come from: the page itself, or a group drawn on it.
#[derive(Clone, Debug)]
pub struct Source {
    /// The group's object, `None` for the page.
    pub id: Option<Id>,
    /// The item (in `items`) through which the group was drawn.
    pub via: Option<u32>,
    pub parent: u16,
    pub matrix: Affine,
}

/// All that a page draws.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub text: String,
    pub glyphs: Vec<Glyph>,
    pub runs: Vec<Run>,
    pub fonts: Vec<FontInfo>,
    pub items: Vec<Item>,
    pub rules: Vec<Rule>,
    pub sources: Vec<Source>,
}

impl Scene {
    pub fn str(&self, g: &Glyph) -> &str {
        &self.text[g.text.0 as usize..g.text.0 as usize + g.text.1 as usize]
    }
    /// The corners of a letter's box: bottom left, bottom right, top right, top left.
    pub fn quad(&self, g: &Glyph) -> [Point; 4] {
        let r = &self.runs[g.run as usize];
        let f = &self.fonts[r.font as usize];
        let lo = g.p + r.up * f.descent as f64;
        let hi = g.p + r.up * f.ascent as f64;
        let w = r.right * g.w as f64;
        [lo, lo + w, hi + w, hi]
    }
}

pub struct Wanted {
    /// Pictures and shapes too, not only text.
    pub items: bool,
    /// Layers that are switched off.
    pub off: FxHashSet<ObjectIdentifier>,
}

#[derive(Clone)]
struct Ink {
    space: Option<std::rc::Rc<ColorSpace>>,
    rgb: [u8; 3],
    from: (Range<u32>, Range<u32>),
}

#[derive(Clone)]
struct State {
    ctm: Affine,
    clip: Rect,
    ts: TextState,
    font: usize,
    fill: Ink,
    line: Ink,
    line_width: f64,
    alpha: f32,
}

struct Mark {
    hides: bool,
    /// Text that stands for all that is drawn inside; taken by the first letter.
    actual: Option<Option<String>>,
}

struct LoadedFont<'a> {
    font: Option<Font<'a>>,
    info: FontInfo,
}

/// Reads the drawing instructions of a page.
pub fn read_page<'a>(page: &Page<'a>, fonts: &FontCache<'a>, st: &InterpreterSettings, want: &Wanted) -> Scene {
    let mut r = Reader {
        fonts_cache: fonts,
        st,
        want,
        out: Scene::default(),
        fonts: vec![],
        marks: vec![],
        steps: 0,
    };
    r.out.sources.push(Source { id: None, via: None, parent: 0, matrix: Affine::IDENTITY });
    r.fonts.push(LoadedFont { font: None, info: FontInfo { ascent: 0.75, descent: -0.25, space: 0.25, ..Default::default() } });
    let m = page.media_box();
    let state = State {
        ctm: Affine::IDENTITY,
        clip: Rect::new(m.x0, m.y0, m.x1, m.y1).inflate(2000., 2000.),
        ts: TextState::default(),
        font: 0,
        fill: Ink { space: None, rgb: [0; 3], from: (0..0, 0..0) },
        line: Ink { space: None, rgb: [0; 3], from: (0..0, 0..0) },
        line_width: 1.,
        alpha: 1.,
    };
    if let Some(d) = page.page_stream() {
        r.run(d, page.resources(), state, 0, 0);
    }
    r.out.fonts = r.fonts.into_iter().map(|f| f.info).collect();
    r.out
}

struct Reader<'a, 'c> {
    fonts_cache: &'c FontCache<'a>,
    st: &'c InterpreterSettings,
    want: &'c Wanted,
    out: Scene,
    fonts: Vec<LoadedFont<'a>>,
    marks: Vec<Mark>,
    steps: usize,
}

fn short(r: &Range<usize>) -> Range<u32> {
    r.start as u32..r.end as u32
}

fn level(m: &Affine) -> f64 {
    m.determinant().abs().sqrt()
}

impl<'a> Reader<'a, '_> {
    fn hidden(&self) -> bool {
        self.marks.iter().any(|m| m.hides)
    }

    fn layer_off(&self, d: &HDict<'_>) -> bool {
        if self.want.off.is_empty() {
            return false;
        }
        let off = |d: &HDict<'_>| d.obj_id().is_some_and(|i| self.want.off.contains(&i));
        if off(d) {
            return true;
        }
        // A group of layers shows when any of them does.
        let one = d.get::<HDict<'_>>(b"OCGs".as_slice());
        if let Some(o) = one {
            return off(&o);
        }
        match d.get::<hayro_syntax::object::Array<'_>>(b"OCGs".as_slice()) {
            Some(a) => {
                let v: Vec<bool> = a.iter::<HDict<'_>>().map(|d| off(&d)).collect();
                !v.is_empty() && v.iter().all(|o| *o)
            }
            None => false,
        }
    }

    fn load_font(&mut self, res: &Resources<'a>, key: &Name) -> usize {
        let hname = HName::new_unescaped(key.as_bytes());
        let id = res.fonts.get_ref(&hname).map(|r| Id::from(ObjectIdentifier::from(r)));
        if let Some(i) = self.fonts.iter().position(|f| f.info.key.as_ref() == Some(key) && f.info.id == id && id.is_some()) {
            return i;
        }
        let Some(d) = res.get_font(&hname) else { return 0 };
        let font = self.fonts_cache.font(&d, &self.st.font_resolver, &self.st.cmap_resolver);
        let info = describe(&d, font.as_ref(), key, id);
        self.fonts.push(LoadedFont { font, info });
        self.fonts.len() - 1
    }

    fn ink(&self, space: &Option<std::rc::Rc<ColorSpace>>, args: &[Obj]) -> [u8; 3] {
        let v: SmallVec<[f32; 4]> = args.iter().filter_map(|a| a.as_f64().map(|v| v as f32)).collect();
        match space {
            Some(cs) if v.len() == cs.num_components() as usize => {
                let c = cs.to_rgba(&v, 1.).to_rgba8();
                [c[0], c[1], c[2]]
            }
            _ => device_rgb(&v),
        }
    }

    #[allow(clippy::too_many_lines)]
    fn run(&mut self, data: &[u8], res: &Resources<'a>, start: State, stream: u16, depth: u32) {
        let mut lx = Lexer::new(data);
        let mut ins = Ins::default();
        let mut st = start.clone();
        let mut stack: Vec<State> = vec![];
        let (mut tm, mut tlm) = (Affine::IDENTITY, Affine::IDENTITY);
        let mut path = BezPath::new();
        let mut path_from = 0;
        let mut clip_next = false;
        let marks_before = self.marks.len();
        let quick = !self.want.items;
        while lx.next(&mut ins) {
            self.steps += 1;
            if self.steps > 20_000_000 {
                break;
            }
            let o = ins.op;
            match o {
                op::q => {
                    if stack.len() < 512 {
                        stack.push(st.clone());
                    }
                }
                op::Q => {
                    if let Some(s) = stack.pop() {
                        st = s;
                    }
                }
                op::cm => st.ctm *= Affine::new(ins.nums::<6>()),
                op::w => st.line_width = ins.num(0),
                op::gs => {
                    if let Some(d) = ins.name(0).and_then(|n| res.get_ext_g_state(&HName::new_unescaped(n.as_bytes()))) {
                        if let Some(w) = d.get::<f64>(b"LW".as_slice()) {
                            st.line_width = w;
                        }
                        if let Some(a) = d.get::<f32>(b"ca".as_slice()) {
                            st.alpha = a;
                        }
                    }
                }
                // ---- text ----
                op::BT => {
                    tm = Affine::IDENTITY;
                    tlm = tm;
                }
                op::Tc => st.ts.char_gap = ins.num(0),
                op::Tw => st.ts.word_gap = ins.num(0),
                op::Tz => st.ts.wide = ins.num(0) / 100.,
                op::TL => st.ts.lead = ins.num(0),
                op::Tr => st.ts.mode = ins.num(0) as u8,
                op::Ts => st.ts.rise = ins.num(0),
                op::Tf => {
                    if let Some(n) = ins.name(0) {
                        st.font = self.load_font(res, n);
                    }
                    st.ts.size = ins.num(1);
                }
                op::Td | op::TD => {
                    let [x, y] = ins.nums::<2>();
                    if o == op::TD {
                        st.ts.lead = -y;
                    }
                    tlm *= Affine::translate((x, y));
                    tm = tlm;
                }
                op::Tm => {
                    tlm = Affine::new(ins.nums::<6>());
                    tm = tlm;
                }
                op::T_star => {
                    tlm *= Affine::translate((0., -st.ts.lead));
                    tm = tlm;
                }
                op::Tj | op::TJ => self.show(&ins, &mut tm, &st, stream),
                op::quote | op::dquote => {
                    if o == op::dquote {
                        st.ts.word_gap = ins.num(0);
                        st.ts.char_gap = ins.num(1);
                        ins.args.drain(..2.min(ins.args.len()));
                    }
                    tlm *= Affine::translate((0., -st.ts.lead));
                    tm = tlm;
                    self.show(&ins, &mut tm, &st, stream);
                }
                // ---- colors ----
                op::g | op::rg | op::k => st.fill = Ink { space: None, rgb: self.ink(&None, &ins.args), from: (0..0, short(&ins.span)) },
                op::G | op::RG | op::K => st.line = Ink { space: None, rgb: self.ink(&None, &ins.args), from: (0..0, short(&ins.span)) },
                op::cs | op::CS => {
                    let space = ins.name(0).and_then(|n| {
                        let h = HName::new_unescaped(n.as_bytes());
                        let obj = res.get_color_space(&h).unwrap_or(HObject::Name(h));
                        ColorSpace::from_object(obj).map(std::rc::Rc::new)
                    });
                    let ink = Ink { space, rgb: [0; 3], from: (short(&ins.span), 0..0) };
                    if o == op::cs { st.fill = ink } else { st.line = ink }
                }
                op::sc | op::scn => {
                    st.fill.rgb = self.ink(&st.fill.space, &ins.args);
                    st.fill.from.1 = short(&ins.span);
                }
                op::SC | op::SCN => {
                    st.line.rgb = self.ink(&st.line.space, &ins.args);
                    st.line.from.1 = short(&ins.span);
                }
                // ---- shapes ----
                op::m | op::l | op::c | op::v | op::y | op::h | op::re => {
                    if path.elements().is_empty() {
                        path_from = ins.span.start;
                    }
                    add_to_path(&mut path, o, &ins);
                }
                op::W | op::W_star => clip_next = true,
                op::S | op::s | op::f | op::F | op::f_star | op::B | op::B_star | op::b | op::b_star | op::n => {
                    if matches!(o, op::s | op::b | op::b_star) && !path.elements().is_empty() {
                        path.close_path();
                    }
                    let fill = matches!(o, op::f | op::F | op::f_star | op::B | op::B_star | op::b | op::b_star);
                    let stroke = matches!(o, op::S | op::s | op::B | op::B_star | op::b | op::b_star);
                    if !path.elements().is_empty() {
                        let p = st.ctm * std::mem::take(&mut path);
                        let bb = p.bounding_box();
                        if (fill || stroke) && !self.hidden() {
                            let wide = if stroke { st.line_width.max(0.1) * level(&st.ctm) } else { 0. };
                            // Also when only the words are wanted: the lines of a table part its cells.
                            self.rules_in(&p, fill, stroke, wide);
                            let seen = bb.inflate(wide / 2., wide / 2.).intersect(st.clip);
                            if !quick && seen.width() >= 0. && seen.height() >= 0. {
                                self.out.items.push(Item {
                                    kind: ItemKind::Path { fill, stroke },
                                    stream,
                                    span: path_from..ins.span.end,
                                    ctm: st.ctm,
                                    bbox: seen,
                                    fill: st.fill.rgb,
                                    line: st.line.rgb,
                                    line_width: wide,
                                    after_run: self.out.runs.len() as u32,
                                });
                            }
                        }
                        if clip_next {
                            st.clip = cut(st.clip, bb);
                        }
                    }
                    clip_next = false;
                }
                op::sh => {
                    if !quick && !self.hidden() {
                        self.push_item(ItemKind::Shade, stream, &ins, &st, st.clip);
                    }
                }
                op::BI => {
                    if !quick && !self.hidden() {
                        let d = ins.args.first().and_then(Obj::as_dict).cloned().unwrap_or_default();
                        let n = |k: &str| d.get(k).and_then(Obj::as_i64).unwrap_or(1).max(1) as u32;
                        let mask = d.get("ImageMask").and_then(Obj::as_bool).unwrap_or(false);
                        let kind = ItemKind::Image { id: None, key: None, w: n("Width"), h: n("Height"), mask };
                        let bb = st.ctm.transform_rect_bbox(Rect::new(0., 0., 1., 1.)).intersect(st.clip);
                        self.push_item(kind, stream, &ins, &st, bb);
                    }
                }
                op::Do => {
                    let Some(key) = ins.name(0) else { continue };
                    let h = HName::new_unescaped(key.as_bytes());
                    let id = res.x_objects.get_ref(&h).map(|r| Id::from(ObjectIdentifier::from(r)));
                    let Some(x) = res.get_x_object(&h) else { continue };
                    if self.hidden()
                        || x.dict().get::<HDict<'_>>(b"OC".as_slice()).is_some_and(|d| self.layer_off(&d))
                    {
                        continue;
                    }
                    let sub = x.dict().get::<HName<'_>>(b"Subtype".as_slice());
                    if sub.as_ref().is_some_and(|s| s.as_ref() == b"Image".as_slice()) {
                        if quick {
                            continue;
                        }
                        let n = |k: &[u8]| x.dict().get::<u32>(k).unwrap_or(1);
                        let mask = x.dict().get::<bool>(b"ImageMask".as_slice()).unwrap_or(false);
                        let kind = ItemKind::Image { id, key: Some(key.clone()), w: n(b"Width"), h: n(b"Height"), mask };
                        let bb = st.ctm.transform_rect_bbox(Rect::new(0., 0., 1., 1.)).intersect(st.clip);
                        self.push_item(kind, stream, &ins, &st, bb);
                    } else {
                        self.form(&x, res, id, key.clone(), &ins, &st, stream, depth);
                    }
                }
                op::BMC => self.marks.push(Mark { hides: false, actual: None }),
                op::BDC => {
                    let tag = ins.name(0).cloned();
                    let mut m = Mark { hides: false, actual: None };
                    match ins.args.get(1) {
                        Some(Obj::Name(p)) => {
                            let h = HName::new_unescaped(p.as_bytes());
                            if let Some(d) = res.properties.get::<HDict<'_>>(&h) {
                                if tag.as_ref().is_some_and(|t| t == "OC") {
                                    m.hides = self.layer_off(&d);
                                }
                                if let Some(s) = d.get::<hayro_syntax::object::String<'_>>(b"ActualText".as_slice()) {
                                    m.actual = Some(Some(decode_text(s.as_bytes())));
                                }
                            }
                        }
                        Some(Obj::Dict(d)) => {
                            if let Some(s) = d.get("ActualText").and_then(Obj::as_str) {
                                m.actual = Some(Some(decode_text(s)));
                            }
                        }
                        _ => {}
                    }
                    self.marks.push(m);
                }
                op::EMC => {
                    if self.marks.len() > marks_before {
                        self.marks.pop();
                    }
                }
                _ => {}
            }
        }
        self.marks.truncate(marks_before);
    }

    fn push_item(&mut self, kind: ItemKind, stream: u16, ins: &Ins, st: &State, bbox: Rect) {
        self.out.items.push(Item {
            kind,
            stream,
            span: ins.span.clone(),
            ctm: st.ctm,
            bbox: if bbox.width() < 0. || bbox.height() < 0. { Rect::ZERO } else { bbox },
            fill: st.fill.rgb,
            line: st.line.rgb,
            line_width: st.line_width,
            after_run: self.out.runs.len() as u32,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn form(
        &mut self,
        x: &HStream<'a>,
        res: &Resources<'a>,
        id: Option<Id>,
        key: Name,
        ins: &Ins,
        st: &State,
        stream: u16,
        depth: u32,
    ) {
        if depth > 20 || self.out.sources.len() > 60_000 {
            return;
        }
        let Ok(data) = x.decoded() else { return };
        let m = Affine::new(x.dict().get::<[f64; 6]>(b"Matrix".as_slice()).unwrap_or([1., 0., 0., 1., 0., 0.]));
        let mut s = st.clone();
        s.ctm *= m;
        // Colors from outside were set in other instructions.
        s.fill.from = (0..0, 0..0);
        s.line.from = (0..0, 0..0);
        if let Some(b) = x.dict().get::<[f64; 4]>(b"BBox".as_slice()) {
            s.clip = cut(s.clip, s.ctm.transform_rect_bbox(Rect::new(b[0], b[1], b[2], b[3]).abs()));
        }
        let n = self.out.sources.len() as u16;
        // Groups are always noted: whoever changes a letter in one must know where it is called.
        let bb = s.clip;
        self.push_item(ItemKind::Form { stream: n, id, key }, stream, ins, st, bb);
        let via = Some(self.out.items.len() as u32 - 1);
        self.out.sources.push(Source { id, via, parent: stream, matrix: st.ctm * m });
        let own = x.dict().get::<HDict<'_>>(b"Resources".as_slice()).map(Resources::new);
        self.run(&data, own.as_ref().unwrap_or(res), s, n, depth + 1);
    }

    fn show(&mut self, ins: &Ins, tm: &mut Affine, st: &State, stream: u16) {
        let one;
        let parts: &[Obj] = match ins.args.last() {
            Some(Obj::Arr(a)) => a,
            Some(s @ Obj::Str(_)) => {
                one = [s.clone()];
                &one
            }
            _ => return,
        };
        let Some(lf) = self.fonts.get(st.font) else { return };
        let ts = st.ts;
        let base = Affine::new([ts.size * ts.wide, 0., 0., ts.size, 0., ts.rise]);
        let m0 = st.ctm * *tm;
        let lin = |m: Affine, x: f64, y: f64| {
            let c = m.as_coeffs();
            Vec2::new(c[0] * x + c[2] * y, c[1] * x + c[3] * y)
        };
        let right = lin(m0, ts.size * ts.wide, 0.);
        let up = lin(m0, 0., ts.size);
        let first = self.out.glyphs.len() as u32;
        let run = self.out.runs.len() as u32;
        let start_tm = *tm;
        let hidden = self.marks.iter().any(|m| m.hides);
        let level = !lf.info.vertical;
        let mut nth = 0;
        let squeeze = if ts.size * ts.wide != 0. { 1. / (ts.size * ts.wide) } else { 0. };
        for p in parts {
            match p {
                Obj::Str(s) => {
                    let mut i = 0;
                    while i < s.len() {
                        let (code, w, disp, uni) = match &lf.font {
                            Some(f) => {
                                let c = f.read_code(s, i);
                                let adv = f.code_advance(c) / 1000.;
                                (c, adv, f.origin_displacement(c) / 1000., f.unicode(c))
                            }
                            None => (CharCode { value: s[i] as u32, len: 1 }, Vec2::new(0.5, 0.), Vec2::ZERO, None),
                        };
                        i += code.len.max(1) as usize;
                        let mut gap = ts.char_gap;
                        if code.len == 1 && code.value == 32 {
                            gap += ts.word_gap;
                        }
                        let (tx, ty) = if level {
                            ((w.x * ts.size + gap) * ts.wide, 0.)
                        } else {
                            (0., w.y * ts.size + gap)
                        };
                        if !hidden {
                            let at = self.out.text.len();
                            put_text(&mut self.out.text, uni, code.value, &mut self.marks);
                            let len = (self.out.text.len() - at) as u32;
                            let o = st.ctm * *tm * base * Point::new(disp.x, disp.y);
                            self.out.glyphs.push(Glyph {
                                run,
                                nth,
                                code: code.value,
                                code_len: code.len,
                                text: (at as u32, len),
                                p: o,
                                w: if level { w.x as f32 } else { 1. },
                                step: if level { (tx * squeeze) as f32 } else if ts.size != 0. { (ty / ts.size) as f32 } else { 1. },
                            });
                        }
                        nth += 1;
                        *tm *= Affine::translate((tx, ty));
                    }
                }
                o => {
                    let v = -o.as_f64().unwrap_or(0.) / 1000. * ts.size;
                    *tm *= Affine::translate(if level { (v * ts.wide, 0.) } else { (0., v) });
                }
            }
        }
        if !hidden && self.out.glyphs.len() as u32 > first {
            self.out.runs.push(Run {
                stream,
                span: ins.span.clone(),
                font: st.font as u16,
                ts,
                tm: start_tm,
                ctm: st.ctm,
                right,
                up,
                fill: if ts.mode % 4 == 1 { st.line.rgb } else { st.fill.rgb },
                ink: if ts.mode % 4 == 1 { st.line.from.clone() } else { st.fill.from.clone() },
                alpha: st.alpha,
                glyphs: first..self.out.glyphs.len() as u32,
            });
        }
    }

    /// Remember straight lines and thin boxes, which make up the frames of tables.
    fn rules_in(&mut self, p: &BezPath, fill: bool, stroke: bool, wide: f64) {
        if self.out.rules.len() > 20_000 {
            return;
        }
        let flat = |a: Point, b: Point| (a.x - b.x).abs() < 0.3 || (a.y - b.y).abs() < 0.3;
        let bb = p.bounding_box();
        if fill && !stroke {
            let (w, h) = (bb.width(), bb.height());
            if w.min(h) < 2.5 && w.max(h) > 4. {
                let c = bb.center();
                let (a, b) = if w > h {
                    (Point::new(bb.x0, c.y), Point::new(bb.x1, c.y))
                } else {
                    (Point::new(c.x, bb.y0), Point::new(c.x, bb.y1))
                };
                self.out.rules.push(Rule { a, b, width: w.min(h) });
            }
        }
        if stroke {
            for s in p.segments().take(2000) {
                if let kurbo::PathSeg::Line(l) = s
                    && flat(l.p0, l.p1)
                    && l.p0.distance(l.p1) > 4.
                {
                    self.out.rules.push(Rule { a: l.p0, b: l.p1, width: wide });
                }
            }
        }
    }
}

fn cut(a: Rect, b: Rect) -> Rect {
    let r = a.intersect(b);
    if r.x1 < r.x0 || r.y1 < r.y0 { Rect::new(r.x0, r.y0, r.x0, r.y0) } else { r }
}

fn put_text(out: &mut String, uni: Option<BfString>, code: u32, marks: &mut [Mark]) {
    if let Some(m) = marks.iter_mut().rev().find(|m| m.actual.is_some()) {
        if let Some(Some(t)) = m.actual.as_mut().map(Option::take) {
            out.push_str(&t);
        }
        return;
    }
    let mut add = |c: char| match c {
        '\u{fb00}' => out.push_str("ff"),
        '\u{fb01}' => out.push_str("fi"),
        '\u{fb02}' => out.push_str("fl"),
        '\u{fb03}' => out.push_str("ffi"),
        '\u{fb04}' => out.push_str("ffl"),
        '\u{fb05}' | '\u{fb06}' => out.push_str("st"),
        '\u{a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' | '\t' => out.push(' '),
        '\0'..='\u{1f}' => {}
        c => match crate::script::plain_arabic(c) {
            Some(s) => out.push_str(s),
            None => out.push(c),
        },
    };
    match uni {
        Some(BfString::Char(c)) => add(c),
        Some(BfString::String(s)) => s.chars().for_each(add),
        None => match char::from_u32(code) {
            Some(' ') => out.push(' '),
            _ => out.push('\u{fffd}'),
        },
    }
}

fn add_to_path(p: &mut BezPath, o: Opr, ins: &Ins) {
    let pt = |i: usize| Point::new(ins.num(i), ins.num(i + 1));
    let started = !p.elements().is_empty();
    match o {
        op::m => p.move_to(pt(0)),
        op::re => {
            let [x, y, w, h] = ins.nums::<4>();
            p.move_to((x, y));
            p.line_to((x + w, y));
            p.line_to((x + w, y + h));
            p.line_to((x, y + h));
            p.close_path();
        }
        _ if !started => {
            // A path that begins without a starting point.
            if o != op::h {
                p.move_to(pt(ins.args.len().saturating_sub(2)));
            }
        }
        op::l => p.line_to(pt(0)),
        op::c => p.curve_to(pt(0), pt(2), pt(4)),
        op::v => {
            let c = p.current_position().unwrap_or_default();
            p.curve_to(c, pt(0), pt(2));
        }
        op::y => p.curve_to(pt(0), pt(2), pt(2)),
        op::h => p.close_path(),
        _ => {}
    }
}

/// Plain gray, RGB or CMYK to screen colors.
pub fn device_rgb(v: &[f32]) -> [u8; 3] {
    let b = |f: f32| (f.clamp(0., 1.) * 255.).round() as u8;
    match v {
        [g] => [b(*g); 3],
        [r, g, bl] => [b(*r), b(*g), b(*bl)],
        [c, m, y, k] => [b((1. - c) * (1. - k)), b((1. - m) * (1. - k)), b((1. - y) * (1. - k))],
        _ => [0; 3],
    }
}

fn describe<'a>(d: &HDict<'a>, font: Option<&Font<'a>>, key: &Name, id: Option<Id>) -> FontInfo {
    let full = d.get::<HName<'_>>(b"BaseFont".as_slice()).map(|n| Name::new(n.as_ref() as &[u8]).text()).unwrap_or_default();
    let (subset, name) = match full.split_once('+') {
        Some((p, r)) if p.len() == 6 => (true, r.to_string()),
        _ => (false, full),
    };
    let deep = d
        .get::<hayro_syntax::object::Array<'_>>(b"DescendantFonts".as_slice())
        .and_then(|a| a.iter::<HDict<'_>>().next());
    let desc = deep.as_ref().unwrap_or(d).get::<HDict<'_>>(b"FontDescriptor".as_slice()).unwrap_or_default();
    let embedded = [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"].iter().any(|k| desc.contains_key(*k));
    let flags = desc.get::<u32>(b"Flags".as_slice()).unwrap_or(0);
    let low = name.to_lowercase();
    let n = |k: &[u8]| desc.get::<f32>(k).map(|v| v / 1000.);
    let mut ascent = n(b"Ascent").unwrap_or(0.);
    let mut descent = n(b"Descent").unwrap_or(0.);
    if let Some([_, y0, _, y1]) = desc.get::<[f32; 4]>(b"FontBBox".as_slice()) {
        if ascent <= 0. {
            ascent = y1 / 1000.;
        }
        if descent == 0. {
            descent = y0 / 1000.;
        }
    }
    let type3 = font.is_some_and(Font::is_type3);
    // Some files give no heights, or silly ones.
    if descent > 0. {
        descent = -descent;
    }
    if !(0.3..=1.3).contains(&ascent) {
        ascent = 0.8;
    }
    if !(-0.6..=0.).contains(&descent) || descent == 0. {
        descent = -0.2;
    }
    let space = font
        .map(|f| {
            let c = if f.is_composite() { CharCode { value: 3, len: 2 } } else { CharCode { value: 32, len: 1 } };
            (f.code_advance(c).x / 1000.) as f32
        })
        .filter(|w| (0.1..=0.8).contains(w))
        .unwrap_or(0.26);
    FontInfo {
        key: Some(key.clone()),
        id,
        embedded,
        subset,
        composite: font.is_some_and(Font::is_composite),
        type3,
        vertical: font.is_some_and(|f| !f.is_horizontal()),
        bold: low.contains("bold") || low.contains("black") || low.contains("heavy") || flags & 1 << 18 != 0
            || desc.get::<f32>(b"FontWeight".as_slice()).is_some_and(|w| w >= 600.),
        italic: low.contains("italic") || low.contains("oblique") || flags & 1 << 6 != 0,
        serif: flags & 2 != 0,
        mono: flags & 1 != 0 || low.contains("courier") || low.contains("mono"),
        ascent,
        descent,
        space,
        name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn all(s: &[u8]) -> Vec<(String, Vec<Obj>)> {
        let mut l = Lexer::new(s);
        let mut i = Ins::default();
        let mut v = vec![];
        while l.next(&mut i) {
            v.push((String::from_utf8_lossy(i.op.as_bytes()).into_owned(), i.args.clone()));
        }
        v
    }
    #[test]
    fn instructions() {
        let v = all(b"q 1 0 0 -1.5 .5 -.25 cm%x\n/F#31 12 Tf[(a\\(b\\051)-20<4142>]TJ T* f* Q");
        let ops: Vec<&str> = v.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(ops, ["q", "cm", "Tf", "TJ", "T*", "f*", "Q"]);
        assert_eq!(v[1].1[3], Obj::Real(-1.5));
        assert_eq!(v[1].1[5], Obj::Real(-0.25));
        assert_eq!(v[2].1[0], name("F1"));
        assert_eq!(v[3].1[0], Obj::Arr(vec![Obj::Str(b"a(b)".to_vec()), Obj::Int(-20), Obj::Str(b"AB".to_vec())]));
    }
    #[test]
    fn inline_image() {
        let mut d = b"q BI /W 2 /H 2 /BPC 8 /CS /G ID ".to_vec();
        d.extend([1, b'E', b'I', 32]);
        d.extend(b"\nEI Q");
        let v = all(&d);
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["q", "BI", "Q"]);
    }
}
