//! Text with headings, lists, tables and pictures, laid out on pages.

use crate::annots::{Annot, Kind};
use crate::doc::Doc;
use crate::draw::{Pen, Rgb};
pub use crate::fonts::Align;
use crate::fonts::{Font, Row, shape_line, shape_piece};
use crate::obj::*;
use crate::outline::{self, Dest, Outline, Target, View};
use kurbo::{Affine, Rect};
use rustc_hash::FxHashMap;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub size: f64,
    pub color: Rgb,
    pub under: bool,
    pub strike: bool,
    pub back: Option<Rgb>,
    pub link: Option<String>,
    /// Raised or lowered, in parts of the size.
    pub rise: f64,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            family: "Helvetica".into(), bold: false, italic: false, size: 11., color: [0.; 3], under: false, strike: false, back: None,
            link: None, rise: 0.,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub look: Look,
}
impl Span {
    pub fn new(text: impl Into<String>, look: &Look) -> Self {
        Self { text: text.into(), look: look.clone() }
    }
}

/// A place in the line to which a tab jumps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tab {
    /// From the margin at which the lines begin.
    pub at: f64,
    /// Words after it begin there, end there, or stand around it.
    pub align: Align,
    /// What fills the gap, such as dots.
    pub fill: Option<char>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Para {
    pub spans: Vec<Span>,
    pub align: Align,
    pub before: f64,
    pub after: f64,
    /// Indents: at the side where lines begin, where they end, and of the first line.
    pub left: f64,
    pub right: f64,
    pub first: f64,
    /// A bullet or number in front.
    pub mark: Option<Span>,
    /// Distance of lines, in parts of the size.
    pub lead: f64,
    /// Stays on one page with what follows.
    pub keep: bool,
    pub back: Option<Rgb>,
    /// A line along the side.
    pub bar: Option<Rgb>,
    /// 1 to 6 for headings.
    pub head: u8,
    pub anchor: Option<String>,
    pub rtl: Option<bool>,
    /// `align` names the sides of the paper. Otherwise left is where the lines begin, so for
    /// writing from right to left it is the right side.
    pub sides: bool,
    /// Where tabs go. Without any, and after the last one, there is one every half inch.
    pub tabs: Vec<Tab>,
}
impl Default for Para {
    fn default() -> Self {
        Self {
            spans: vec![], align: Align::Left, before: 0., after: 6., left: 0., right: 0., first: 0., mark: None, lead: 1.35, keep: false,
            back: None, bar: None, head: 0, anchor: None, rtl: None, sides: false, tabs: vec![],
        }
    }
}
impl Para {
    /// The alignment seen from where the lines begin. `rtl` tells how the lines run, and `table`
    /// whether they stand in a table that begins at the right.
    fn from_start(&self, rtl: bool, table: bool) -> Align {
        // Numbers alone have no direction; in such a table they begin at the right like the rest.
        let turn = if self.sides { rtl } else { table && !rtl && self.rtl.is_none() && !self.text().chars().any(char::is_alphabetic) };
        match self.align {
            Align::Left if turn => Align::Right,
            Align::Right if turn => Align::Left,
            a => a,
        }
    }
    pub fn plain(text: impl Into<String>, look: &Look) -> Self {
        Self { spans: vec![Span::new(text, look)], ..Self::default() }
    }
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
    /// How wide a tab is that begins at `x` from the margin, and what fills it. `next` is the
    /// width of the words behind it, and `end` where the line ends.
    fn jump(&self, x: f64, next: f64, end: f64) -> (f64, char) {
        // The first line of a hanging paragraph goes on where the others begin.
        let hang = (self.first < 0.).then_some(Tab { at: self.left, align: Align::Left, fill: None });
        let stop = self.tabs.iter().copied().chain(hang).filter(|t| t.at > x + 0.5).min_by(|a, b| a.at.total_cmp(&b.at));
        let t = stop.unwrap_or(Tab { at: ((x + 1.) / 36.).floor() * 36. + 36., align: Align::Left, fill: None });
        let back = match t.align {
            Align::Right => next,
            Align::Center => next / 2.,
            _ => 0.,
        };
        ((t.at.min(end) - x - back).max(3.), t.fill.unwrap_or(' '))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub paras: Vec<Para>,
    /// Columns it covers.
    pub span: usize,
    pub back: Option<Rgb>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub rows: Vec<Vec<Cell>>,
    /// Wanted widths in points; 0 to choose by what is inside.
    pub widths: Vec<f64>,
    pub line: Option<Rgb>,
    pub pad: f64,
    /// Rows at the top that are repeated on every page.
    pub head: usize,
    pub left: f64,
    /// As wide as the page.
    pub full: bool,
    pub after: f64,
    /// The first column stands at the right. Without a word about it, the text decides.
    pub rtl: Option<bool>,
}
impl Default for Table {
    fn default() -> Self {
        Self { rows: vec![], widths: vec![], line: Some([0.7; 3]), pad: 4., head: 0, left: 0., full: false, after: 8., rtl: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Para(Para),
    Table(Table),
    Picture { data: Arc<Vec<u8>>, w: Option<f64>, h: Option<f64>, align: Align },
    Rule,
    /// Go on at the top of a new page.
    Break,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Paper {
    pub w: f64,
    pub h: f64,
    /// Left, top, right, bottom.
    pub margin: [f64; 4],
}
impl Default for Paper {
    fn default() -> Self {
        Self { w: 595.28, h: 841.89, margin: [62., 62., 62., 62.] }
    }
}

// ---- What stands on every page -----------------------------------------------------------

/// Signs for what differs from page to page: its number, the number in small and in large
/// Roman letters, and how many pages there are. Unicode keeps them free of any meaning.
pub const PAGE: char = '\u{fdd0}';
pub const ROMAN: char = '\u{fdd1}';
pub const LARGE_ROMAN: char = '\u{fdd2}';
pub const PAGES: char = '\u{fdd3}';

/// A header or a footer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strip {
    pub blocks: Vec<Block>,
    /// From the edge of the paper to the words.
    pub gap: f64,
    /// Pictures with a place of their own on the paper, seen from its top left corner.
    pub fixed: Vec<(Arc<Vec<u8>>, Rect)>,
}
impl Strip {
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty() && self.fixed.is_empty()
    }
    fn has(&self, c: char) -> bool {
        let para = |p: &Para| p.spans.iter().any(|s| s.text.contains(c));
        self.blocks.iter().any(|b| match b {
            Block::Para(p) => para(p),
            Block::Table(t) => t.rows.iter().flatten().flat_map(|c| &c.paras).any(para),
            _ => false,
        })
    }
}
/// Headers and footers, each pair for above and below the text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strips {
    pub all: [Strip; 2],
    /// For pages with an even number, where they differ.
    pub even: Option<[Strip; 2]>,
    /// For the first page, where it differs.
    pub first: Option<[Strip; 2]>,
    /// The number of the first page, if it does not follow from the pages before.
    pub start: Option<usize>,
}
impl Strips {
    pub fn is_empty(&self) -> bool {
        self.first.is_none() && self.even.is_none() && self.all.iter().all(Strip::is_empty)
    }
    /// The pair for a page: its place among those of the section, and its number.
    fn of(&self, place: usize, number: usize) -> &[Strip; 2] {
        match (&self.first, &self.even) {
            (Some(f), _) if place == 0 => f,
            (_, Some(e)) if number.is_multiple_of(2) => e,
            _ => &self.all,
        }
    }
}

/// Pages of one size with the same headers and footers.
#[derive(Clone, Debug, Default)]
pub struct Section {
    pub paper: Paper,
    pub strips: Strips,
    pub blocks: Vec<Block>,
}

/// A number as letters or Roman numerals, by the names Word files use.
pub(crate) fn count_as(n: usize, kind: &str) -> String {
    match kind {
        "lowerLetter" | "upperLetter" => {
            let mut s = String::new();
            let mut k = n;
            while k > 0 {
                s.insert(0, (b'a' + ((k - 1) % 26) as u8) as char);
                k = (k - 1) / 26;
            }
            if kind == "upperLetter" { s.to_uppercase() } else { s }
        }
        "lowerRoman" | "upperRoman" => {
            let mut s = String::new();
            let mut k = n;
            for (v, t) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
                while k >= v {
                    s += t;
                    k -= v;
                }
            }
            if kind == "upperRoman" { s.to_uppercase() } else { s }
        }
        _ => n.to_string(),
    }
}

/// The blocks with the numbers of one page in them.
fn numbered(v: &[Block], page: usize, pages: usize) -> Vec<Block> {
    let para = |p: &mut Para| {
        for s in &mut p.spans {
            if s.text.contains([PAGE, ROMAN, LARGE_ROMAN, PAGES]) {
                s.text = s.text.chars().fold(String::new(), |mut o, c| {
                    match c {
                        PAGE => o += &page.to_string(),
                        ROMAN => o += &count_as(page, "lowerRoman"),
                        LARGE_ROMAN => o += &count_as(page, "upperRoman"),
                        PAGES => o += &pages.to_string(),
                        c => o.push(c),
                    }
                    o
                });
            }
        }
    };
    let mut v = v.to_vec();
    v.retain(|b| !matches!(b, Block::Break));
    for b in &mut v {
        match b {
            Block::Para(p) => para(p),
            Block::Table(t) => t.rows.iter_mut().flatten().flat_map(|c| &mut c.paras).for_each(para),
            _ => {}
        }
    }
    v
}

/// Fonts that were looked up already.
#[derive(Default)]
struct Fonts(FxHashMap<(String, bool, bool), Font>);
impl Fonts {
    fn get(&mut self, l: &Look) -> Font {
        self.0.entry((l.family.clone(), l.bold, l.italic)).or_insert_with(|| Font::pick(&l.family, l.bold, l.italic)).clone()
    }
}

struct Part {
    row: Row,
    look: usize,
    /// From the start of the line.
    x: f64,
    w: f64,
    spaces: usize,
    /// A tab, and what fills it.
    tab: Option<char>,
}
struct Line {
    parts: Vec<Part>,
    width: f64,
    up: f64,
    down: f64,
    height: f64,
    last: bool,
}
/// A paragraph broken into lines.
struct Laid {
    text: String,
    looks: Vec<Look>,
    lines: Vec<Line>,
    rtl: bool,
}

/// Where a line may end after character `c`.
fn breaks(c: char, next: Option<char>) -> bool {
    (c.is_whitespace() && c != '\u{a0}' && c != '\u{202f}')
        || matches!(c, '-' | '–' | '—' | '/' | '\u{200b}' | '\u{ad}') && next.is_some_and(char::is_alphabetic)
        || crate::script::is_cjk(c) && next.is_some_and(|n| !"、。，．」』）！？".contains(n))
}

struct Steps {
    text: String,
    looks: Vec<Look>,
    spans: Vec<Range<usize>>,
    fonts: Vec<Font>,
    adv: Vec<f64>,
}
fn steps(f: &mut Fonts, spans: &[Span]) -> Steps {
    let mut text = String::new();
    let mut looks = vec![];
    let mut at = vec![];
    for s in spans.iter().filter(|s| !s.text.is_empty()) {
        let a = text.len();
        text.push_str(&s.text);
        at.push(a..text.len());
        looks.push(s.look.clone());
    }
    let fonts: Vec<Font> = looks.iter().map(|l| f.get(l)).collect();
    let mut adv = vec![0f64; text.len() + 1];
    for (i, r) in at.iter().enumerate() {
        let mut a = r.start;
        for piece in text[r.clone()].split_inclusive('\n') {
            let body = piece.trim_end_matches('\n').len();
            for p in &shape_line(&text, a..a + body, &fonts[i]).parts {
                let mut k = a;
                for s in &p.shapes {
                    if !s.text.is_empty() {
                        k = s.text.start as usize;
                    }
                    adv[k] += s.adv * looks[i].size;
                }
            }
            a += piece.len();
        }
    }
    text.match_indices('\t').for_each(|(i, _)| adv[i] = 0.);
    Steps { text, looks, spans: at, fonts, adv }
}

/// The narrowest and the widest a paragraph can be.
fn widths(f: &mut Fonts, p: &Para) -> (f64, f64) {
    let s = steps(f, &p.spans);
    let (mut min, mut max, mut word, mut line) = (0f64, 0f64, 0f64, 0f64);
    let mut it = s.text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c == '\n' {
            (word, line) = (0., 0.);
            continue;
        }
        line += if c == '\t' { 18. } else { s.adv[i] };
        if !c.is_whitespace() {
            word += s.adv[i];
        }
        min = min.max(word);
        max = max.max(line);
        if breaks(c, it.peek().map(|n| n.1)) {
            word = 0.;
        }
    }
    let extra = p.left + p.right + if p.mark.is_some() { 4. } else { 0. };
    (min + extra, max + extra + 0.1)
}

fn lay(f: &mut Fonts, p: &Para, width: f64) -> Laid {
    let mut st = steps(f, &p.spans);
    let t = &st.text;
    let mut fills: FxHashMap<usize, char> = FxHashMap::default();
    let any_rtl = p.rtl == Some(true) || t.chars().any(crate::script::is_rtl);
    let mut rtl = p.rtl.unwrap_or(false);
    let mut lines = vec![];
    let mut from = 0;
    for (n, piece) in t.split('\n').enumerate() {
        let end = from + piece.len();
        let info = any_rtl.then(|| unicode_bidi::BidiInfo::new(piece, p.rtl.map(|r| if r { unicode_bidi::Level::rtl() } else { unicode_bidi::Level::ltr() })));
        if n == 0
            && let Some(q) = info.as_ref().and_then(|i| i.paragraphs.first())
        {
            rtl = q.level.is_rtl();
        }
        let mut cuts: Vec<Range<usize>> = vec![];
        let (mut line, mut brk, mut sum, mut since) = (from, from, 0f64, 0f64);
        let mut room = width - if n == 0 { p.first } else { 0. };
        let mut it = piece.char_indices().peekable();
        while let Some((i, c)) = it.next() {
            let i = from + i;
            if c == '\t' {
                let next = t[i + 1..end].find('\t').map_or(end, |k| i + 1 + k);
                let x = p.left + sum + if n == 0 && line == from { p.first } else { 0. };
                let (w, c) = p.jump(x, st.adv[i + 1..next].iter().sum(), p.left + width);
                st.adv[i] = w;
                fills.insert(i, c);
            }
            let a = st.adv[i];
            if sum + a > room + 1e-6 && !c.is_whitespace() && i > line {
                let cut = if brk > line { brk } else { i };
                cuts.push(line..cut);
                sum = if brk > line { sum - since } else { 0. };
                line = cut;
                brk = cut;
                room = width;
            }
            sum += a;
            if breaks(c, it.peek().map(|n| n.1)) {
                brk = i + c.len_utf8();
                since = sum;
            }
        }
        cuts.push(line..end);
        let count = cuts.len();
        for (k, c) in cuts.into_iter().enumerate() {
            let c = c.start..c.start + t[c.clone()].trim_end().len();
            let mut runs: Vec<(Range<usize>, bool)> = vec![];
            match info.as_ref().and_then(|i| Some((i, i.paragraphs.first()?))) {
                Some((i, q)) if !c.is_empty() => {
                    let (levels, v) = i.visual_runs(q, c.start - from..c.end - from);
                    runs.extend(v.into_iter().map(|r| {
                        let l = levels[r.start].is_rtl();
                        (r.start + from..r.end + from, l)
                    }));
                }
                _ => runs.push((c.clone(), false)),
            }
            let mut l = Line { parts: vec![], width: 0., up: 0., down: 0., height: 0., last: k + 1 == count };
            for (r, back) in runs {
                let mut pieces: Vec<(usize, Range<usize>)> = st
                    .spans
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (i, s.start.max(r.start)..s.end.min(r.end)))
                    .filter(|(_, s)| s.start < s.end)
                    .collect();
                if back {
                    pieces.reverse();
                }
                for (i, s) in pieces {
                    // Tabs are gaps between the words.
                    let mut bits: Vec<Range<usize>> = vec![];
                    let mut a = s.start;
                    for (k, _) in t[s.clone()].match_indices('\t') {
                        bits.extend([a..s.start + k, s.start + k..s.start + k + 1]);
                        a = s.start + k + 1;
                    }
                    bits.push(a..s.end);
                    if back {
                        bits.reverse();
                    }
                    for s in bits.into_iter().filter(|s| !s.is_empty()) {
                        let tab = fills.get(&s.start).copied().filter(|_| t.as_bytes()[s.start] == b'\t');
                        let mut parts = vec![];
                        if tab.is_none() {
                            shape_piece(&t[s.clone()], s.start, &st.fonts[i], back, &mut parts);
                        }
                        let w: f64 = parts.iter().map(crate::fonts::Stretch::width).sum();
                        let row = Row { parts, text: s.clone(), width: w, rtl: back, last: false };
                        let w = if tab.is_some() { st.adv[s.start] } else { w * st.looks[i].size };
                        l.parts.push(Part { row, look: i, x: l.width, w, spaces: t[s].chars().filter(|c| *c == ' ').count(), tab });
                        l.width += w;
                    }
                }
            }
            // The height goes by what stands in the line, or by the first look when it is empty.
            let mut used: Vec<usize> = l.parts.iter().map(|p| p.look).collect();
            if used.is_empty() {
                used.extend(st.spans.iter().position(|s| s.end >= c.start).or(if st.looks.is_empty() { None } else { Some(0) }));
            }
            for i in used {
                let (k, f) = (&st.looks[i], &st.fonts[i]);
                l.up = l.up.max(f.ascent() * k.size + k.rise.max(0.) * k.size);
                l.down = l.down.max(f.descent().abs() * k.size + (-k.rise).max(0.) * k.size);
                l.height = l.height.max(k.size * p.lead);
            }
            if l.height == 0. {
                (l.up, l.down, l.height) = (9., 3., 11. * p.lead);
            }
            lines.push(l);
        }
        from = end + 1;
    }
    Laid { text: st.text, looks: st.looks, lines, rtl }
}

/// Puts blocks onto pages of a document.
struct Press<'a> {
    doc: &'a mut Doc,
    paper: Paper,
    /// Page where the section begins, and the number of that page.
    from: usize,
    number: usize,
    /// Room above and below the text: on the first page of the section, on the odd and on the even ones.
    rooms: [[f64; 2]; 3],
    fonts: Fonts,
    pen: Pen,
    y: f64,
    used: bool,
    pages: Vec<Id>,
    links: Vec<(usize, Rect, String)>,
    heads: Vec<(u8, String, usize, f64)>,
    anchors: FxHashMap<String, (usize, f64)>,
    pics: Pics,
}
/// Pictures that are in the document already, by where their data lies.
type Pics = FxHashMap<usize, Option<crate::images::Pic>>;

impl<'a> Press<'a> {
    fn new(doc: &'a mut Doc, paper: &Paper) -> Self {
        let mut p = Self {
            doc, paper: Paper::default(), from: 0, number: 1, rooms: [[0.; 2]; 3], fonts: Fonts::default(), pen: Pen::new(), y: 0., used: false, pages: vec![],
            links: vec![], heads: vec![], anchors: Default::default(), pics: Default::default(),
        };
        p.begin(paper, &Strips::default(), 1);
        p
    }
    /// Go on with other paper, headers and footers. The page before must be over.
    fn begin(&mut self, paper: &Paper, strips: &Strips, number: usize) {
        self.paper = paper.clone();
        (self.from, self.number) = (self.pages.len(), number);
        let (mut scratch, mut pics) = (self.doc.clone(), Pics::default());
        let mut tall = |s: &Strip, low: bool| if s.is_empty() { 0. } else { strip_form(&mut scratch, &mut pics, s, paper, low, 888, 888).1 };
        let mut room = |p: &[Strip; 2]| {
            let v = [paper.margin[1].max(tall(&p[0], false)), paper.margin[3].max(tall(&p[1], true))];
            // Something of the page has to be left for the text.
            let k = (paper.h * 0.75 / (v[0] + v[1]).max(1.)).min(1.);
            v.map(|v| v * k)
        };
        let all = room(&strips.all);
        let even = strips.even.as_ref().map_or(all, &mut room);
        let first = strips.first.as_ref().map_or(if number.is_multiple_of(2) { even } else { all }, &mut room);
        self.rooms = [first, all, even];
        self.y = self.top();
    }
    fn room_now(&self) -> [f64; 2] {
        let k = self.pages.len() - self.from;
        self.rooms[if k == 0 { 0 } else if (self.number + k).is_multiple_of(2) { 2 } else { 1 }]
    }
    fn top(&self) -> f64 {
        self.paper.h - self.room_now()[0]
    }
    fn bottom(&self) -> f64 {
        self.room_now()[1]
    }
    fn width(&self) -> f64 {
        self.paper.w - self.paper.margin[0] - self.paper.margin[2]
    }
    fn room(&self) -> f64 {
        self.y - self.bottom()
    }

    fn feed(&mut self) {
        let pen = std::mem::take(&mut self.pen);
        let c = self.doc.add(Stream::new(Dict::new(), &pen.out));
        let id = self.doc.add(dict! {
            "Type" => name("Page"), "MediaBox" => Rect::new(0., 0., self.paper.w, self.paper.h),
            "Resources" => pen.resources(), "Contents" => c,
        });
        self.pages.push(id);
        self.y = self.top();
        self.used = false;
    }

    /// Write one line; `x` is the left edge of the space for it and `top` its upper end.
    fn line(&mut self, laid: &Laid, k: usize, x: f64, width: f64, top: f64, align: Align) {
        let l = &laid.lines[k];
        if l.parts.is_empty() {
            return;
        }
        let base = top - (l.height - l.up - l.down) / 2. - l.up;
        let free = (width - l.width).max(0.);
        let spaces: usize = l.parts.iter().map(|p| p.spaces).sum();
        // Tabs have put everything in its place already.
        let align = if l.parts.iter().any(|p| p.tab.is_some()) { Align::Left } else { align };
        let (dx, gap) = match align {
            Align::Center => (free / 2., 0.),
            Align::Justify if !l.last && spaces > 0 => (0., free / spaces as f64),
            Align::Right => (if laid.rtl { 0. } else { free }, 0.),
            _ => (if laid.rtl { free } else { 0. }, 0.),
        };
        let mut before = 0;
        let mut at = vec![];
        for p in &l.parts {
            let a = x + dx + p.x + gap * before as f64;
            before += p.spaces;
            at.push((a, p.w + gap * p.spaces as f64));
        }
        for (p, (a, w)) in l.parts.iter().zip(&at) {
            let k = &laid.looks[p.look];
            if let Some(b) = k.back {
                self.pen.fill(b).rect(Rect::new(a - 1.5, base - k.size * 0.27, a + w + 1.5, base + k.size * 0.95)).paint(true, false);
            }
        }
        let taken = Dict::new();
        self.pen.out.extend(b"BT\n");
        let (mut px, mut py) = (0., 0.);
        let mut color = None;
        for (p, (a, _)) in l.parts.iter().zip(&at).filter(|(p, _)| p.tab.is_none()) {
            let k = &laid.looks[p.look];
            if color != Some(k.color) {
                self.pen.fill(k.color);
                color = Some(k.color);
            }
            let y = base + k.rise * k.size;
            self.pen.op(&[a - px, y - py], "Td");
            (px, py) = (*a, y);
            self.doc.write_row(&mut self.pen.out, &mut self.pen.shelf, &taken, &laid.text, &p.row, k.size, gap / k.size);
            self.pen.out.push(b'\n');
        }
        self.pen.out.extend(b"ET\n");
        for (p, (a, w)) in l.parts.iter().zip(&at) {
            let k = &laid.looks[p.look];
            if let Some(c) = p.tab.filter(|c| *c != ' ') {
                // Dots stand under those of the next line, so they are counted from the end.
                let f = self.fonts.get(k);
                let set = |t: &str| crate::fonts::Laid::new(t, &f, k.size, f64::INFINITY, Align::Left, 1.2);
                let one = set(&c.to_string()).widest().max(0.5);
                let t = c.to_string().repeat(((w / one - 0.5).max(0.) as usize).min(2000));
                let row = set(&t);
                self.pen.fill(k.color).text(self.doc, &row, &t, a + w - row.widest(), base);
            }
            for (on, h) in [(k.under, -0.12), (k.strike, 0.3)] {
                if on {
                    self.pen.line(k.color).width(k.size * 0.055).poly(&[(*a, base + k.size * h).into(), (a + w, base + k.size * h).into()], false).paint(false, true);
                }
            }
            if let Some(t) = &k.link {
                self.links.push((self.pages.len(), Rect::new(*a, base - k.size * 0.25, a + w, base + k.size * 0.85), t.clone()));
            }
        }
    }

    /// Backgrounds and side lines of a paragraph, for the lines that stand on this page.
    fn behind(&mut self, p: &Para, rtl: bool, x0: f64, x1: f64, y0: f64, y1: f64) {
        if let Some(b) = p.back {
            self.pen.fill(b).rect(Rect::new(x0, y0, x1, y1)).paint(true, false);
        }
        if let Some(b) = p.bar {
            let x = if rtl { x1 - 2.5 } else { x0 };
            self.pen.fill(b).rect(Rect::new(x, y0, x + 2.5, y1)).paint(true, false);
        }
    }

    fn para(&mut self, p: &Para, next: f64) {
        let pad = if p.back.is_some() { 7. } else if p.bar.is_some() { 3. } else { 0. };
        let inset = if p.back.is_some() { 8. } else if p.bar.is_some() { 12. } else { 0. };
        let width = (self.width() - p.left - p.right - inset * 2.).max(20.);
        let laid = lay(&mut self.fonts, p, width);
        if self.used {
            self.y -= p.before;
        }
        // Two lines at least stay together, and a heading stays with what follows.
        let whole: f64 = laid.lines.iter().map(|l| l.height).sum::<f64>() + pad * 2.;
        let start: f64 = laid.lines.iter().take(2).map(|l| l.height).sum::<f64>() + pad;
        let need = if p.keep || p.head > 0 { whole + p.after + next } else { start };
        if self.used && self.room() < need.min(self.top() - self.bottom()) {
            self.feed();
        }
        let here = (self.pages.len(), self.y);
        if p.head > 0 {
            self.heads.push((p.head, p.text().split_whitespace().collect::<Vec<_>>().join(" "), here.0, here.1));
        }
        if let Some(a) = &p.anchor {
            self.anchors.insert(a.clone(), here);
        }
        let (mut a, mut b) = (self.paper.margin[0] + p.left, self.paper.w - self.paper.margin[2] - p.right);
        if laid.rtl {
            (a, b) = (self.paper.margin[0] + p.right, self.paper.w - self.paper.margin[2] - p.left);
        }
        let mut i = 0;
        let n = laid.lines.len();
        while i < n {
            // As many lines as fit on this page.
            let mut h = pad;
            let mut j = i;
            while j < n && h + laid.lines[j].height + if j + 1 == n { pad } else { 0. } <= self.room() + 0.01 {
                h += laid.lines[j].height;
                j += 1;
            }
            // No single last line on the next page.
            if j + 1 == n && j > i + 1 && n > 2 {
                j -= 1;
                h -= laid.lines[j].height;
            }
            if j == i {
                if self.used {
                    self.feed();
                    continue;
                }
                j = i + 1;
                h += laid.lines[i].height;
            }
            if j == n {
                h += pad;
            }
            self.behind(p, laid.rtl, a, b, self.y - h, self.y);
            let mut y = self.y - pad;
            for k in i..j {
                let first = if k == 0 { p.first } else { 0. };
                let (x, w) = if laid.rtl { (a + inset, width - first) } else { (a + inset + first, width - first) };
                self.line(&laid, k, x, w, y, p.from_start(laid.rtl, false));
                if k == 0
                    && let Some(m) = &p.mark
                {
                    let ml = lay(&mut self.fonts, &Para { spans: vec![m.clone()], lead: laid.lines[0].height / m.look.size, rtl: Some(laid.rtl), ..Default::default() }, 1e6);
                    let mw = ml.lines[0].width;
                    let mx = if laid.rtl { b - inset + 6. } else { a + inset - 6. - mw };
                    // On the same base line as the words.
                    let (u, d) = (laid.lines[0].up - laid.lines[0].down, ml.lines[0].up - ml.lines[0].down);
                    self.line(&ml, 0, mx, mw, y - (u - d) / 2., Align::Left);
                }
                y -= laid.lines[k].height;
            }
            self.y -= h;
            self.used = true;
            i = j;
            if i < n {
                self.feed();
            }
        }
        self.y -= p.after;
    }

    fn pic(&mut self, data: &Arc<Vec<u8>>) -> Option<crate::images::Pic> {
        let doc = &mut self.doc;
        *self.pics.entry(Arc::as_ptr(data) as usize).or_insert_with(|| doc.add_picture(data).ok())
    }
    fn picture(&mut self, data: &Arc<Vec<u8>>, w: Option<f64>, h: Option<f64>, align: Align) {
        let Some(p) = self.pic(data) else { return };
        let (iw, ih) = (p.w as f64 * 0.75, p.h as f64 * 0.75);
        let (mut pw, mut ph) = match (w, h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ih / iw),
            (None, Some(h)) => (h * iw / ih, h),
            _ => (iw, ih),
        };
        let k = (self.width() / pw).min((self.top() - self.bottom()) / ph).min(1.);
        (pw, ph) = (pw * k, ph * k);
        if self.used && self.room() < ph {
            self.feed();
        }
        let x = self.paper.margin[0]
            + match align {
                Align::Center => (self.width() - pw) / 2.,
                Align::Right => self.width() - pw,
                _ => 0.,
            };
        self.y -= ph;
        self.pen.save().turn(Affine::translate((x, self.y)) * Affine::scale_non_uniform(pw, ph) * p.m).object(p.id).restore();
        self.y -= 8.;
        self.used = true;
    }

    fn table(&mut self, t: &Table) {
        let cols = t.rows.iter().map(|r| r.iter().map(|c| c.span.max(1)).sum::<usize>()).max().unwrap_or(0);
        if cols == 0 {
            return;
        }
        let avail = self.width() - t.left;
        let pads = t.pad * 2.;
        let mut min = vec![8f64; cols];
        let mut max = vec![8f64; cols];
        for r in &t.rows {
            let mut c = 0;
            for cell in r {
                let n = cell.span.max(1);
                let (mut lo, mut hi) = (0f64, 0f64);
                for p in &cell.paras {
                    let (a, b) = widths(&mut self.fonts, p);
                    lo = lo.max(a);
                    hi = hi.max(b);
                }
                if n == 1 && c < cols {
                    min[c] = min[c].max(lo);
                    max[c] = max[c].max(hi);
                }
                c += n;
            }
        }
        let room = avail - pads * cols as f64;
        for (i, w) in t.widths.iter().enumerate().take(cols) {
            if *w > 0. {
                let w = (w - pads).max(4.);
                (min[i], max[i]) = (min[i].min(w), w);
            }
        }
        let (lo, hi): (f64, f64) = (min.iter().sum(), max.iter().sum());
        let mut w: Vec<f64> = if hi <= room {
            let k = if t.full && hi > 0. { room / hi } else { 1. };
            max.iter().map(|m| m * k).collect()
        } else if lo < room {
            let k = (room - lo) / (hi - lo);
            min.iter().zip(&max).map(|(a, b)| a + (b - a) * k).collect()
        } else {
            min.iter().map(|m| m * room / lo).collect()
        };
        w.iter_mut().for_each(|w| *w += pads);
        // The sides of the columns, from where reading begins.
        let rtl = t.rtl.unwrap_or_else(|| crate::script::most_rtl(t.rows.iter().flatten().flat_map(|c| &c.paras).map(Para::text)));
        let mut xs = vec![if rtl { self.paper.w - self.paper.margin[2] - t.left } else { self.paper.margin[0] + t.left }];
        for w in &w {
            xs.push(xs[xs.len() - 1] + if rtl { -w } else { *w });
        }
        let head = t.head.min(t.rows.len());
        for (i, r) in t.rows.iter().enumerate() {
            let set = self.set_row(r, &xs, t.pad);
            let h = set.iter().map(|c| c.2).fold(0., f64::max) + pads;
            if self.used && self.room() < h && h < (self.top() - self.bottom()) * 0.8 {
                self.feed();
                if i >= head {
                    for k in &t.rows[..head] {
                        let s = self.set_row(k, &xs, t.pad);
                        self.row(k, s, &xs, t);
                    }
                }
            }
            self.row(r, set, &xs, t);
        }
        self.y -= t.after;
    }

    /// Lines of the cells of a row: where the cell stands, its lines, and its height.
    #[allow(clippy::type_complexity)]
    fn set_row(&mut self, r: &[Cell], xs: &[f64], pad: f64) -> Vec<(Range<usize>, Vec<(usize, Laid)>, f64)> {
        let mut c = 0;
        let last = xs.len() - 1;
        r.iter()
            .map(|cell| {
                let a = c.min(last);
                c += cell.span.max(1);
                let b = c.min(last);
                let w = ((xs[b] - xs[a]).abs() - pad * 2.).max(4.);
                let mut h = 0.;
                let v: Vec<(usize, Laid)> = cell
                    .paras
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let l = lay(&mut self.fonts, p, (w - p.left - p.right).max(4.));
                        h += l.lines.iter().map(|l| l.height).sum::<f64>() + if i > 0 { 3. } else { 0. };
                        (i, l)
                    })
                    .collect();
                (a..b, v, h)
            })
            .collect()
    }

    #[allow(clippy::type_complexity)]
    fn row(&mut self, r: &[Cell], set: Vec<(Range<usize>, Vec<(usize, Laid)>, f64)>, xs: &[f64], t: &Table) {
        // Normally all at once; a row taller than the page goes on over the next ones.
        let mut at: Vec<(usize, usize)> = vec![(0, 0); set.len()];
        let back = xs[xs.len() - 1] < xs[0];
        let sides = |c: &Range<usize>| if back { (xs[c.end], xs[c.start]) } else { (xs[c.start], xs[c.end]) };
        loop {
            let room = self.room() - t.pad * 2.;
            let mut tall = 0f64;
            let mut take: Vec<(usize, usize)> = vec![];
            let mut more = false;
            for (k, (_, v, _)) in set.iter().enumerate() {
                let (mut i, mut j) = at[k];
                let mut h = 0.;
                'fill: while i < v.len() {
                    if j == 0 && i > 0 && h > 0. {
                        h += 3.;
                    }
                    while j < v[i].1.lines.len() {
                        let lh = v[i].1.lines[j].height;
                        if h + lh > room + 0.01 && (h > 0. || self.used) {
                            more = true;
                            break 'fill;
                        }
                        h += lh;
                        j += 1;
                    }
                    i += 1;
                    j = 0;
                }
                take.push((i, j));
                tall = tall.max(h);
            }
            if tall == 0. && more && self.used {
                self.feed();
                continue;
            }
            let h = tall.max(6.) + t.pad * 2.;
            let (y1, y0) = (self.y, self.y - h);
            for (cell, (c, ..)) in r.iter().zip(&set) {
                if let Some(b) = cell.back {
                    let (a, z) = sides(c);
                    self.pen.fill(b).rect(Rect::new(a, y0, z, y1)).paint(true, false);
                }
            }
            for (k, (c, v, _)) in set.iter().enumerate() {
                let mut y = y1 - t.pad;
                let (mut i, mut j) = at[k];
                while (i, j) < take[k] && i < v.len() {
                    let (pi, l) = &v[i];
                    let p = &r[k].paras[*pi];
                    if j == 0 && i > 0 && y < y1 - t.pad {
                        y -= 3.;
                    }
                    while j < l.lines.len() && (i, j) < take[k] {
                        let (x0, x1) = (sides(c).0 + t.pad, sides(c).1 - t.pad);
                        let (x0, x1) = if l.rtl { (x0 + p.right, x1 - p.left) } else { (x0 + p.left, x1 - p.right) };
                        self.line(l, j, x0, x1 - x0, y, p.from_start(l.rtl, back));
                        if j == 0
                            && let Some(m) = &p.mark
                        {
                            let ml = lay(&mut self.fonts, &Para { spans: vec![m.clone()], lead: l.lines[0].height / m.look.size, rtl: Some(l.rtl), ..Default::default() }, 1e6);
                            let mw = ml.lines[0].width;
                            self.line(&ml, 0, if l.rtl { x1 + 4. } else { x0 - 4. - mw }, mw, y, Align::Left);
                        }
                        y -= l.lines[j].height;
                        j += 1;
                    }
                    if j >= l.lines.len() {
                        i += 1;
                        j = 0;
                    }
                }
            }
            if let Some(c) = t.line {
                self.pen.line(c).width(0.6);
                for (c, ..) in &set {
                    let (a, z) = sides(c);
                    self.pen.rect(Rect::new(a, y0, z, y1)).paint(false, true);
                }
            }
            self.y = y0;
            self.used = true;
            at = take;
            if !more {
                return;
            }
            self.feed();
        }
    }
}

impl Press<'_> {
    fn blocks(&mut self, blocks: &[Block]) {
        for (i, b) in blocks.iter().enumerate() {
            match b {
                Block::Para(q) => {
                    // Room for the beginning of what follows a heading.
                    let next = match blocks.get(i + 1) {
                        Some(Block::Para(n)) => n.before + n.spans.first().map_or(14., |s| s.look.size * n.lead * 2.),
                        Some(Block::Table(_)) => 40.,
                        Some(Block::Picture { .. }) => 80.,
                        _ => 0.,
                    };
                    self.para(q, next);
                }
                Block::Table(t) => self.table(t),
                Block::Picture { data, w, h, align } => self.picture(data, *w, *h, *align),
                Block::Rule => {
                    if self.room() < 16. {
                        self.feed();
                    }
                    self.y -= 6.;
                    let (a, b, y) = (self.paper.margin[0], self.paper.w - self.paper.margin[2], self.y);
                    self.pen.line([0.7; 3]).width(0.75).poly(&[(a, y).into(), (b, y).into()], false).paint(false, true);
                    self.y -= 8.;
                    self.used = true;
                }
                Block::Break => self.feed(),
            }
        }
    }
}

/// Draw a header, or with `low` a footer, for one page. Returns the group to be drawn at the
/// corner of the page, and how much of the page is taken, counted from its edge.
fn strip_form(doc: &mut Doc, pics: &mut Pics, s: &Strip, paper: &Paper, low: bool, page: usize, pages: usize) -> (Stream, f64) {
    // First on paper without end, then moved to where it belongs.
    const TALL: f64 = 20_000.;
    let mut p = Press::new(doc, &Paper { h: TALL, margin: [paper.margin[0], 0., paper.margin[2], 0.], ..paper.clone() });
    p.pics = std::mem::take(pics);
    p.blocks(&numbered(&s.blocks, page, pages));
    let used = if s.blocks.is_empty() { 0. } else { s.gap + TALL - p.y };
    let dy = if low { s.gap - p.y } else { paper.h - s.gap - TALL };
    let mut pen = std::mem::take(&mut p.pen);
    let words = std::mem::take(&mut pen.out);
    pen.save().turn(Affine::translate((0., dy)));
    pen.out.extend(words);
    pen.restore();
    for (data, r) in &s.fixed {
        if let Some(pic) = p.pic(data) {
            let m = Affine::translate((r.x0, paper.h - r.y1)) * Affine::scale_non_uniform(r.width(), r.height()) * pic.m;
            pen.save().turn(m).object(pic.id).restore();
        }
    }
    *pics = p.pics;
    (pen.form(Rect::new(0., 0., paper.w, paper.h)), used)
}

/// Lay blocks out on new pages at the end of a document. Returns the pages.
pub fn put(doc: &mut Doc, blocks: &[Block], paper: &Paper) -> Vec<Id> {
    put_parts(doc, &[(paper, &Strips::default(), blocks)])
}
/// The same for sections with paper, headers and footers of their own.
pub fn put_sections(doc: &mut Doc, v: &[Section]) -> Vec<Id> {
    put_parts(doc, &v.iter().map(|s| (&s.paper, &s.strips, &s.blocks[..])).collect::<Vec<_>>())
}

fn put_parts(doc: &mut Doc, v: &[(&Paper, &Strips, &[Block])]) -> Vec<Id> {
    let mut p = Press::new(doc, v.first().map_or(&Paper::default(), |s| s.0));
    // For each section its first page and the number of that page.
    let mut begun: Vec<(usize, usize)> = vec![];
    let mut number = 1;
    for (paper, strips, blocks) in v {
        number = strips.start.unwrap_or(number);
        p.begin(paper, strips, number);
        begun.push((p.pages.len(), number));
        p.blocks(blocks);
        if p.used || p.pages.len() == p.from {
            p.feed();
        }
        number += p.pages.len() - p.from;
    }
    let Press { pages, links, heads, anchors, mut pics, .. } = p;
    // Now that it is known how many pages there are.
    let mut forms: FxHashMap<(usize, usize, usize, usize), Id> = FxHashMap::default();
    for (k, (paper, strips, _)) in v.iter().enumerate().filter(|(_, s)| !s.1.is_empty()) {
        let (from, number) = begun[k];
        let to = begun.get(k + 1).map_or(pages.len(), |b| b.0);
        for i in from..to {
            let n = number + i - from;
            let pair = strips.of(i - from, n);
            for (side, s) in pair.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
                // One drawing for all pages, unless the number of the page is in it.
                let own = if s.has(PAGE) || s.has(ROMAN) || s.has(LARGE_ROMAN) { n + 1 } else { 0 };
                let form = *forms.entry((k, pair.as_ptr() as usize, side, own)).or_insert_with(|| {
                    let f = strip_form(doc, &mut pics, s, paper, side == 1, n, pages.len()).0;
                    doc.add(f)
                });
                let key = doc.free_key(pages[i], "XObject", "Rs");
                doc.add_resource(pages[i], "XObject", &key, form);
                let what = ["Header", "Footer"][side];
                doc.add_content(pages[i], format!("/Artifact <</Type /Pagination /Subtype /{what}>> BDC\nq /{} Do Q\nEMC", key.text()).as_bytes(), true);
            }
        }
    }
    let at = doc.page_count();
    doc.insert_pages(at, &pages);
    for (i, r, to) in links {
        let target = match to.strip_prefix('#') {
            Some(a) => match anchors.get(a) {
                Some((k, y)) => Target::Page(Dest { page: pages[*k], view: View::At(None, Some(*y), None) }),
                None => continue,
            },
            None => Target::Web(to),
        };
        doc.add_annot(pages[i], &Annot { kind: Kind::Link, rect: r, color: None, width: 0., target: Some(target), ..Default::default() });
    }
    if !heads.is_empty() {
        let mut top: Vec<Outline> = outline::read(doc);
        let mut path: Vec<u8> = vec![];
        let base = top.len();
        for (level, title, k, y) in heads {
            while path.last().is_some_and(|l| *l >= level) {
                path.pop();
            }
            let mut v = &mut top;
            for (d, _) in path.iter().enumerate() {
                if d == 0 && v.len() == base {
                    break;
                }
                v = &mut v.last_mut().expect("a bookmark above").kids;
            }
            v.push(Outline {
                title,
                target: Some(Target::Page(Dest { page: pages[k], view: View::At(None, Some(y + 6.), None) })),
                open: level < 2,
                ..Default::default()
            });
            path.push(level);
        }
        outline::write(doc, &top);
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Painter;

    fn words(d: &Doc) -> Vec<String> {
        let mut p = Painter::new();
        d.page_ids().iter().map(|i| p.text(d, *i, &Default::default()).0.plain()).collect()
    }

    #[test]
    fn long_text_flows() {
        let l = Look::default();
        let mut v = vec![Block::Para(Para { head: 1, spans: vec![Span::new("A title", &Look { size: 20., bold: true, ..l.clone() })], ..Default::default() })];
        for i in 0..60 {
            let mut p = Para::plain(format!("Paragraph {i} has enough words to need more than one line on the page, so that lines are broken where they should be, and "), &l);
            p.spans.push(Span::new("some of it is bold", &Look { bold: true, link: Some("https://example.com/".into()), ..l.clone() }));
            v.push(Block::Para(p));
            if i == 40 {
                v.push(Block::Para(Para { head: 2, spans: vec![Span::new("Second part", &Look { size: 15., ..l.clone() })], ..Default::default() }));
            }
        }
        let mut d = Doc::blank();
        let p = put(&mut d, &v, &Paper::default());
        assert!(p.len() >= 3, "{} pages", p.len());
        let w = words(&d).join("\n");
        for i in 0..60 {
            assert_eq!(w.matches(&format!("Paragraph {i} ")).count(), 1, "paragraph {i}");
        }
        let o = outline::read(&d);
        assert_eq!((o.len(), o[0].kids.len()), (1, 1));
        let links: usize = p.iter().map(|p| d.annots(*p).len()).sum();
        assert!(links >= 60);
    }

    #[test]
    fn tables_break_over_pages() {
        let l = Look::default();
        let cell = |t: String| Cell { paras: vec![Para::plain(t, &l)], span: 1, back: None };
        let mut rows = vec![vec![cell("Item".into()), cell("What it is".into()), cell("Price".into())]];
        rows.extend((0..90).map(|i| vec![cell(format!("No. {i}")), cell("A thing that is described at some length here, over a line or two of the table".into()), cell(format!("{}.50", i * 3))]));
        let mut d = Doc::blank();
        let p = put(&mut d, &[Block::Table(Table { rows, head: 1, ..Default::default() })], &Paper::default());
        assert!(p.len() >= 2);
        for w in words(&d) {
            assert!(w.contains("What it is"), "the top row is repeated");
        }
    }

    /// Where some words begin and end on a page, as seen.
    fn place(d: &Doc, page: usize, w: &str) -> Rect {
        let id = d.page_ids()[page];
        let (t, _) = Painter::new().text(d, id, &Default::default());
        let q = crate::search::Query { words: w.into(), ..Default::default() };
        let r = crate::search::find(&t, &q).into_iter().next().unwrap_or_else(|| panic!("{w} in {}", t.plain()));
        let m = d.page_matrix(id);
        t.quads(r).iter().flatten().map(|p| m * *p).fold(None, |r: Option<Rect>, p| Some(r.map_or(Rect::from_points(p, p), |r| r.union_pt(p)))).unwrap()
    }

    #[test]
    fn tabs() {
        let l = Look::default();
        let paper = Paper { w: 500., h: 700., margin: [50.; 4] };
        let at = |at: f64, align: Align, fill: Option<char>| Tab { at, align, fill };
        let stops = vec![at(200., Align::Center, None), at(400., Align::Right, Some('.'))];
        let v = [
            Block::Para(Para { tabs: stops, ..Para::plain("Left\tMiddle\tRight end", &l) }),
            Block::Para(Para::plain("A\tnext stop\tB", &l)),
            Block::Para(Para { left: 60., first: -60., ..Para::plain("Term\tits meaning, told in so many words that a second line is needed to tell it all to the end", &l) }),
        ];
        let mut d = Doc::blank();
        put(&mut d, &v, &paper);
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1.2, "{a} is not {b}");
        near(place(&d, 0, "Left").x0, 50.);
        near(place(&d, 0, "Middle").center().x, 250.);
        near(place(&d, 0, "Right end").x1, 450.);
        assert!(words(&d)[0].contains("....."), "dots fill the gap");
        near(place(&d, 0, "next stop").x0, 86.);
        near(place(&d, 0, "its meaning").x0, 110.);
        near(place(&d, 0, "to the end").x1.min(450.), place(&d, 0, "to the end").x1);
        let second = words(&d)[0].lines().last().unwrap().split(' ').take(2).collect::<Vec<_>>().join(" ");
        near(place(&d, 0, &second).x0, 110.);
    }

    #[test]
    fn headers_and_footers() {
        let l = Look { size: 9., ..Look::default() };
        let line = |t: String| Strip { blocks: vec![Block::Para(Para { after: 0., ..Para::plain(t, &l) })], gap: 30., fixed: vec![] };
        let foot = || line(format!("Page {PAGE} of {PAGES}"));
        let strips = Strips {
            all: [line("Right side".into()), foot()],
            even: Some([line("Left side".into()), foot()]),
            first: Some([Strip::default(), line(format!("First, {ROMAN}"))]),
            start: Some(3),
        };
        let page = |t: &str| [Block::Para(Para::plain(t, &Look::default())), Block::Break];
        let blocks: Vec<Block> = ["alpha", "beta", "gamma"].iter().flat_map(|t| page(t)).take(5).collect();
        let mut d = Doc::blank();
        let wide = Paper { w: 800., h: 500., ..Paper::default() };
        let v = [
            Section { strips, blocks, ..Section::default() },
            Section { paper: wide, strips: Strips { all: [Strip::default(), foot()], ..Strips::default() }, blocks: vec![page("delta")[0].clone()] },
        ];
        let p = put_sections(&mut d, &v);
        assert_eq!(p.len(), 4);
        let w = words(&d);
        assert!(w[0].contains("alpha") && w[0].contains("First, iii") && !w[0].contains("side"), "{}", w[0]);
        assert!(w[1].contains("beta") && w[1].contains("Left side") && w[1].contains("Page 4 of 4"), "{}", w[1]);
        assert!(w[2].contains("gamma") && w[2].contains("Right side") && w[2].contains("Page 5 of 4"), "{}", w[2]);
        assert!(w[3].contains("delta") && w[3].contains("Page 6 of 4") && d.page_size(p[3]) == (800., 500.), "{}", w[3]);
        // At the wanted distance from the edges, and never over the text.
        let (head, foot) = (place(&d, 1, "Left side"), place(&d, 1, "Page 4"));
        assert!((head.y0 - 30.).abs() < 3. && (841.89 - 30. - foot.y1).abs() < 3., "{head:?} {foot:?}");
        // A tall header moves the text down.
        let tall = Strip { blocks: (0..12).map(|i| Block::Para(Para::plain(format!("Line {i}"), &Look::default()))).collect(), gap: 20., fixed: vec![] };
        let mut d = Doc::blank();
        put_sections(&mut d, &[Section { strips: Strips { all: [tall, Strip::default()], ..Strips::default() }, blocks: vec![page("body")[0].clone()], ..Section::default() }]);
        assert!(place(&d, 0, "body").y0 > place(&d, 0, "Line 11").y1);
    }

    /// The full stop after a foreign name at the end of an Arabic paragraph is read last.
    #[test]
    fn foreign_last_line() {
        if crate::fonts::library().with('م', false, false).is_none() {
            return;
        }
        let l = Look::default();
        let mut d = Doc::blank();
        let p = Para { rtl: Some(true), ..Para::plain("هذه السلسلة من الأجهزة مصنوعة بواسطة شركة\nAPPLE INC (2024).", &l) };
        put(&mut d, &[Block::Para(p)], &Paper::default());
        let mut painter = crate::render::Painter::new();
        let (t, _) = painter.text(&d, d.page_ids()[0], &Default::default());
        assert!(t.plain().trim_end().ends_with("\nAPPLE INC (2024)."), "{:?}", t.plain());
        // Brackets inside a line, around foreign words and around Arabic ones.
        for line in ["تعمل شركة APPLE (2024) في مدينة دبي منذ سنوات", "هذه كلمة (عربية) في سطر عربي طويل", "هذه كلمة (word) في سطر عربي طويل"] {
            let mut d = Doc::blank();
            put(&mut d, &[Block::Para(Para { rtl: Some(true), ..Para::plain(line, &l) })], &Paper::default());
            let (t, _) = painter.text(&d, d.page_ids()[0], &Default::default());
            assert_eq!(t.plain().trim(), line);
        }
    }
    /// In an Arabic table the first column stands at the right. Numbers of a list stand there too.
    #[test]
    fn arabic_tables_begin_at_the_right() {
        if crate::fonts::library().with('م', false, false).is_none() {
            return;
        }
        let l = Look::default();
        let cell = |t: &str| Cell { paras: vec![Para::plain(t, &l)], span: 1, back: None };
        let rows = vec![vec![cell("الشهر"), cell("المطر"), cell("الكمية")], vec![cell("يناير"), cell("61"), cell("4,392")], vec![cell("فبراير"), cell("48"), cell("3,456")]];
        let list = Para { rtl: Some(true), left: 20., mark: Some(Span::new("7.", &l)), ..Para::plain("ماء المطر نظيف", &l) };
        let mut d = Doc::blank();
        put(&mut d, &[Block::Table(Table { rows, head: 1, line: Some([0.5; 3]), ..Default::default() }), Block::Para(list)], &Paper::default());
        let (t, _) = Painter::new().text(&d, d.page_ids()[0], &Default::default());
        let at = |w: &str| {
            let q = crate::search::Query { words: w.into(), ..Default::default() };
            let r = crate::search::find(&t, &q).into_iter().next().unwrap_or_else(|| panic!("{w} in {}", t.plain()));
            t.quads(r)[0].iter().map(|p| p.x).fold(0., f64::max)
        };
        assert!(at("يناير") > at("61") && at("61") > at("4,392"), "{} {} {}", at("يناير"), at("61"), at("4,392"));
        assert!((at("61") - at("48")).abs() < 0.5, "both begin at the right of their column");
        assert!(at("7") > at("ماء") && t.plain().contains("7."), "{}", t.plain());
    }
    #[test]
    fn arabic_paragraph() {
        let l = Look::default();
        let mut d = Doc::blank();
        put(&mut d, &[Block::Para(Para::plain("هذا نص عربي مع كلمة English في الوسط ورقم 1250 درهم.", &l))], &Paper::default());
        let w = words(&d).join("");
        if crate::fonts::library().with('م', false, false).is_some() {
            assert!(w.contains("نص عربي") && w.contains("English") && w.contains("1250"), "{w}");
        }
    }
}
