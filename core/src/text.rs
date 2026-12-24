//! From letters scattered on a page to words, lines, paragraphs and reading order.

use crate::content::Scene;
use crate::script::{is_cjk, is_ltr, is_mark, is_rtl, mirror};
use kurbo::{Point, Rect, Vec2};
use rustc_hash::FxHashMap;
use std::ops::Range;

/// Marks a letter that is not drawn: a space or line end that was worked out.
pub const MADE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Letter {
    pub ch: char,
    /// The drawn letter it comes from, or `MADE`.
    pub glyph: u32,
    /// Its extent along the line.
    pub a: f32,
    pub b: f32,
    pub rtl: bool,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub chars: Range<usize>,
    /// A point on the line, from which extents are measured.
    pub base: Point,
    /// Direction of writing, and upwards; both of length one.
    pub dir: Vec2,
    pub up: Vec2,
    /// Lowest and highest extent across the line.
    pub lo: f32,
    pub hi: f32,
    pub size: f32,
    pub rtl: bool,
}

impl Line {
    pub fn at(&self, along: f32, across: f32) -> Point {
        self.base + self.dir * along as f64 + self.up * across as f64
    }
    pub fn quad(&self, a: f32, b: f32) -> [Point; 4] {
        [self.at(a, self.lo), self.at(b, self.lo), self.at(b, self.hi), self.at(a, self.hi)]
    }
}

#[derive(Clone, Debug)]
pub struct Block {
    pub lines: Range<usize>,
    pub bbox: Rect,
}

/// The text of a page in reading order.
#[derive(Clone, Debug, Default)]
pub struct PageText {
    pub chars: Vec<Letter>,
    pub lines: Vec<Line>,
    pub blocks: Vec<Block>,
}

struct Piece {
    glyphs: Vec<u32>,
    turn: i32,
    a0: f64,
    a1: f64,
    perp: f64,
    size: f64,
    first: u32,
}

struct RawLine {
    glyphs: Vec<u32>,
    turn: i32,
    a0: f64,
    a1: f64,
    perp: f64,
    size: f64,
    first: u32,
}

struct Spot {
    u: Vec2,
    along: f64,
    perp: f64,
    size: f64,
    width: f64,
    turn: i32,
}

fn across(u: Vec2) -> Vec2 {
    Vec2::new(-u.y, u.x)
}

fn spot(s: &Scene, i: u32) -> Spot {
    let g = &s.glyphs[i as usize];
    let r = &s.runs[g.run as usize];
    let vertical = s.fonts[r.font as usize].vertical;
    let size = r.up.hypot().max(1e-3);
    let (dir, len) = if vertical { (-r.up, size) } else { (r.right, r.right.hypot()) };
    let u = if len > 1e-9 { dir / len } else { Vec2::new(1., 0.) };
    let turn = (u.atan2().to_degrees() / 2.).round() as i32;
    // Nearly level text counts as level, so that small tilts do not split lines.
    let u = if turn == 0 { Vec2::new(1., 0.) } else { u };
    let p = g.p.to_vec2();
    Spot { along: p.dot(u), perp: p.dot(across(u)), size, width: g.w as f64 * len, u, turn }
}

impl PageText {
    pub fn new(s: &Scene, visible: Rect) -> Self {
        let pieces = pieces(s, visible);
        let mut lines = lines(pieces);
        let mut walls: FxHashMap<i32, Walls> = FxHashMap::default();
        for l in &lines {
            walls.entry(l.turn).or_insert_with(|| Walls::new(s, l.turn));
        }
        lines = lines.into_iter().flat_map(|l| split(s, &walls[&l.turn], l)).collect();
        tie_bullets(s, &walls, &mut lines);
        layout(s, &walls, lines)
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
    pub fn len(&self) -> usize {
        self.chars.len()
    }

    /// The whole text, one line of the page per line.
    pub fn plain(&self) -> String {
        self.chars.iter().map(|c| c.ch).collect()
    }

    /// The text of a range. When `flow` is set, lines of a paragraph are joined again.
    pub fn string(&self, r: Range<usize>, flow: bool) -> String {
        let r = r.start.min(self.len())..r.end.min(self.len());
        if flow { self.flowing(r).iter().map(|c| c.0).collect() } else { self.chars[r].iter().map(|c| c.ch).collect() }
    }
    /// The letters of a range with the lines of each paragraph joined again, and where each comes from.
    pub fn flowing(&self, r: Range<usize>) -> Vec<(char, usize)> {
        let mut out: Vec<(char, usize)> = vec![];
        for (bi, b) in self.blocks.iter().enumerate() {
            for li in b.lines.clone() {
                let l = &self.lines[li];
                let (a, z) = (l.chars.start.max(r.start), l.chars.end.min(r.end));
                if a >= z {
                    continue;
                }
                let whole = z == l.chars.end;
                let mut e = z;
                while e > a && self.chars[e - 1].ch == '\n' {
                    e -= 1;
                }
                out.extend((a..e).map(|i| (self.chars[i].ch, i)));
                if !whole {
                    continue;
                }
                let end = (e > a).then(|| self.chars[e - 1].ch);
                let at = e.max(a + 1) - 1;
                let last_line = li + 1 == b.lines.end;
                if last_line {
                    out.push(('\n', at));
                    if bi + 1 < self.blocks.len() && z < r.end {
                        out.push(('\n', at));
                    }
                } else if end == Some('\u{ad}') || (end == Some('-') && self.starts_small(li + 1)) {
                    out.pop();
                } else if self.ends_early(li, b) {
                    out.push(('\n', at));
                } else if end != Some(' ') && !end.is_some_and(is_cjk) {
                    out.push((' ', at));
                }
            }
        }
        while out.last().is_some_and(|c| c.0.is_whitespace()) {
            out.pop();
        }
        out
    }
    fn starts_small(&self, line: usize) -> bool {
        self.lines.get(line).and_then(|l| self.chars.get(l.chars.start)).is_some_and(|c| c.ch.is_lowercase())
    }
    /// A line that stops well before the edge of its paragraph ends on purpose.
    pub fn ends_early(&self, li: usize, b: &Block) -> bool {
        let far = |l: &Line| {
            let c = &self.chars[l.chars.clone()];
            c.iter().filter(|c| c.glyph != MADE).map(|c| c.b).fold(f32::MIN, f32::max)
                + l.base.to_vec2().dot(l.dir) as f32
        };
        let widest = b.lines.clone().map(|i| far(&self.lines[i])).fold(f32::MIN, f32::max);
        let l = &self.lines[li];
        let next = &self.lines[li + 1];
        // Centred lines were broken by hand.
        let near = |l: &Line| {
            let o = l.base.to_vec2().dot(l.dir) as f32;
            let c = &self.chars[l.chars.clone()];
            c.iter().filter(|c| c.glyph != MADE).map(|c| c.a).fold(f32::MAX, f32::min) + o
        };
        let (a0, a1, b0, b1) = (near(l), far(l), near(next), far(next));
        if (a0 - b0).abs() > l.size && (a1 - b1).abs() > l.size && (a0 + a1 - b0 - b1).abs() < l.size {
            return true;
        }
        // Would the first word of the next line have fitted?
        let mut word = (f32::MAX, f32::MIN);
        for c in &self.chars[next.chars.clone()] {
            if c.ch == ' ' {
                break;
            }
            if c.glyph != MADE {
                word = (word.0.min(c.a), word.1.max(c.b));
            }
        }
        let need = (word.1 - word.0).max(0.) + l.size * 0.5;
        !l.rtl && widest - far(l) > need.max(l.size * 3.)
    }

    /// The number of the line a letter is on.
    pub fn line_of(&self, i: usize) -> usize {
        self.lines.partition_point(|l| l.chars.end <= i).min(self.lines.len().saturating_sub(1))
    }

    /// The place between letters closest to a point.
    pub fn hit(&self, p: Point) -> Option<usize> {
        let mut best: Option<(f64, usize)> = None;
        for l in &self.lines {
            let v = p - l.base;
            let (x, y) = (v.dot(l.dir) as f32, v.dot(l.up) as f32);
            let (mut a, mut b) = (f32::MAX, f32::MIN);
            for c in &self.chars[l.chars.clone()] {
                if c.glyph != MADE {
                    a = a.min(c.a);
                    b = b.max(c.b);
                }
            }
            let dy = if y < l.lo { l.lo - y } else if y > l.hi { y - l.hi } else { 0. };
            let dx = if x < a { a - x } else if x > b { x - b } else { 0. };
            // Being beside a line counts for less than being above or below it.
            let d = (dy * dy) as f64 + (dx * dx) as f64 * 0.15;
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, self.caret_in(l, x)));
            }
        }
        best.map(|b| b.1)
    }
    /// The place between letters of a line that is closest to a point.
    pub fn place_in(&self, line: usize, p: Point) -> usize {
        let l = &self.lines[line];
        self.caret_in(l, (p - l.base).dot(l.dir) as f32)
    }
    fn caret_in(&self, l: &Line, x: f32) -> usize {
        let mut best = (f32::MAX, l.chars.start);
        for i in l.chars.clone() {
            let c = &self.chars[i];
            if c.ch == '\n' {
                continue;
            }
            let (start, end) = if c.rtl { (c.b, c.a) } else { (c.a, c.b) };
            for (d, at) in [((x - start).abs(), i), ((x - end).abs(), i + 1)] {
                if d < best.0 {
                    best = (d, at);
                }
            }
        }
        best.1
    }
    /// Whether a point lies on a letter, and on which.
    pub fn letter_at(&self, p: Point) -> Option<usize> {
        for l in &self.lines {
            let v = p - l.base;
            let (x, y) = (v.dot(l.dir) as f32, v.dot(l.up) as f32);
            if y < l.lo || y > l.hi {
                continue;
            }
            for i in l.chars.clone() {
                let c = &self.chars[i];
                if c.ch != '\n' && x >= c.a && x <= c.b {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Boxes that cover a range, as few as possible.
    pub fn quads(&self, r: Range<usize>) -> Vec<[Point; 4]> {
        let mut out = vec![];
        if r.is_empty() {
            return out;
        }
        for l in &self.lines[self.line_of(r.start)..] {
            if l.chars.start >= r.end {
                break;
            }
            let mut spans: Vec<(f32, f32)> = vec![];
            for c in &self.chars[l.chars.start.max(r.start)..l.chars.end.min(r.end)] {
                if c.ch == '\n' {
                    continue;
                }
                match spans.last_mut() {
                    Some(s) if c.a <= s.1 + l.size * 0.6 && c.b >= s.0 - l.size * 0.6 => {
                        *s = (s.0.min(c.a), s.1.max(c.b));
                    }
                    _ => spans.push((c.a, c.b)),
                }
            }
            out.extend(spans.iter().map(|s| l.quad(s.0, s.1)));
        }
        out
    }

    pub fn word_at(&self, i: usize) -> Range<usize> {
        let word = |c: char| c.is_alphanumeric() || is_mark(c) || c == '\'' || c == '’' || c == '_';
        let i = i.min(self.len().saturating_sub(1));
        let Some(c) = self.chars.get(i) else { return 0..0 };
        if !word(c.ch) {
            return i..i + 1;
        }
        let mut a = i;
        while a > 0 && word(self.chars[a - 1].ch) {
            a -= 1;
        }
        let mut b = i + 1;
        while b < self.len() && word(self.chars[b].ch) {
            b += 1;
        }
        a..b
    }
    pub fn line_at(&self, i: usize) -> Range<usize> {
        self.lines.get(self.line_of(i)).map_or(0..0, |l| l.chars.clone())
    }
    pub fn block_at(&self, i: usize) -> Range<usize> {
        let l = self.line_of(i);
        self.blocks
            .iter()
            .find(|b| b.lines.contains(&l))
            .map_or(0..0, |b| self.lines[b.lines.start].chars.start..self.lines[b.lines.end - 1].chars.end)
    }
    /// The caret itself: a thin box at a place between letters.
    pub fn caret(&self, i: usize) -> Option<[Point; 2]> {
        let l = &self.lines.get(self.line_of(i.min(self.len().saturating_sub(1))))?;
        let c = self.chars.get(i.min(l.chars.end - 1))?;
        let x = if c.rtl { c.b } else { c.a };
        Some([l.at(x, l.lo), l.at(x, l.hi)])
    }
}

fn pieces(s: &Scene, visible: Rect) -> Vec<Piece> {
    let mut out: Vec<Piece> = vec![];
    let near = visible.inflate(1., 1.);
    let mut seen: FxHashMap<(char, i32, i32), (f64, f64)> = FxHashMap::default();
    for (i, g) in s.glyphs.iter().enumerate() {
        let i = i as u32;
        let t = s.str(g);
        if t.is_empty() {
            continue;
        }
        let sp = spot(s, i);
        let mid = g.p + sp.u * (sp.width / 2.) + across(sp.u) * (sp.size * 0.3);
        if !near.contains(mid) {
            continue;
        }
        // Vowel signs stand above or below the line but belong to it.
        if t.chars().all(is_mark)
            && let Some(p) = out.last_mut()
            && p.turn == sp.turn
            && (sp.perp - p.perp).abs() < 1.3 * p.size
            && sp.along > p.a0 - p.size
            && sp.along < p.a1 + p.size
        {
            p.glyphs.push(i);
            continue;
        }
        // Bold made by printing a word twice, a hair apart, is still one word.
        let ch = t.chars().next().unwrap_or(' ');
        if ch != ' ' {
            let q = (sp.size * 0.3).max(0.2);
            let (x, y) = ((sp.along / q).floor() as i32, (sp.perp / q).floor() as i32);
            let close = (sp.width * 0.3).min(sp.size * 0.12);
            let twin = (-1..=1).any(|dx| {
                (-1..=1).any(|dy| {
                    seen.get(&(ch, x + dx, y + dy))
                        .is_some_and(|(a, p)| (a - sp.along).abs() < close && (p - sp.perp).abs() < close)
                })
            });
            if twin {
                continue;
            }
            seen.insert((ch, x, y), (sp.along, sp.perp));
        }
        if let Some(p) = out.last_mut()
            && p.turn == sp.turn
            && (sp.perp - p.perp).abs() < 0.12 * sp.size.max(p.size)
            && (sp.size / p.size - 1.).abs() < 0.35
        {
            let ahead = sp.along - p.a1;
            let behind = p.a0 - (sp.along + sp.width);
            let ok = -0.7 * sp.size..1.0 * sp.size;
            if ok.contains(&ahead) || (ok.contains(&behind) && t.chars().any(|c| is_rtl(c) || c == ' ')) {
                p.glyphs.push(i);
                p.a0 = p.a0.min(sp.along);
                p.a1 = p.a1.max(sp.along + sp.width);
                continue;
            }
        }
        if t.trim().is_empty() {
            continue;
        }
        out.push(Piece {
            glyphs: vec![i],
            turn: sp.turn,
            a0: sp.along,
            a1: sp.along + sp.width,
            perp: sp.perp,
            size: sp.size,
            first: i,
        });
    }
    out
}

fn lines(mut pieces: Vec<Piece>) -> Vec<RawLine> {
    pieces.sort_by(|a, b| a.turn.cmp(&b.turn).then(b.perp.total_cmp(&a.perp)).then(a.a0.total_cmp(&b.a0)));
    let mut out: Vec<RawLine> = vec![];
    let mut open = 0;
    // Larger letters first inside each band, so that raised signs join the word they belong to.
    let mut late: Vec<Piece> = vec![];
    let tops: Vec<f64> = pieces.iter().map(|p| p.size).collect();
    let common = median(tops);
    let join = |out: &mut Vec<RawLine>, open: usize, p: Piece, loose: bool| -> Option<Piece> {
        let mut best: Option<(f64, usize)> = None;
        for (i, l) in out.iter().enumerate().skip(open) {
            if l.turn != p.turn {
                continue;
            }
            let big = l.size.max(p.size);
            let small = l.size.min(p.size);
            let dy = (l.perp - p.perp).abs();
            let same = dy < 0.25 * small || (loose && dy < 0.6 * big && small < 0.85 * big);
            if !same {
                continue;
            }
            let gap = if p.a0 >= l.a0 { p.a0 - l.a1 } else { l.a0 - p.a1 };
            let reach = if loose { 0.35 * big } else { 1.1 * big };
            if gap < reach && gap > -0.45 * (p.a1 - p.a0).min(l.a1 - l.a0) - 0.2 * big {
                let d = gap.abs() + dy;
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, i));
                }
            }
        }
        match best {
            Some((_, i)) => {
                let l = &mut out[i];
                l.glyphs.extend(&p.glyphs);
                l.a0 = l.a0.min(p.a0);
                l.a1 = l.a1.max(p.a1);
                if p.size > l.size {
                    l.size = p.size;
                    l.perp = p.perp;
                }
                l.first = l.first.min(p.first);
                None
            }
            None => Some(p),
        }
    };
    let new = |p: Piece| RawLine {
        glyphs: p.glyphs,
        turn: p.turn,
        a0: p.a0,
        a1: p.a1,
        perp: p.perp,
        size: p.size,
        first: p.first,
    };
    for p in pieces {
        while open < out.len()
            && (out[open].turn != p.turn || out[open].perp - p.perp > 3. * out[open].size.max(p.size))
        {
            open += 1;
        }
        if p.size < common * 0.8 && p.glyphs.len() < 12 {
            late.push(p);
            continue;
        }
        if let Some(p) = join(&mut out, open, p, false) {
            out.push(new(p));
        }
    }
    // Pieces of one line can meet only once what lies between them has been added.
    let mut again = true;
    let mut rounds = 0;
    while again && rounds < 4 {
        again = false;
        rounds += 1;
        out.sort_by(|a, b| a.turn.cmp(&b.turn).then(b.perp.total_cmp(&a.perp)).then(a.a0.total_cmp(&b.a0)));
        let mut i = 0;
        while i + 1 < out.len() {
            let (a, b) = (&out[i], &out[i + 1]);
            let big = a.size.max(b.size);
            if a.turn == b.turn
                && (a.perp - b.perp).abs() < 0.25 * a.size.min(b.size)
                && b.a0 - a.a1 < 1.1 * big
                && b.a0 - a.a1 > -0.3 * big
            {
                let b = out.remove(i + 1);
                let a = &mut out[i];
                a.glyphs.extend(b.glyphs);
                a.a1 = a.a1.max(b.a1);
                a.size = a.size.max(b.size);
                a.first = a.first.min(b.first);
                again = true;
            } else {
                i += 1;
            }
        }
    }
    for p in late {
        // Raised and lowered signs are at the size of their own line, or join a larger one.
        if let Some(p) = join(&mut out, 0, p, false)
            && let Some(p) = join(&mut out, 0, p, true)
        {
            out.push(new(p));
        }
    }
    out
}

/// Lines drawn on the page, as words see them that run in one direction.
#[derive(Default)]
struct Walls {
    /// Those that stand across the words: where along them, from what height, to what height.
    up: Vec<(f64, f64, f64)>,
    /// Those that run along the words: at what height, from where, to where.
    level: Vec<(f64, f64, f64)>,
}

impl Walls {
    fn new(s: &Scene, turn: i32) -> Self {
        let mut w = Self::default();
        if turn % 45 != 0 || s.rules.len() > 40_000 {
            return w;
        }
        let a = (turn as f64 * 2.).to_radians();
        let u = Vec2::new(a.cos().round(), a.sin().round());
        let v = across(u);
        for r in &s.rules {
            let (p, q) = (r.a.to_vec2(), r.b.to_vec2());
            let ((a0, h0), (a1, h1)) = ((p.dot(u), p.dot(v)), (q.dot(u), q.dot(v)));
            if (a0 - a1).abs() < 0.5 && (h0 - h1).abs() > 4. {
                w.up.push(((a0 + a1) / 2., h0.min(h1), h0.max(h1)));
            } else if (h0 - h1).abs() < 0.5 && (a0 - a1).abs() > 4. {
                w.level.push(((h0 + h1) / 2., a0.min(a1), a0.max(a1)));
            }
        }
        w.up.sort_by(|a, b| a.0.total_cmp(&b.0));
        w.level.sort_by(|a, b| a.0.total_cmp(&b.0));
        w
    }
    /// Where a line of words is crossed, between two places along it.
    fn cross(&self, l: &RawLine, from: f64, to: f64) -> impl Iterator<Item = f64> {
        let (lo, hi) = (l.perp + 0.1 * l.size, l.perp + 0.5 * l.size);
        let k = self.up.partition_point(|w| w.0 < from);
        self.up[k..].iter().take_while(move |w| w.0 <= to).filter(move |w| w.1 <= lo && w.2 >= hi).map(|w| w.0)
    }
    /// Does a line run between two lines of words, and further than the first of them, so that it
    /// is no underline?
    fn between(&self, a: &RawLine, b: &RawLine) -> bool {
        let (hi, lo) = (a.perp - 0.2 * a.size, b.perp + 0.62 * b.size);
        let (x0, x1) = (a.a0.max(b.a0), a.a1.min(b.a1));
        let k = self.level.partition_point(|w| w.0 < lo);
        self.level[k..].iter().take_while(|w| w.0 <= hi).any(|w| w.1 <= x0 + 1. && w.2 >= x1 - 1. && (w.1 < a.a0 - 3. || w.2 > a.a1 + 3.))
    }
}

/// The lines of a table part its cells, however near the words stand to them.
fn split(s: &Scene, w: &Walls, l: RawLine) -> Vec<RawLine> {
    let at: Vec<f64> = w.cross(&l, l.a0, l.a1).collect();
    if at.is_empty() {
        return vec![l];
    }
    let blank = |i: u32| s.str(&s.glyphs[i as usize]).trim().is_empty();
    let mut g: Vec<(u32, Spot)> = l.glyphs.iter().map(|i| (*i, spot(s, *i))).collect();
    g.sort_by(|a, b| a.1.along.total_cmp(&b.1.along));
    let mut parts: Vec<Vec<(u32, Spot)>> = vec![vec![]];
    let mut end: Option<f64> = None;
    for (i, p) in g {
        if !blank(i) {
            let near = 0.1 * l.size;
            if end.is_some_and(|e| p.along - e > 2. * near && at.iter().any(|x| *x > e - near && *x < p.along + near)) {
                parts.push(vec![]);
            }
            end = Some(end.map_or(p.along + p.width, |e| e.max(p.along + p.width)));
        }
        if let Some(v) = parts.last_mut() {
            v.push((i, p));
        }
    }
    // Boxes with one letter in each hold a name or a number that belongs together.
    let single = parts.iter().filter(|p| p.iter().filter(|g| !blank(g.0)).count() < 2).count();
    if parts.len() < 2 || parts.len() > 2 && single * 2 > parts.len() {
        return vec![l];
    }
    let one = |p: Vec<(u32, Spot)>| {
        let seen = || p.iter().filter(|g| !blank(g.0)).map(|g| &g.1);
        let main = seen().max_by(|a, b| a.size.total_cmp(&b.size));
        RawLine {
            turn: l.turn,
            a0: seen().map(|g| g.along).fold(f64::MAX, f64::min),
            a1: seen().map(|g| g.along + g.width).fold(f64::MIN, f64::max),
            perp: main.map_or(l.perp, |g| g.perp),
            size: main.map_or(l.size, |g| g.size),
            first: p.iter().map(|g| g.0).min().unwrap_or(l.first),
            glyphs: p.iter().map(|g| g.0).collect(),
        }
    };
    parts.into_iter().map(one).collect()
}

/// A bullet or a number standing in front of its line belongs to that line.
fn tie_bullets(s: &Scene, walls: &FxHashMap<i32, Walls>, v: &mut Vec<RawLine>) {
    let mut i = 0;
    while i < v.len() {
        let l = &v[i];
        let alone = l.glyphs.len() <= 6 && {
            let mut g = l.glyphs.clone();
            g.sort_by(|a, b| s.glyphs[*a as usize].p.x.total_cmp(&s.glyphs[*b as usize].p.x));
            let t: String = g.iter().map(|g| s.str(&s.glyphs[*g as usize])).collect();
            is_bullet(t.trim())
        };
        if alone {
            let mate = (0..v.len())
                .filter(|k| {
                    let m = &v[*k];
                    let gap = if m.a0 > l.a0 { m.a0 - l.a1 } else { l.a0 - m.a1 };
                    *k != i
                        && m.turn == l.turn
                        && (m.perp - l.perp).abs() < 0.3 * l.size.max(m.size)
                        && gap > -0.1 * l.size
                        && gap < 5. * l.size.max(m.size)
                        && walls[&l.turn].cross(l, l.a1.min(m.a1), l.a0.max(m.a0)).next().is_none()
                })
                .min_by(|a, b| (v[*a].a0 - l.a1).abs().total_cmp(&(v[*b].a0 - l.a1).abs()));
            if let Some(k) = mate {
                let l = v.remove(i);
                let k = if k > i { k - 1 } else { k };
                let m = &mut v[k];
                m.glyphs.extend(l.glyphs);
                m.a0 = m.a0.min(l.a0);
                m.a1 = m.a1.max(l.a1);
                m.first = m.first.min(l.first);
                continue;
            }
        }
        i += 1;
    }
}

/// `•`, `–`, `3.`, `b)`, `(iv)` and the like.
pub fn is_bullet(t: &str) -> bool {
    let mut c = t.chars();
    match (c.next(), c.next()) {
        (Some(c), None) => "•◦▪▫●○■□◆◇‣⁃∙·–—-*✓✔➢➤►▶\u{f0b7}\u{f0a7}\u{fffd}".contains(c),
        (Some(_), Some(_)) if t.len() <= 6 => {
            let core = t.trim_start_matches('(').trim_end_matches([')', '.', ':']);
            core.len() < t.len()
                && !core.is_empty()
                && (core.chars().all(|c| c.is_ascii_digit() || c == '.')
                    || core.chars().all(|c| "ivxIVX".contains(c))
                    || (core.len() == 1 && core.chars().all(|c| c.is_alphabetic())))
        }
        _ => false,
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.;
    }
    let m = v.len() / 2;
    *v.select_nth_unstable_by(m, f64::total_cmp).1
}

struct Spell {
    letters: Vec<Letter>,
    rtl: bool,
    lo: f64,
    hi: f64,
    u: Vec2,
}

/// Put the letters of a line in order and add the spaces that were only gaps.
fn spell(s: &Scene, l: &RawLine) -> Spell {
    let of = |i: &u32| s.str(&s.glyphs[*i as usize]);
    let (marks, plain): (Vec<u32>, Vec<u32>) = l.glyphs.iter().partition(|i| of(i).chars().all(is_mark));
    let (marks, plain) = if plain.is_empty() { (vec![], marks) } else { (marks, plain) };
    let mut v: Vec<(u32, Spot)> = plain.iter().map(|i| (*i, spot(s, *i))).collect();
    v.sort_by(|a, b| a.1.along.total_cmp(&b.1.along));
    let u = v[0].1.u;
    let mut gaps: Vec<f64> = vec![];
    for w in v.windows(2) {
        let g = w[1].1.along - w[0].1.along - w[0].1.width;
        if g > 0. {
            gaps.push(g);
        }
    }
    // Letter-spaced headings have an even gap everywhere; only larger ones part words.
    let even = if gaps.len() >= 4 && gaps.len() * 10 > v.len() * 7 {
        let m = median(gaps);
        if m > 0.06 * l.size { m } else { 0. }
    } else {
        0.
    };
    let (mut lo, mut hi) = (0f64, 0f64);
    let mut out: Vec<Letter> = Vec::with_capacity(v.len() + 8);
    let mut end: Option<f64> = None;
    for (i, sp) in &v {
        let g = &s.glyphs[*i as usize];
        let r = &s.runs[g.run as usize];
        let f = &s.fonts[r.font as usize];
        let dy = sp.perp - l.perp;
        lo = lo.min(dy + f.descent as f64 * sp.size);
        hi = hi.max(dy + f.ascent as f64 * sp.size);
        let t = s.str(g);
        if let Some(e) = end {
            let gap = sp.along - e;
            let blank = out.last().is_some_and(|c| c.ch == ' ') || t.starts_with(' ');
            let thin = (0.55 * f.space as f64).clamp(0.12, 0.22);
            let cjk = t.chars().next().is_some_and(is_cjk) && out.last().is_some_and(|c| is_cjk(c.ch));
            if !blank && !cjk && gap - even > thin * sp.size {
                out.push(Letter { ch: ' ', glyph: MADE, a: e as f32, b: sp.along as f32, rtl: false });
            }
        }
        let n = t.chars().count().max(1) as f64;
        let w = sp.width.max(0.) / n;
        let rtl = t.chars().any(is_rtl);
        for (k, ch) in t.chars().enumerate() {
            // The letters of a joined pair run the way the script does.
            let k = if rtl { n - 1. - k as f64 } else { k as f64 };
            out.push(Letter {
                ch,
                glyph: *i,
                a: (sp.along + w * k) as f32,
                b: (sp.along + w * (k + 1.)) as f32,
                rtl: false,
            });
        }
        end = Some(end.map_or(sp.along + sp.width, |e| e.max(sp.along + sp.width)));
    }
    while out.last().is_some_and(|c| c.ch == ' ') {
        out.pop();
    }
    let lead = out.iter().take_while(|c| c.ch == ' ').count();
    out.drain(..lead);
    let rtl = to_logical(&mut out);
    for m in marks {
        let sp = spot(s, m);
        let x = (sp.along + sp.width / 2.) as f32;
        let best = out
            .iter()
            .enumerate()
            .filter(|(_, c)| c.glyph != MADE && !is_mark(c.ch))
            .min_by(|a, b| ((a.1.a + a.1.b) / 2. - x).abs().total_cmp(&((b.1.a + b.1.b) / 2. - x).abs()));
        if let Some((mut i, c)) = best {
            let c = *c;
            i += 1;
            while out.get(i).is_some_and(|c| is_mark(c.ch)) {
                i += 1;
            }
            let t: Vec<Letter> = of(&m).chars().map(|ch| Letter { ch, glyph: m, ..c }).collect();
            out.splice(i..i, t);
        }
    }
    Spell { letters: out, rtl, lo, hi, u }
}

/// Letters stand from left to right as seen; put them in the order they are read.
fn to_logical(v: &mut Vec<Letter>) -> bool {
    if !v.iter().any(|c| is_rtl(c.ch)) {
        return false;
    }
    let (r, l) = scripts(v);
    in_order(v, r * 2 >= l)
}

/// How many letters run from the right, and from the left.
fn scripts(v: &[Letter]) -> (usize, usize) {
    let r = v.iter().filter(|c| is_rtl(c.ch) && !is_mark(c.ch)).count();
    (r, v.iter().filter(|c| is_ltr(c.ch)).count())
}

/// The same, when it is known whether the text around it runs from the right.
fn in_order(v: &mut Vec<Letter>, base: bool) -> bool {
    // Each letter's own direction; signs and spaces take that of what surrounds them.
    let own: Vec<Option<bool>> = v
        .iter()
        .map(|c| {
            if is_rtl(c.ch) {
                Some(true)
            } else if is_ltr(c.ch) || c.ch.is_numeric() {
                Some(false)
            } else {
                None
            }
        })
        .collect();
    let mut dir = vec![base; v.len()];
    let mut i = 0;
    while i < v.len() {
        if let Some(d) = own[i] {
            dir[i] = d;
            i += 1;
            continue;
        }
        let s = i;
        while i < v.len() && own[i].is_none() {
            i += 1;
        }
        let before = s.checked_sub(1).and_then(|k| own[k]);
        let after = own.get(i).copied().flatten();
        let digit = |k: Option<usize>| k.and_then(|k| v.get(k)).is_some_and(|c| c.ch.is_numeric());
        let d = match (before, after) {
            (Some(a), Some(b)) if a == b => a,
            // 1,234.50 and 12/24 stay together.
            _ if digit(s.checked_sub(1)) && digit(Some(i)) && i - s == 1 => false,
            _ => base,
        };
        dir[s..i].iter_mut().for_each(|x| *x = d);
    }
    // A bracket goes with the words that its partner stands in: APPLE (2024) stays together.
    let pair = |a: char, b: char| matches!((a, b), ('(', ')') | ('[', ']') | ('{', '}'));
    let mut i = 0;
    while base && i < v.len() {
        if dir[i] {
            i += 1;
            continue;
        }
        let s = i;
        let (mut open, mut shut) = (vec![], None);
        while i < v.len() && !dir[i] {
            match v[i].ch {
                c @ ('(' | '[' | '{') => open.push(c),
                c @ (')' | ']' | '}') => {
                    if open.last().is_some_and(|o| pair(*o, c)) {
                        open.pop();
                    } else if shut.is_none() {
                        shut = Some(c);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        if open.last().is_some_and(|o| v.get(i).is_some_and(|n| pair(*o, n.ch))) {
            dir[i] = false;
            i = s;
        } else if shut.is_some_and(|c| s > 0 && pair(v[s - 1].ch, c)) {
            dir[s - 1] = false;
            i = s - 1;
        }
    }
    let old = std::mem::take(v);
    let mut runs: Vec<(bool, Vec<Letter>)> = vec![];
    for (mut c, d) in old.into_iter().zip(dir) {
        c.rtl = d;
        match runs.last_mut() {
            Some(r) if r.0 == d => r.1.push(c),
            _ => runs.push((d, vec![c])),
        }
    }
    if base {
        runs.reverse();
    }
    for (d, mut r) in runs {
        if d {
            // Keep the marks after the letter they sit on, and pairs of joined letters together.
            r.reverse();
            let mut k = 0;
            while k < r.len() {
                let mut e = k + 1;
                while e < r.len() && r[e].glyph == r[k].glyph && r[k].glyph != MADE {
                    e += 1;
                }
                if e - k > 1 {
                    let mut part: Vec<Letter> = r[k..e].to_vec();
                    part.sort_by(|a, b| b.a.total_cmp(&a.a));
                    r.splice(k..e, part);
                }
                k = e;
            }
            r.iter_mut().for_each(|c| c.ch = mirror(c.ch));
        }
        v.extend(r);
    }
    base
}

struct Para {
    lines: Vec<usize>,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    size: f64,
    turn: i32,
    first: u32,
    letters: usize,
}

/// Gather lines (sorted from the top) into paragraphs.
fn paragraphs(s: &Scene, walls: &FxHashMap<i32, Walls>, raw: &[(RawLine, Spell)]) -> Vec<Vec<usize>> {
    let n = raw.len();
    let bold: Vec<bool> = raw
        .iter()
        .map(|(_, sp)| {
            let mut b = (0, 0);
            for c in sp.letters.iter().filter(|c| c.glyph != MADE && c.ch != ' ') {
                let r = &s.runs[s.glyphs[c.glyph as usize].run as usize];
                if s.fonts[r.font as usize].bold { b.0 += 1 } else { b.1 += 1 }
            }
            b.0 > b.1
        })
        .collect();
    let head = |i: usize| -> bool {
        // The line begins with a bullet or a number.
        let t: String = raw[i].1.letters.iter().take(7).map(|c| c.ch).collect();
        t.split(' ').next().is_some_and(is_bullet)
    };
    let mut below: Vec<Option<(usize, f64)>> = vec![None; n];
    let mut above: Vec<Option<(usize, f64)>> = vec![None; n];
    for i in 0..n {
        let a = &raw[i].0;
        for (j, (b, _)) in raw.iter().enumerate().skip(i + 1) {
            if b.turn != a.turn {
                break;
            }
            let d = a.perp - b.perp;
            let big = a.size.max(b.size);
            if d > 2.2 * big {
                break;
            }
            let over = a.a1.min(b.a1) - a.a0.max(b.a0);
            if d < 0.45 * big || over < 0.3 * (a.a1 - a.a0).min(b.a1 - b.a0) {
                continue;
            }
            if below[i].is_none_or(|(_, e)| d < e) {
                below[i] = Some((j, d));
            }
            if above[j].is_none_or(|(_, e)| d < e) {
                above[j] = Some((i, d));
            }
        }
    }
    let mut next: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        let Some((j, d)) = below[i] else { continue };
        let (a, b) = (&raw[i].0, &raw[j].0);
        let big = a.size.max(b.size);
        let near = |o: Option<(usize, f64)>, k: usize| {
            o.filter(|(m, _)| (raw[*m].0.size / raw[k].0.size - 1.).abs() < 0.15).is_none_or(|(_, e)| d <= 1.18 * e)
        };
        let left = (a.a0 - b.a0).abs();
        let right = (a.a1 - b.a1).abs();
        let mid = ((a.a0 + a.a1) - (b.a0 + b.a1)).abs() / 2.;
        // A first line set in further than the lines around it opens a paragraph.
        let inset = |k: usize| {
            let l = &raw[k].0;
            let after = below[k].map(|(m, _)| l.a0 - raw[m].0.a0);
            !raw[k].1.rtl && after.is_some_and(|v| v > 0.8 * big && v < 6. * big)
        };
        let ok = above[j].is_some_and(|(k, _)| k == i)
            && a.size.min(b.size) / big > 0.85
            && bold[i] == bold[j]
            && near(below[j], j)
            && near(above[i], i)
            && left.min(right).min(mid) < 4. * big
            && !(b.a0 - a.a0 > 0.8 * big && inset(j))
            && !head(j)
            && !walls[&a.turn].between(a, b);
        if ok {
            next[i] = Some(j);
        }
    }
    let mut has_prev = vec![false; n];
    next.iter().flatten().for_each(|j| has_prev[*j] = true);
    (0..n)
        .filter(|i| !has_prev[*i])
        .map(|i| {
            let mut v = vec![i];
            let mut at = i;
            while let Some(j) = next[at] {
                v.push(j);
                at = j;
            }
            v
        })
        .collect()
}

fn layout(s: &Scene, walls: &FxHashMap<i32, Walls>, raw: Vec<RawLine>) -> PageText {
    let mut raw: Vec<(RawLine, Spell)> = raw
        .into_iter()
        .map(|l| {
            let sp = spell(s, &l);
            (l, sp)
        })
        .filter(|l| !l.1.letters.is_empty())
        .collect();
    raw.sort_by(|a, b| a.0.turn.cmp(&b.0.turn).then(b.0.perp.total_cmp(&a.0.perp)).then(a.0.a0.total_cmp(&b.0.a0)));
    let mut paras: Vec<Para> = vec![];
    for set in paragraphs(s, walls, &raw) {
        // A line of an Arabic paragraph may hold nothing but a foreign name and a full stop.
        let (r, l) = set.iter().map(|i| scripts(&raw[*i].1.letters)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        if r > 0 && r * 2 >= l {
            for i in &set {
                let sp = &mut raw[*i].1;
                if !sp.rtl && scripts(&sp.letters).0 == 0 {
                    sp.rtl = in_order(&mut sp.letters, true);
                }
            }
        }
        let ls = || set.iter().map(|i| &raw[*i]);
        paras.push(Para {
            x0: ls().map(|l| l.0.a0).fold(f64::MAX, f64::min),
            x1: ls().map(|l| l.0.a1).fold(f64::MIN, f64::max),
            y0: ls().map(|l| l.0.perp + l.1.lo).fold(f64::MAX, f64::min),
            y1: ls().map(|l| l.0.perp + l.1.hi).fold(f64::MIN, f64::max),
            size: raw[set[0]].0.size,
            turn: raw[set[0]].0.turn,
            first: ls().map(|l| l.0.first).min().unwrap_or(0),
            letters: ls().map(|l| l.1.letters.len()).sum(),
            lines: set,
        });
    }
    // Reading order, one direction of writing at a time, the commonest first.
    let mut turns: Vec<(i32, usize)> = vec![];
    for p in &paras {
        match turns.iter_mut().find(|t| t.0 == p.turn) {
            Some(t) => t.1 += p.letters,
            None => turns.push((p.turn, p.letters)),
        }
    }
    turns.sort_by_key(|t| std::cmp::Reverse(t.1));
    let rtl_page = raw.iter().filter(|l| l.1.rtl).count() * 2 > raw.len();
    let mut order: Vec<usize> = vec![];
    for (t, _) in &turns {
        let set: Vec<usize> = (0..paras.len()).filter(|i| paras[*i].turn == *t).collect();
        cut_up(&paras, &raw, set, rtl_page, &mut order, 0);
    }
    // Write it all down.
    let mut out = PageText::default();
    for k in order {
        let p = &paras[k];
        let l0 = out.lines.len();
        let mut bbox: Option<Rect> = None;
        for i in &p.lines {
            let (l, sp) = &mut raw[*i];
            let start = out.chars.len();
            out.chars.append(&mut sp.letters);
            let end = out.chars.last().map_or(0., |c| c.b);
            out.chars.push(Letter { ch: '\n', glyph: MADE, a: end, b: end, rtl: false });
            let up = across(sp.u);
            let line = Line {
                chars: start..out.chars.len(),
                base: (up * l.perp).to_point(),
                dir: sp.u,
                up,
                lo: sp.lo as f32,
                hi: sp.hi as f32,
                size: l.size as f32,
                rtl: sp.rtl,
            };
            for q in line.quad(l.a0 as f32, l.a1 as f32) {
                bbox = Some(match bbox {
                    Some(b) => b.union_pt(q),
                    None => Rect::from_points(q, q),
                });
            }
            out.lines.push(line);
        }
        out.blocks.push(Block { lines: l0..out.lines.len(), bbox: bbox.unwrap_or_default() });
    }
    out
}

/// Cut a page along its white gaps, again and again, to find the reading order.
fn cut_up(p: &[Para], raw: &[(RawLine, Spell)], mut set: Vec<usize>, rtl: bool, out: &mut Vec<usize>, depth: u32) {
    if set.len() <= 1 || depth > 60 {
        set.sort_by_key(|i| p[*i].first);
        out.extend(set);
        return;
    }
    let size = median(set.iter().map(|i| p[*i].size).collect());
    // The widest gap between columns, and the widest between rows.
    let widest = |set: &mut Vec<usize>, a: &dyn Fn(&Para) -> f64, b: &dyn Fn(&Para) -> f64| -> Option<(f64, f64)> {
        set.sort_by(|i, j| a(&p[*i]).total_cmp(&a(&p[*j])));
        let mut end = b(&p[set[0]]);
        let mut best: Option<(f64, f64)> = None;
        for i in &set[1..] {
            let g = a(&p[*i]) - end;
            if g > 0.05 * size && best.is_none_or(|b| g > b.0) {
                best = Some((g, end + g / 2.));
            }
            end = end.max(b(&p[*i]));
        }
        best
    };
    let col = widest(&mut set, &|p| p.x0, &|p| p.x1);
    let row = widest(&mut set, &|p| p.y0, &|p| p.y1);
    let column_like = col.is_some_and(|(g, at)| {
        if g < 0.7 * size {
            return false;
        }
        let side = |left: bool| -> Vec<&RawLine> {
            set.iter()
                .filter(|i| (p[**i].x1 <= at) == left)
                .flat_map(|i| p[*i].lines.iter().map(|l| &raw[*l].0))
                .collect()
        };
        let (l, r) = (side(true), side(false));
        if l.len() < 2 || r.len() < 2 {
            return row.is_none();
        }
        // Cells of a table stand on the same lines and are short.
        let level = |a: &[&RawLine], b: &[&RawLine]| {
            a.iter().filter(|x| b.iter().any(|y| (x.perp - y.perp).abs() < 0.25 * x.size)).count() as f64
                / a.len() as f64
        };
        let long = |a: &[&RawLine]| a.iter().map(|x| (x.a1 - x.a0) / x.size).sum::<f64>() / a.len() as f64;
        let table = level(&l, &r).max(level(&r, &l)) > 0.7 && long(&l).min(long(&r)) < 9.;
        !table
    });
    let (split, at): (fn(&Para, f64) -> bool, f64) = match (col, row) {
        (Some((_, at)), _) if column_like => (|p, at| p.x1 <= at, at),
        (_, Some((_, at))) => (|p, at| p.y0 >= at, at),
        (Some((_, at)), None) => (|p, at| p.x1 <= at, at),
        (None, None) => {
            // Boxes overlap: trust the order in which they were drawn.
            set.sort_by_key(|i| p[*i].first);
            out.extend(set);
            return;
        }
    };
    let by_column = column_like || row.is_none();
    let (mut a, mut b): (Vec<usize>, Vec<usize>) = set.iter().partition(|i| split(&p[**i], at));
    if by_column && rtl {
        std::mem::swap(&mut a, &mut b);
    }
    if a.is_empty() || b.is_empty() {
        let mut all = a;
        all.extend(b);
        all.sort_by_key(|i| p[*i].first);
        out.extend(all);
        return;
    }
    cut_up(p, raw, a, rtl, out, depth + 1);
    cut_up(p, raw, b, rtl, out, depth + 1);
}
