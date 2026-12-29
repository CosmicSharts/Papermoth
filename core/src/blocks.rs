//! Changing the words of a page: a paragraph is opened, edited, and put back.
//!
//! Lines that do not change keep every letter where it was. Lines that do are broken and set anew
//! in the same fonts, and the rest of the paragraph makes room for them.

use crate::content::Scene;
use crate::doc::Doc;
use crate::edit::Editor;
use crate::fonts::{Align, Font, Own, Stretch, ins, library, library_ready, num, shape_piece};
use crate::obj::*;
use crate::render::{Paint, Painter, Tile};
use crate::script::{is_cjk, is_mark, is_rtl};
use crate::text::{MADE, PageText};
use kurbo::{Affine, Point, Rect, Vec2};
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;
use std::sync::Arc;

/// How letters of a paragraph look.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// For letters that are typed.
    pub font: Font,
    /// The font of the page (in `Scene::fonts`) in which letters were drawn, while it is kept.
    own: Option<u16>,
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// Height of the font in points.
    pub size: f64,
    /// Width against height, 1 for normal letters.
    wide: f64,
    /// Slant of upright letters.
    lean: f64,
    /// Space added after each letter, for a size of 1.
    pub gap: f64,
    /// Above the line, in points.
    rise: f64,
    pub color: [f32; 3],
    /// Instructions that set just this color, and the stream they are for.
    ink: Option<(u16, Vec<u8>)>,
    mode: u8,
    /// Width of a space in points.
    space: f64,
}

impl Look {
    /// Another font. Letters that are there are drawn anew with it.
    pub fn set_font(&mut self, family: &str, bold: bool, italic: bool) {
        self.family = family.into();
        (self.bold, self.italic) = (bold, italic);
        self.font = Font::pick(family, bold, italic);
        self.own = None;
        self.wide = 1.;
        self.lean = 0.;
        self.space = self.size * 0.26;
    }
    /// The family that new letters come from.
    pub fn like(&self) -> String {
        match &self.font {
            Font::Own(o) => o.like.as_ref().map_or("Helvetica".into(), Font::name),
            f => f.name(),
        }
    }
    /// The name for a menu: `Arial`, not `ArialMT`.
    pub fn shown_name(&self) -> String {
        let n = self.family.split(['-', ',']).next().unwrap_or(&self.family);
        let n = n.trim_end_matches("MT").trim_end_matches("PS");
        let mut out = String::new();
        for (i, c) in n.char_indices() {
            if i > 0 && c.is_uppercase() && out.chars().last().is_some_and(char::is_lowercase) {
                out.push(' ');
            }
            out.push(c);
        }
        if out.is_empty() { self.like() } else { out }
    }
    pub fn set_color(&mut self, c: [f32; 3]) {
        self.color = c;
        self.ink = None;
    }
    pub fn set_size(&mut self, s: f64) {
        let k = s / self.size;
        self.size = s;
        self.space *= k;
        self.rise *= k;
    }
}

/// One letter of the text being edited.
#[derive(Clone, Debug, PartialEq)]
struct Unit {
    c: char,
    look: u16,
    /// Its number among the letters as they were.
    was: Option<u32>,
}

/// A letter as it was.
#[derive(Clone, Debug)]
struct Orig {
    glyph: Option<u32>,
    /// Which letter of a joined pair or triple it is, and of how many.
    part: u8,
    of: u8,
    x0: f64,
    x1: f64,
    /// Where it was drawn from; `y` counts down from the base line.
    at: Point,
    line: u32,
    look: u16,
}

#[derive(Clone, Debug)]
struct Old {
    units: Range<usize>,
    y: f64,
    x0: f64,
    x1: f64,
    /// It begins a paragraph.
    first: bool,
    /// It ends a paragraph.
    hard: bool,
}

#[derive(Clone, Debug)]
enum What {
    Old { glyph: u32 },
    New { text: String, parts: Vec<Stretch> },
}
#[derive(Clone, Debug)]
struct Put {
    look: u16,
    x: f64,
    y: f64,
    what: What,
}

/// One line as it stands now.
#[derive(Clone, Debug)]
pub struct Row {
    units: Range<usize>,
    next: usize,
    /// Base line, counted from the top of the paragraph.
    pub y: f64,
    /// Left and right edge of each letter.
    edges: Vec<(f64, f64)>,
    puts: Vec<Put>,
    /// The line it is, unchanged, and how far it moved down.
    kept: Option<(usize, f64)>,
    hard: bool,
    pub rtl: bool,
    x0: f64,
    size: f64,
}

/// A paragraph (or a few that belong together) opened for editing.
#[derive(Clone)]
pub struct Block {
    pub page: Id,
    /// From the paragraph (points, y down from its top left) to the page.
    pub m: Affine,
    pub text: String,
    units: Vec<Unit>,
    pub looks: Vec<Look>,
    pub align: Align,
    /// Lines are broken at this width; without limit for single lines.
    pub width: f64,
    pub lead: f64,
    pub rows: Vec<Row>,
    lines: Vec<Old>,
    orig: Vec<Orig>,
    scene: Arc<Scene>,
    stream: u16,
    moved: bool,
    /// Its box was pulled or moved.
    boxed: bool,
    /// Its box was given a width of its own.
    sized: bool,
    /// Height of the box, where it is larger than the words need.
    room: f64,
    past: FxHashMap<String, Vec<Unit>>,
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

impl Block {
    /// Open a paragraph of a page. `None` for words that cannot be edited this way, such as
    /// those that run from top to bottom.
    pub fn open(doc: &Doc, painter: &mut Painter, page: Id, t: &PageText, scene: &Arc<Scene>, which: usize) -> Option<Self> {
        let b = t.blocks.get(which)?;
        let l0 = t.lines.get(b.lines.start)?;
        let (dir, up) = (l0.dir, l0.up);
        let along = |p: Point| p.to_vec2().dot(dir);
        let high = |p: Point| p.to_vec2().dot(up);
        let mut left = f64::MAX;
        for l in &t.lines[b.lines.clone()] {
            for c in t.chars[l.chars.clone()].iter().filter(|c| c.glyph != MADE) {
                left = left.min(along(l.base) + c.a as f64);
                let r = &scene.runs[scene.glyphs[c.glyph as usize].run as usize];
                if scene.fonts[r.font as usize].vertical {
                    return None;
                }
            }
        }
        if left == f64::MAX {
            return None;
        }
        let top = high(l0.base) + l0.hi as f64;
        let o = dir * left + up * top;
        let m = Affine::new([dir.x, dir.y, -up.x, -up.y, o.x, o.y]);
        let inv = m.inverse();
        let mut me = Self {
            page,
            m,
            text: String::new(),
            units: vec![],
            looks: vec![],
            align: Align::Left,
            width: f64::INFINITY,
            lead: 0.,
            rows: vec![],
            lines: vec![],
            orig: vec![],
            scene: scene.clone(),
            stream: 0,
            moved: false,
            boxed: false,
            sized: false,
            room: 0.,
            past: Default::default(),
        };
        let mut owns: FxHashMap<u16, Arc<Own>> = FxHashMap::default();
        let mut data: FxHashMap<u16, Vec<u8>> = FxHashMap::default();
        let mut spaces: Vec<Vec<(f64, bool)>> = vec![];
        let n = b.lines.len();
        for (k, li) in b.lines.clone().enumerate() {
            let l = &t.lines[li];
            let shift = along(l.base) - left;
            let y = top - high(l.base);
            let from = me.orig.len();
            let mut chars = &t.chars[l.chars.clone()];
            while let Some((c, rest)) = chars.split_last()
                && (c.ch == '\n' || c.glyph == MADE)
            {
                chars = rest;
            }
            for c in chars {
                let (x0, x1) = (shift + c.a as f64, shift + c.b as f64);
                if c.glyph == MADE {
                    let look = me.orig.last().map_or(0, |o| o.look);
                    me.orig.push(Orig { glyph: None, part: 0, of: 1, x0, x1, at: Point::new(x0, 0.), line: k as u32, look });
                    continue;
                }
                let g = &scene.glyphs[c.glyph as usize];
                let r = &scene.runs[g.run as usize];
                let p = inv * g.p;
                let size = r.up.hypot().max(0.01);
                let rise = if (p.y - y).abs() < 0.04 * size { 0. } else { ((y - p.y) * 100.).round() / 100. };
                let ink = data
                    .entry(r.stream)
                    .or_insert_with(|| match scene.sources[r.stream as usize].id {
                        Some(id) if r.stream > 0 => doc.data(id).unwrap_or_default(),
                        _ => doc.page_content(page),
                    });
                let (a, b) = &r.ink;
                let mut set = vec![];
                for q in [a, b] {
                    if let Some(s) = ink.get(q.start as usize..q.end as usize).filter(|s| !s.is_empty()) {
                        set.extend(s);
                        set.push(b'\n');
                    }
                }
                let info = &scene.fonts[r.font as usize];
                let own = owns.entry(r.font).or_insert_with(|| painter.own_font(doc, page, scene, r.font)).clone();
                let new = Look {
                    font: Font::Own(own),
                    own: Some(r.font),
                    family: info.name.clone(),
                    bold: info.bold,
                    italic: info.italic,
                    size: (size * 1000.).round() / 1000.,
                    wide: ((r.right.hypot() / size) * 10000.).round() / 10000.,
                    lean: ((r.up.dot(dir) / size) * 1000.).round() / 1000.,
                    gap: if r.ts.size != 0. { r.ts.char_gap / r.ts.size } else { 0. },
                    rise,
                    color: r.fill.map(|c| c as f32 / 255.),
                    ink: (!set.is_empty()).then_some((r.stream, set)),
                    mode: r.ts.mode,
                    space: 0.,
                };
                let look = me.looks.iter().position(|l| *l == new).unwrap_or_else(|| {
                    me.looks.push(new);
                    spaces.push(vec![]);
                    me.looks.len() - 1
                }) as u16;
                if me.orig.is_empty() {
                    me.stream = r.stream;
                }
                let part = match me.orig.last() {
                    Some(o) if o.glyph == Some(c.glyph) && me.orig.len() > from => o.part + 1,
                    _ => 0,
                };
                me.orig.push(Orig {
                    glyph: Some(c.glyph),
                    part,
                    of: 1,
                    x0,
                    x1,
                    at: Point::new(p.x, p.y - y),
                    line: k as u32,
                    look,
                });
                let e = me.orig.len();
                for o in &mut me.orig[e - 1 - part as usize..] {
                    o.of = part + 1;
                }
            }
            // A first letter that was only a gap takes the look of what follows.
            let end = me.orig.len();
            if end == from {
                continue;
            }
            for o in &me.orig[from..end] {
                me.units.push(Unit { c: ' ', look: o.look, was: Some(me.units.len() as u32) });
            }
            for (u, c) in me.units[from..].iter_mut().zip(chars) {
                u.c = c.ch;
            }
            let (x0, x1) = me.orig[from..end].iter().fold((f64::MAX, f64::MIN), |a, o| (a.0.min(o.x0), a.1.max(o.x1)));
            let last = k + 1 == n;
            let hard = last || t.ends_early(li, b) || {
                let next = &t.lines[li + 1];
                let w: String = t.chars[next.chars.clone()].iter().map(|c| c.ch).take_while(|c| *c != ' ').collect();
                crate::text::is_bullet(w.trim())
            };
            let first = me.lines.last().is_none_or(|l: &Old| l.hard);
            me.lines.push(Old { units: from..end, y, x0, x1, first, hard });
            if last {
                continue;
            }
            let tail = me.units[end - 1].c;
            let small = t.chars.get(t.lines[li + 1].chars.start).is_some_and(|c| c.ch.is_lowercase());
            let join = if hard {
                Some('\n')
            } else if tail == ' ' || is_cjk(tail) || tail == '\u{ad}' || tail == '-' && small {
                None
            } else {
                Some(' ')
            };
            if let Some(c) = join {
                let look = me.orig[end - 1].look;
                me.orig.push(Orig { glyph: None, part: 0, of: 1, x0: x1, x1, at: Point::new(x1, 0.), line: k as u32, look });
                me.units.push(Unit { c, look, was: Some(end as u32) });
            }
        }
        if me.lines.is_empty() {
            return None;
        }
        me.shape_of_lines(l0.rtl);
        // How wide spaces are, from lines that were not stretched.
        for (i, u) in me.units.iter().enumerate() {
            let o = &me.orig[i];
            let l = &me.lines.iter().find(|l| l.units.contains(&i));
            if u.c == ' ' && let Some(l) = l && o.x1 > o.x0 {
                spaces[o.look as usize].push((o.x1 - o.x0, me.align != Align::Justify || l.hard));
            }
        }
        for (l, s) in me.looks.iter_mut().zip(spaces) {
            let own = match &l.font {
                Font::Own(o) => o.codes.get(&' ').map(|c| (c.2 + l.gap) * l.size * l.wide),
                _ => None,
            };
            let free = median(s.iter().filter(|s| s.1).map(|s| s.0).collect());
            let all = median(s.iter().map(|s| s.0).collect());
            l.space = free.or(own).or(all).unwrap_or(l.size * l.wide * 0.26).clamp(l.size * 0.08, l.size * 1.2);
        }
        me.text = me.units.iter().map(|u| u.c).collect();
        me.lay();
        Some(me)
    }

    fn shape_of_lines(&mut self, rtl: bool) {
        let size = self.looks.iter().map(|l| l.size).fold(0., f64::max);
        let v = &self.lines;
        let same = |f: &dyn Fn(&Old) -> f64, w: &dyn Fn(&Old) -> bool| {
            let x: Vec<f64> = v.iter().filter(|l| w(l)).map(f).collect();
            let (a, b) = x.iter().fold((f64::MAX, f64::MIN), |a, x| (a.0.min(*x), a.1.max(*x)));
            x.len() > 1 && b - a < size * 0.35
        };
        let soft = v.iter().filter(|l| !l.hard).count();
        let left = same(&|l| l.x0, &|l| !l.first) || same(&|l| l.x0, &|_| true);
        let right = same(&|l| l.x1, &|l| !l.hard) || same(&|l| l.x1, &|_| true);
        let center = same(&|l| (l.x0 + l.x1) / 2., &|_| true);
        self.align = if v.len() == 1 {
            if rtl { Align::Right } else { Align::Left }
        } else if soft >= 2 && left && same(&|l| l.x1, &|l| !l.hard) && !(rtl && !right) {
            Align::Justify
        } else if left && !rtl {
            Align::Left
        } else if right && rtl {
            Align::Right
        } else if center {
            Align::Center
        } else if right {
            Align::Right
        } else {
            Align::Left
        };
        let far = v.iter().map(|l| l.x1).fold(0., f64::max);
        self.width = if soft > 0 { far } else { f64::INFINITY };
        let gaps = |all: bool| median(v.windows(2).filter(|w| all || !w[0].hard).map(|w| w[1].y - w[0].y).filter(|d| *d > 0.).collect());
        self.lead = gaps(false).or_else(|| gaps(true)).unwrap_or(size * 1.2);
    }

    // ---- Editing -------------------------------------------------------------------------

    fn starts(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.text.char_indices().map(|c| c.0).collect();
        v.push(self.text.len());
        v
    }
    fn unit_at(&self, pos: usize) -> usize {
        self.text.char_indices().take_while(|c| c.0 < pos).count()
    }

    /// Take over a changed text. What it has in common with the present one keeps its look.
    pub fn retext(&mut self, new: &str) {
        if new == self.text {
            return;
        }
        if self.past.len() > 400 {
            self.past.clear();
        }
        self.past.insert(self.text.clone(), self.units.clone());
        if let Some(u) = self.past.get(new) {
            self.units = u.clone();
        } else {
            let a: Vec<char> = self.text.chars().collect();
            let b: Vec<char> = new.chars().collect();
            let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
            let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
            let look = if head > 0 { self.units[head - 1].look } else { self.units.get(a.len() - tail).or(self.units.first()).map_or(0, |u| u.look) };
            let add = b[head..b.len() - tail].iter().map(|c| Unit { c: *c, look, was: None });
            self.units.splice(head..a.len() - tail, add);
        }
        self.text = new.into();
        self.lay();
    }
    /// Change the look of a stretch of the text (all of it when it is empty).
    pub fn restyle(&mut self, r: Range<usize>, f: &dyn Fn(&mut Look)) {
        let r = if r.is_empty() { 0..self.units.len() } else { self.unit_at(r.start)..self.unit_at(r.end) };
        for i in r {
            let mut l = self.looks[self.units[i].look as usize].clone();
            f(&mut l);
            let k = self.looks.iter().position(|x| *x == l).unwrap_or_else(|| {
                self.looks.push(l);
                self.looks.len() - 1
            });
            self.units[i].look = k as u16;
        }
        self.past.clear();
        self.lay();
    }
    pub fn set_align(&mut self, a: Align) {
        if self.align == a {
            return;
        }
        self.align = a;
        if self.width.is_infinite() {
            self.width = self.lines.iter().map(|l| l.x1).fold(0., f64::max);
        }
        self.break_all();
        self.lay();
    }
    /// Every line is set anew.
    fn break_all(&mut self) {
        for u in &mut self.units {
            if u.c == ' ' && u.was.is_some_and(|w| self.orig[w as usize].glyph.is_none()) {
                u.was = None;
            }
        }
        self.moved = true;
        self.lines.iter_mut().for_each(|l| l.units = usize::MAX..usize::MAX);
    }
    /// Give the box another place, width or height. The words run anew in a new width.
    pub fn set_box(&mut self, m: Affine, width: Option<f64>, height: Option<f64>) {
        self.m = m;
        (self.moved, self.boxed) = (true, true);
        if let Some(h) = height {
            self.room = h;
        }
        if let Some(w) = width.filter(|w| *w != self.width) {
            self.width = w;
            if !self.sized {
                self.sized = true;
                self.past.clear();
                self.break_all();
            }
            self.lay();
        }
    }
    /// The least width a box can have.
    pub fn least_width(&self) -> f64 {
        self.looks.iter().map(|l| l.size).fold(4., f64::max) * 1.5
    }
    /// Height of the words alone.
    pub fn words_height(&self) -> f64 {
        (0..self.rows.len()).map(|r| self.band(r).1).fold(1., f64::max)
    }
    /// The look of the letter before a place, which typed letters take on.
    pub fn look_at(&self, pos: usize) -> &Look {
        let i = self.unit_at(pos);
        let u = if i > 0 { self.units.get(i - 1) } else { self.units.first() };
        &self.looks[u.map_or(0, |u| u.look as usize)]
    }
    pub fn shift(&mut self, by: Vec2) {
        self.m = Affine::translate(by) * self.m;
        self.moved = true;
    }
    pub fn is_changed(&self) -> bool {
        self.moved || self.rows.len() != self.lines.len() || self.rows.iter().any(|r| r.kept.is_none_or(|k| k.1.abs() > 0.01))
    }

    // ---- Setting lines -------------------------------------------------------------------

    /// The line that starts here, when it is whole.
    fn whole(&self, i: usize) -> Option<usize> {
        let w = self.units.get(i)?.was? as usize;
        let k = self.orig[w].line as usize;
        let l = self.lines.get(k)?;
        if l.units.start != w || i + l.units.len() > self.units.len() {
            return None;
        }
        let same = (0..l.units.len()).all(|j| {
            let u = &self.units[i + j];
            u.was == Some((w + j) as u32) && u.look == self.orig[w + j].look
        });
        let end = match self.units.get(i + l.units.len()) {
            None => true,
            Some(u) => u.was == Some(l.units.end as u32) || u.c == '\n',
        };
        (same && end).then_some(k)
    }

    /// Letters that have to be drawn anew, and the width of each.
    fn measure(&self) -> (Vec<bool>, Vec<f64>) {
        let n = self.units.len();
        let mut fresh: Vec<bool> = self
            .units
            .iter()
            .map(|u| match u.was {
                None => true,
                Some(w) => {
                    let o = &self.orig[w as usize];
                    match o.glyph {
                        None => true,
                        Some(g) => {
                            let r = self.scene.glyphs[g as usize].run as usize;
                            self.looks[u.look as usize].own != Some(self.scene.runs[r].font)
                        }
                    }
                }
            })
            .collect();
        // Joined letters go together or not at all.
        for i in 0..n {
            let Some(w) = self.units[i].was.filter(|_| !fresh[i]) else { continue };
            let o = &self.orig[w as usize];
            if o.of > 1 && o.part == 0 {
                let all = (0..o.of as usize).all(|p| self.units.get(i + p).is_some_and(|u| u.was == Some(w + p as u32)) && !fresh[i + p]);
                if !all {
                    fresh[i] = true;
                }
            }
            if o.part > 0 && (i == 0 || self.units[i - 1].was != Some(w - 1) || fresh[i - 1]) {
                fresh[i] = true;
            }
        }
        // In Arabic and the like letters change with their neighbours: words change as a whole.
        let mut i = 0;
        while i < n {
            let mut j = i;
            while j < n && !self.units[j].c.is_whitespace() {
                j += 1;
            }
            if j > i && self.units[i..j].iter().any(|u| is_rtl(u.c)) {
                let edge = |w: Option<u32>, d: i64| -> bool {
                    // The neighbour outside the word was no letter of the word either.
                    w.is_some_and(|w| {
                        let k = w as i64 + d;
                        let l = &self.lines.get(self.orig[w as usize].line as usize);
                        k < 0 || k as usize >= self.orig.len() || l.is_none_or(|l| !l.units.contains(&(k as usize))) || self.char_was(k as usize).is_whitespace()
                    })
                };
                let whole = fresh[i..j].iter().all(|f| !f)
                    && self.units[i..j].windows(2).all(|p| p[1].was == p[0].was.map(|w| w + 1))
                    && edge(self.units[i].was, -1)
                    && edge(self.units[j - 1].was, 1);
                if !whole {
                    fresh[i..j].fill(true);
                }
            }
            i = j + 1;
        }
        let mut adv = vec![0f64; n];
        let mut i = 0;
        while i < n {
            let u = &self.units[i];
            let l = &self.looks[u.look as usize];
            if u.c == '\n' {
                i += 1;
                continue;
            }
            if u.c == ' ' {
                let was = u.was.map(|w| &self.orig[w as usize]).filter(|o| o.x1 > o.x0 && o.look == u.look && self.align != Align::Justify);
                adv[i] = was.map_or(l.space, |o| o.x1 - o.x0);
                i += 1;
                continue;
            }
            if fresh[i] {
                let mut j = i;
                while j < n && fresh[j] && self.units[j].look == u.look && !self.units[j].c.is_whitespace() {
                    j += 1;
                }
                let (t, parts) = self.shape(i..j);
                let mut starts: FxHashMap<usize, usize> = FxHashMap::default();
                for (k, (b, _)) in t.char_indices().enumerate() {
                    starts.insert(b, i + k);
                }
                let mut at = i;
                for s in parts.iter().flat_map(|p| &p.shapes) {
                    if !s.text.is_empty() {
                        at = starts.get(&(s.text.start as usize)).copied().unwrap_or(at);
                    }
                    adv[at] += s.adv * l.size * l.wide;
                }
                for a in &mut adv[i..j] {
                    if *a > 0. {
                        *a += l.gap * l.size * l.wide;
                    }
                }
                i = j;
                continue;
            }
            // Kept: with the distance it had to the next letter, kerning and all.
            let w = u.was.expect("a kept letter") as usize;
            let o = &self.orig[w];
            let k = l.size / self.looks[o.look as usize].size;
            let next = self.units.get(i + 1);
            let near = next.is_some_and(|v| v.was == Some(w as u32 + 1) && v.c != ' ' && !fresh[i + 1] && !is_rtl(u.c))
                && self.orig.get(w + 1).is_some_and(|p| p.line == o.line && p.x0 >= o.x0);
            adv[i] = if near { self.orig[w + 1].x0 - o.x0 } else { o.x1 - o.x0 + l.gap * l.size * l.wide } * k;
            i += 1;
        }
        (fresh, adv)
    }
    fn char_was(&self, k: usize) -> char {
        // The letters as they were are not stored twice: ask the scene.
        match self.orig[k].glyph {
            Some(g) => self.scene.str(&self.scene.glyphs[g as usize]).chars().next().unwrap_or(' '),
            None => ' ',
        }
    }

    fn shape(&self, r: Range<usize>) -> (String, Vec<Stretch>) {
        let t: String = self.units[r.clone()].iter().map(|u| u.c).collect();
        let l = &self.looks[self.units[r.start].look as usize];
        let rtl = t.chars().any(is_rtl);
        let mut font = l.font.clone();
        if rtl && let Font::Own(o) = &font {
            // The page's own font holds shapes, not letters: joined scripts need a whole font.
            let c = t.chars().find(|c| is_rtl(*c)).unwrap_or('ا');
            font = match &o.like {
                Some(f) if f.has(c) => f.clone(),
                _ => library().with(c, l.bold, l.italic).map_or(Font::SANS, Font::Face),
            };
        }
        let mut parts = vec![];
        shape_piece(&t, 0, &font, rtl, &mut parts);
        (t, parts)
    }

    fn lay(&mut self) {
        let (fresh, adv) = self.measure();
        let n = self.units.len();
        let mut rows: Vec<Row> = vec![];
        let mut i = 0;
        loop {
            let row = match self.whole(i) {
                Some(k) => self.keep_row(i, k, rows.last()),
                None => self.new_row(i, &rows, &fresh, &adv),
            };
            let (next, hard) = (row.next, row.hard);
            rows.push(row);
            if next >= n && !hard || rows.len() > 20_000 {
                break;
            }
            i = next.max(i);
        }
        self.rows = rows;
    }

    fn keep_row(&self, i: usize, k: usize, prev: Option<&Row>) -> Row {
        let l = &self.lines[k];
        let y = match prev {
            None => self.lines[0].y,
            Some(p) if k > 0 => p.y + l.y - self.lines[k - 1].y,
            Some(p) => p.y + self.lead,
        };
        let e = i + l.units.len();
        let (next, hard) = match self.units.get(e) {
            None => (e, false),
            Some(u) if u.c == '\n' => (e + 1, true),
            Some(u) if u.c == ' ' && self.orig[l.units.end.min(self.orig.len() - 1)].line == k as u32 && u.was == Some(l.units.end as u32) => (e + 1, false),
            _ => (e, false),
        };
        let mut puts = vec![];
        let mut rtl = 0i32;
        for o in &self.orig[l.units.clone()] {
            if let Some(g) = o.glyph.filter(|_| o.part == 0) {
                puts.push(Put { look: o.look, x: o.at.x, y: o.at.y, what: What::Old { glyph: g } });
            }
        }
        for u in &self.units[i..e] {
            rtl += if is_rtl(u.c) { 1 } else { -(u.c.is_alphabetic() as i32) };
        }
        Row {
            units: i..e,
            next,
            y,
            edges: self.orig[l.units.clone()].iter().map(|o| (o.x0, o.x1)).collect(),
            puts,
            kept: Some((k, y - l.y)),
            hard,
            rtl: rtl > 0,
            x0: l.x0,
            size: self.units[i..e].iter().map(|u| self.looks[u.look as usize].size).fold(0., f64::max),
        }
    }

    /// Where a line begins: the first of a paragraph, or one that goes on.
    fn indent(&self, i: usize, first: bool) -> f64 {
        // The paragraph around this place.
        let s = self.units[..i.min(self.units.len())].iter().rposition(|u| u.c == '\n').map_or(0, |p| p + 1);
        let e = self.units[i.min(self.units.len())..].iter().position(|u| u.c == '\n').map_or(self.units.len(), |p| p + i);
        let known = |want: bool| {
            self.units[s..e.max(s)]
                .iter()
                .filter_map(|u| u.was)
                .filter_map(|w| self.lines.get(self.orig[w as usize].line as usize))
                .find(|l| l.first == want && l.x0.is_finite())
                .map(|l| l.x0)
        };
        let base = self.lines.iter().filter(|l| !l.first).map(|l| l.x0).fold(f64::MAX, f64::min);
        if first {
            return known(true).or_else(|| known(false)).unwrap_or_else(|| self.lines.iter().rev().find(|l| l.first).map_or(0., |l| l.x0));
        }
        known(false).unwrap_or_else(|| {
            // Behind a bullet, lines go on under the first word.
            let w: String = self.units[s..e].iter().map(|u| u.c).take_while(|c| *c != ' ').collect();
            if crate::text::is_bullet(&w) {
                let k = s + w.chars().count() + 1;
                if let Some(o) = self.units.get(k).and_then(|u| u.was).map(|w| &self.orig[w as usize]) {
                    return o.x0;
                }
            }
            if base < f64::MAX { base } else { known(true).unwrap_or(0.) }
        })
    }

    fn new_row(&self, i: usize, rows: &[Row], fresh: &[bool], adv: &[f64]) -> Row {
        let n = self.units.len();
        let first = rows.last().is_none_or(|r| r.hard);
        let mut x0 = self.indent(i, first);
        if self.sized {
            // The ragged side of lines says nothing about where new ones begin.
            let back = self.units[i..].iter().take_while(|u| u.c != '\n').find(|u| u.c.is_alphabetic()).is_some_and(|u| is_rtl(u.c));
            if back || matches!(self.align, Align::Center | Align::Right) {
                x0 = 0.;
            }
        }
        let limit = if self.width.is_finite() { (self.width - x0).max(self.width * 0.2) * 1.002 + 0.05 } else { f64::INFINITY };
        let mut x = 0.;
        let mut brk = None;
        let mut j = i;
        let (mut end, mut next, mut hard) = (n, n, false);
        while j < n {
            let c = self.units[j].c;
            if c == '\n' {
                (end, next, hard) = (j, j + 1, true);
                break;
            }
            if c != ' ' && !is_mark(c) && x + adv[j] > limit && j > i {
                (end, next) = brk.unwrap_or((j, j));
                break;
            }
            x += adv[j];
            let after = self.units.get(j + 1).map(|u| u.c);
            if c == ' ' {
                brk = Some((j, j + 1));
            } else if matches!(c, '-' | '–' | '—' | '/') && j > i && after.is_some_and(char::is_alphabetic)
                || is_cjk(c) && after.is_some_and(|a| !"、。，．」』）！？".contains(a))
            {
                brk = Some((j + 1, j + 1));
            }
            j += 1;
        }
        // Pieces in the order they are read; then in the order they are seen.
        let text: String = self.units[i..end].iter().map(|u| u.c).collect();
        let mut order: Vec<(Range<usize>, bool)> = vec![];
        let mut rtl = false;
        if text.chars().any(is_rtl) {
            let info = unicode_bidi::BidiInfo::new(&text, None);
            let at: Vec<usize> = text.char_indices().map(|c| c.0).collect();
            let unit = |b: usize| i + at.partition_point(|a| *a < b);
            if let Some(p) = info.paragraphs.first() {
                rtl = p.level.is_rtl();
                let (levels, runs) = info.visual_runs(p, p.range.clone());
                order = runs.into_iter().map(|r| (unit(r.start)..unit(r.end), levels[r.start].is_rtl())).collect();
            }
        } else if end > i {
            order.push((i..end, false));
        }
        let size = self.units[i..end].iter().map(|u| self.looks[u.look as usize].size).fold(0., f64::max);
        let size = if size > 0. { size } else { self.looks.first().map_or(12., |l| l.size) };
        // Line distance: as it was in front of the same words, otherwise the usual one.
        let y = match rows.last() {
            None => self.lines[0].y,
            Some(p) => {
                let known = self.units.get(i).and_then(|u| u.was).map(|w| self.orig[w as usize].line as usize);
                let gap = match known {
                    Some(k) if first && k > 0 && self.lines.get(k).is_some_and(|l| l.first) => self.lines[k].y - self.lines[k - 1].y,
                    _ => self.lead,
                };
                p.y + gap.max(if size > p.size * 1.05 { size * 1.05 } else { 0. })
            }
        };
        let wide: f64 = adv[i..end].iter().sum();
        let right = if self.width.is_finite() { self.width } else { self.lines.iter().map(|l| l.x1).fold(0., f64::max) };
        let mut stretch = 0.;
        let start = match self.align {
            Align::Left if !rtl => x0,
            Align::Left | Align::Right => right - wide,
            Align::Center => {
                let mid = if self.sized { right / 2. } else { median(self.lines.iter().map(|l| (l.x0 + l.x1) / 2.).collect()).unwrap_or(right / 2.) };
                mid - wide / 2.
            }
            Align::Justify => {
                let gaps = self.units[i..end].iter().filter(|u| u.c == ' ').count();
                let free = right - x0 - wide;
                if !hard && next < n && gaps > 0 && free > -size && free / gaps as f64 <= size * 2.5 {
                    stretch = free / gaps as f64;
                }
                if rtl && stretch == 0. { right - wide } else { x0 }
            }
        };
        let mut edges = vec![(0., 0.); end - i];
        let mut puts = vec![];
        let mut x = start;
        for (r, back) in order {
            // Words and gaps; those of right-to-left stretches come last word first.
            let mut bits: Vec<Range<usize>> = vec![];
            let mut a = r.start;
            while a < r.end {
                let (u, f) = (&self.units[a], fresh[a]);
                let mut b = a + 1;
                if u.c != ' ' {
                    while b < r.end && self.units[b].c != ' ' && fresh[b] == f && (f && self.units[b].look == u.look || !f) {
                        b += 1;
                    }
                }
                bits.push(a..b);
                a = b;
            }
            if back {
                bits.reverse();
            }
            for q in bits {
                let u = &self.units[q.start];
                let l = &self.looks[u.look as usize];
                if u.c == ' ' {
                    let w = adv[q.start] + stretch;
                    edges[q.start - i] = (x, x + w);
                    match u.was.map(|w| &self.orig[w as usize]) {
                        Some(o) if o.glyph.is_some() && !fresh[q.start] => {
                            let g = o.glyph.unwrap_or(0);
                            puts.push(Put { look: u.look, x, y: -l.rise, what: What::Old { glyph: g } });
                        }
                        // A space that was only a gap stays one.
                        Some(_) => {}
                        None => {
                            let (t, parts) = self.shape(q.clone());
                            puts.push(Put { look: u.look, x, y: -l.rise, what: What::New { text: t, parts } });
                        }
                    }
                    x += w;
                } else if fresh[q.start] {
                    let (t, parts) = self.shape(q.clone());
                    let starts: Vec<usize> = t.char_indices().map(|c| c.0).collect();
                    let w: f64 = adv[q.clone()].iter().sum();
                    let mut at = x;
                    let k = l.size * l.wide;
                    for s in parts.iter().flat_map(|p| &p.shapes) {
                        let z = at + (s.adv + if s.adv > 0. { l.gap } else { 0. }) * k;
                        let hold: Vec<usize> = (0..starts.len()).filter(|c| (s.text.start as usize..s.text.end as usize).contains(&starts[*c])).collect();
                        for (h, c) in hold.iter().enumerate() {
                            let (f, m) = (h as f64 / hold.len() as f64, (h + 1) as f64 / hold.len() as f64);
                            let (f, m) = if back { (1. - m, 1. - f) } else { (f, m) };
                            edges[q.start + c - i] = (at + (z - at) * f, at + (z - at) * m);
                        }
                        at = z;
                    }
                    puts.push(Put { look: u.look, x, y: -l.rise, what: What::New { text: t, parts } });
                    x += w;
                } else {
                    // Kept letters, each with the place it had in its word.
                    let v: Vec<usize> = if back { q.clone().rev().collect() } else { q.clone().collect() };
                    for c in v {
                        let u = &self.units[c];
                        let o = &self.orig[u.was.expect("a kept letter") as usize];
                        let l = &self.looks[u.look as usize];
                        let k = l.size / self.looks[o.look as usize].size;
                        edges[c - i] = (x, x + (o.x1 - o.x0) * k);
                        if let Some(g) = o.glyph.filter(|_| o.part == 0) {
                            // Joined letters are drawn from the first; its own place counts.
                            puts.push(Put { look: u.look, x: x + (o.at.x - o.x0) * k, y: o.at.y * k, what: What::Old { glyph: g } });
                        }
                        x += adv[c];
                    }
                }
            }
        }
        Row { units: i..end, next, y, edges, puts, kept: None, hard, rtl, x0: start, size }
    }

    // ---- Caret and marks -----------------------------------------------------------------

    fn row_at(&self, u: usize) -> usize {
        let last = self.rows.len() - 1;
        (0..=last).find(|r| *r == last || u < self.rows[r + 1].units.start).unwrap_or(last)
    }
    /// The place of the caret: from the left, and the row.
    pub fn caret(&self, pos: usize) -> (f64, usize) {
        let u = self.unit_at(pos);
        let k = self.row_at(u);
        let r = &self.rows[k];
        let edge = |i: usize, lead: bool| {
            let (a, b) = r.edges[i - r.units.start];
            if is_rtl(self.units[i].c) != lead { a } else { b }
        };
        let x = if r.units.contains(&u) {
            edge(u, true)
        } else if !r.units.is_empty() {
            edge(r.units.end - 1, false) + (u - r.units.end) as f64 * if u > r.units.end { r.size * 0.25 } else { 0. }
        } else {
            r.x0
        };
        (x, k)
    }
    /// Top and bottom of a row, for the caret and marks.
    pub fn band(&self, row: usize) -> (f64, f64) {
        let r = &self.rows[row];
        (r.y - r.size * 0.92, r.y + r.size * 0.26)
    }
    pub fn row_near(&self, y: f64) -> usize {
        self.rows.iter().position(|r| y < r.y + r.size * 0.3).unwrap_or(self.rows.len() - 1)
    }
    pub fn hit_in(&self, x: f64, row: usize) -> usize {
        let r = &self.rows[row.min(self.rows.len() - 1)];
        let s = self.starts();
        let mut best = (f64::MAX, r.units.start);
        for u in r.units.start..=r.units.end {
            let (cx, k) = self.caret(s[u.min(s.len() - 1)]);
            if k == row && (cx - x).abs() < best.0 {
                best = ((cx - x).abs(), u);
            }
        }
        s[best.1.min(s.len() - 1)]
    }
    pub fn hit(&self, x: f64, y: f64) -> usize {
        self.hit_in(x, self.row_near(y))
    }
    /// The text of a row, as a range, and whether it runs from right to left.
    pub fn row_text(&self, row: usize) -> Option<(Range<usize>, bool)> {
        let r = self.rows.get(row)?;
        let s = self.starts();
        Some((s[r.units.start.min(s.len() - 1)]..s[r.units.end.min(s.len() - 1)], r.rtl))
    }
    pub fn marks(&self, r: Range<usize>) -> Vec<Rect> {
        let (a, b) = (self.unit_at(r.start), self.unit_at(r.end));
        let mut out: Vec<Rect> = vec![];
        for (k, r) in self.rows.iter().enumerate() {
            let (y0, y1) = self.band(k);
            for u in r.units.clone().filter(|u| (a..b).contains(u)) {
                let (x0, x1) = r.edges[u - r.units.start];
                match out.last_mut() {
                    Some(l) if l.y0 == y0 && (l.x1 - x0).abs() < r.size * 0.2 => l.x1 = x1.max(l.x1),
                    _ => out.push(Rect::new(x0, y0, x1, y1)),
                }
            }
        }
        out
    }
    /// The box around the paragraph as it stands now, in its own measure.
    pub fn area(&self) -> Rect {
        let mut r = Rect::new(0., 0., 1., 1.);
        for (k, w) in self.rows.iter().enumerate() {
            let (a, b) = self.band(k);
            let (x0, x1) = w.edges.iter().fold((w.x0, w.x0 + 1.), |s, e| (s.0.min(e.0), s.1.max(e.1)));
            r = r.union(Rect::new(x0, a, x1, b));
        }
        r.x1 = r.x1.max(if self.sized { self.width } else { self.lines.iter().map(|l| l.x1).filter(|x| x.is_finite()).fold(0., f64::max) });
        r.y1 = r.y1.max(self.room);
        r
    }

    // ---- Writing back --------------------------------------------------------------------

    fn write(&self, ed: &mut Editor, stream: u16, ctm: Affine, rows: &[usize]) -> Vec<u8> {
        let mut out = b"\nq\nBT\n0 Tc 0 Tw 100 Tz 0 Ts\n".to_vec();
        let to = ctm.inverse() * self.m;
        let mut pen = Pen { key: None, look: None, x: 0., y: f64::NAN, open: false, inside: false };
        for r in rows {
            let r = &self.rows[*r];
            for p in &r.puts {
                let l = &self.looks[p.look as usize];
                if pen.look != Some(p.look) {
                    pen.close(&mut out);
                    let same = pen.look.map(|k| &self.looks[k as usize]);
                    if same.is_none_or(|o| o.color != l.color || o.ink != l.ink) {
                        match &l.ink {
                            Some((s, b)) if *s == stream => out.extend(b),
                            _ => ins(&mut out, &l.color.map(|c| c as f64), "rg"),
                        }
                    }
                    if same.is_none_or(|o| o.mode != l.mode) {
                        ins(&mut out, &[l.mode as f64], "Tr");
                    }
                    pen.look = Some(p.look);
                    pen.y = f64::NAN;
                }
                match &p.what {
                    What::Old { glyph } => {
                        let g = &self.scene.glyphs[*glyph as usize];
                        let run = &self.scene.runs[g.run as usize];
                        let info = &self.scene.fonts[run.font as usize];
                        let key = match (&info.key, info.id) {
                            (Some(k), _) if run.stream == stream => k.clone(),
                            (_, Some(id)) => ed.name(stream, "Font", id, "Fe"),
                            (Some(k), None) => k.clone(),
                            _ => continue,
                        };
                        let c = g.code.to_be_bytes();
                        pen.letter(&mut out, to, l, &key, &c[4 - g.code_len.clamp(1, 4) as usize..], p.x, r.y + p.y, g.w as f64);
                    }
                    What::New { text, parts } => {
                        let mut x = p.x;
                        let k = l.size * l.wide;
                        for s in parts {
                            let (key, codes): (Name, Vec<Vec<u8>>) = match &s.font {
                                Font::Std(f) => {
                                    let id = ed.doc.std_font(*f);
                                    (ed.name(stream, "Font", id, "Fe"), s.shapes.iter().map(|g| vec![g.code as u8]).collect())
                                }
                                Font::Own(o) => {
                                    let key = match o.id {
                                        Some(id) => ed.name(stream, "Font", id, "Fe"),
                                        None => o.key.clone(),
                                    };
                                    (key, s.shapes.iter().map(|g| g.code.to_be_bytes()[4 - (g.len as usize).min(4)..].to_vec()).collect())
                                }
                                Font::Face(f) => {
                                    let g: Vec<(u16, &str)> =
                                        s.shapes.iter().map(|g| (g.code as u16, &text[g.text.start as usize..g.text.end as usize])).collect();
                                    let (id, codes) = ed.doc.embed(f, &g);
                                    (ed.name(stream, "Font", id, "Fe"), codes.iter().map(|c| c.to_be_bytes().to_vec()).collect())
                                }
                            };
                            for (g, c) in s.shapes.iter().zip(codes) {
                                let natural = match &s.font {
                                    Font::Face(f) => f.advance(g.code as u16),
                                    _ => g.adv,
                                };
                                if !c.is_empty() {
                                    pen.letter(&mut out, to, l, &key, &c, x + g.dx * k, r.y + p.y - g.dy * l.size, natural);
                                }
                                x += (g.adv + if g.adv > 0. { l.gap } else { 0. }) * k;
                            }
                        }
                    }
                }
            }
        }
        pen.close(&mut out);
        out.extend(b"ET\nQ\n");
        out
    }

    /// All drawn letters of the paragraph as it was, but for those in lines that stay.
    fn gone(&self, all: bool) -> FxHashMap<u32, FxHashSet<u32>> {
        let mut stay: FxHashSet<usize> = FxHashSet::default();
        if !all && !self.moved {
            for r in &self.rows {
                if let Some((k, s)) = r.kept
                    && s.abs() < 0.01
                {
                    stay.insert(k);
                }
            }
        }
        let mut out: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
        // Bold made by printing twice: the second print goes along.
        let mut twins: FxHashMap<(char, i64, i64), Vec<u32>> = FxHashMap::default();
        let cell = |p: Point| ((p.x / 2.).floor() as i64, (p.y / 2.).floor() as i64);
        for (i, g) in self.scene.glyphs.iter().enumerate() {
            if let Some(c) = self.scene.str(g).chars().next().filter(|c| *c != ' ') {
                let (x, y) = cell(g.p);
                twins.entry((c, x, y)).or_default().push(i as u32);
            }
        }
        for o in self.orig.iter().filter(|o| !stay.contains(&(o.line as usize))) {
            let Some(g) = o.glyph else { continue };
            let me = &self.scene.glyphs[g as usize];
            out.entry(me.run).or_default().insert(me.nth);
            let Some(c) = self.scene.str(me).chars().next() else { continue };
            let near = self.scene.runs[me.run as usize].up.hypot() * 0.12;
            let (x, y) = cell(me.p);
            for t in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy))).filter_map(|(dx, dy)| twins.get(&(c, x + dx, y + dy))).flatten() {
                let t = &self.scene.glyphs[*t as usize];
                if t.p.distance(me.p) < near {
                    out.entry(t.run).or_default().insert(t.nth);
                }
            }
        }
        out
    }

    /// Take the paragraph off the page, to show it by itself while it is edited.
    pub fn lift(&self, doc: &mut Doc) {
        let scene = self.scene.clone();
        let mut ed = Editor::new(doc, self.page, &scene);
        for (run, nth) in self.gone(true) {
            ed.drop_letters(run as usize, &|n| nth.contains(&n));
        }
        ed.finish();
    }

    /// Put the changed lines into the document it was opened from.
    pub fn apply(&self, doc: &mut Doc) {
        let gone = self.gone(false);
        let rows: Vec<usize> = (0..self.rows.len())
            .filter(|i| {
                let r = &self.rows[*i];
                self.moved || r.kept.is_none_or(|k| k.1.abs() >= 0.01)
            })
            .collect();
        if gone.is_empty() && rows.iter().all(|r| self.rows[*r].puts.is_empty()) {
            return;
        }
        let scene = self.scene.clone();
        let mut ed = Editor::new(doc, self.page, &scene);
        // The new words take the place of the first that go.
        let run = gone
            .keys()
            .copied()
            .filter(|r| scene.runs[*r as usize].stream == self.stream)
            .min()
            .or_else(|| self.orig.iter().find_map(|o| o.glyph).map(|g| scene.glyphs[g as usize].run));
        for (run, nth) in &gone {
            ed.drop_letters(*run as usize, &|n| nth.contains(&n));
        }
        if self.boxed {
            // At a new place it stands over what is there, and nothing cuts it off.
            let new = self.write(&mut ed, 0, Affine::IDENTITY, &rows);
            ed.put_last(new);
        } else if let Some(r) = run.map(|r| &scene.runs[r as usize]) {
            let at = ed.after_text(r.stream, r.span.end);
            let new = self.write(&mut ed, r.stream, r.ctm, &rows);
            ed.put(r.stream, at..at, new);
        }
        ed.finish();
    }

    /// The paragraph by itself. `m` leads from the page as seen to the pixels.
    pub fn picture(&self, doc: &Doc, painter: &mut Painter, m: Affine, w: u16, h: u16) -> Tile {
        let mut d = doc.clone();
        let scene = self.scene.clone();
        let mut ed = Editor::new(&mut d, self.page, &scene);
        let all: Vec<usize> = (0..self.rows.len()).collect();
        let ops = self.write(&mut ed, self.stream, Affine::IDENTITY, &all);
        let res = ed.resources(self.stream);
        drop(ed);
        let mut p = dict! {"Type" => name("Page"), "Resources" => res};
        for k in ["MediaBox", "CropBox", "Rotate"] {
            let v = d.page_attr(self.page, k);
            if !v.is_null() {
                p.set(k, v);
            }
        }
        let c = d.add(Stream::new(Dict::new(), &ops));
        p.set("Contents", c);
        let p = d.add(p);
        painter.draw(&d, p, m, w, h, &Paint { paper: false, notes: false, ..Paint::default() })
    }
}

/// Move paragraphs, pictures and shapes of a page together, or take them off it when there is no `by`.
/// The paragraphs must have been opened from this document with this scene.
pub fn shift_together(doc: &mut Doc, page: Id, scene: &Arc<Scene>, items: &[usize], blocks: &[Block], by: Option<Vec2>) {
    let mut ed = Editor::new(doc, page, scene);
    for i in items {
        match by {
            Some(v) => ed.turn_item(*i, Affine::translate(v)),
            None => ed.drop_item(*i),
        }
    }
    // One instruction can write letters of several paragraphs, so it is changed once for all of them.
    let mut gone: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
    for b in blocks {
        for (run, nth) in b.gone(true) {
            gone.entry(run).or_default().extend(nth);
        }
    }
    for (run, nth) in &gone {
        ed.drop_letters(*run as usize, &|n| nth.contains(&n));
    }
    if let Some(v) = by {
        for b in blocks {
            let mut b = b.clone();
            b.shift(v);
            let all: Vec<usize> = (0..b.rows.len()).collect();
            let new = b.write(&mut ed, 0, Affine::IDENTITY, &all);
            ed.put_last(new);
        }
    }
    ed.finish();
}

/// Writes letters one after another, moving only where they do not follow by themselves.
struct Pen {
    key: Option<Name>,
    look: Option<u16>,
    x: f64,
    y: f64,
    open: bool,
    inside: bool,
}
impl Pen {
    fn close(&mut self, out: &mut Vec<u8>) {
        if self.inside {
            out.push(b'>');
        }
        if self.open {
            out.extend(b"]TJ\n");
        }
        (self.inside, self.open) = (false, false);
    }
    #[allow(clippy::too_many_arguments)]
    fn letter(&mut self, out: &mut Vec<u8>, to: Affine, l: &Look, key: &Name, code: &[u8], x: f64, y: f64, adv: f64) {
        let em = l.size * l.wide;
        if self.key.as_ref() != Some(key) {
            self.close(out);
            crate::write::write_name(out, key);
            out.extend(b" 1 Tf\n");
            self.key = Some(key.clone());
            self.y = f64::NAN;
        }
        if self.y.is_nan() || (self.y - y).abs() > 1e-3 || (x - self.x).abs() > 60. * em {
            self.close(out);
            let t = to * Affine::new([em, 0., l.lean * l.size, -l.size, x, y]);
            for v in t.as_coeffs() {
                fine(out, v);
                out.push(b' ');
            }
            out.extend(b"Tm\n");
            (self.x, self.y) = (x, y);
        }
        if !self.open {
            out.push(b'[');
            self.open = true;
        }
        let d = (x - self.x) / em * 1000.;
        if d.abs() > 0.4 {
            if self.inside {
                out.push(b'>');
                self.inside = false;
            }
            num(out, -(d * 10.).round() / 10.);
            self.x += (d * 10.).round() / 10. / 1000. * em;
        }
        if !self.inside {
            out.push(b'<');
            self.inside = true;
        }
        for b in code {
            out.extend(format!("{b:02X}").as_bytes());
        }
        self.x += adv * em;
    }
}
/// Numbers of a matrix: small ones need more digits.
fn fine(o: &mut Vec<u8>, v: f64) {
    if v.abs() >= 1. || v == 0. {
        return num(o, v);
    }
    let t = format!("{v:.8}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    o.extend(if t == "-0" || t.is_empty() { "0" } else { t }.as_bytes());
}

impl Painter {
    /// What a font of the page can write: letters seen on the page, and those the font lists.
    pub fn own_font(&mut self, doc: &Doc, page: Id, scene: &Scene, font: u16) -> Arc<Own> {
        let info = &scene.fonts[font as usize];
        let mut codes: FxHashMap<char, (u32, u8, f64)> = FxHashMap::default();
        for r in scene.runs.iter().filter(|r| r.font == font) {
            for g in &scene.glyphs[r.glyphs.start as usize..r.glyphs.end as usize] {
                let mut c = scene.str(g).chars();
                if let (Some(c), None) = (c.next(), c.next()) {
                    codes.entry(c).or_insert((g.code, g.code_len.max(1), g.w as f64));
                }
            }
        }
        if let Some(id) = info.id {
            for (c, v) in self.font_letters(doc, page, id) {
                codes.entry(c).or_insert(v);
            }
        }
        let obj = info.id.map_or(Obj::Null, Obj::Ref);
        // The same font on this computer, for letters that the file does not hold.
        let like = library_ready()
            .then(|| library().named(&info.name, info.bold, info.italic))
            .flatten()
            .filter(|f| f.may_embed)
            .map(Font::Face)
            .or_else(|| {
                let family = if info.mono { "Courier" } else if info.serif { "Times" } else { "Helvetica" };
                Some(Font::pick(family, info.bold, info.italic))
            });
        Arc::new(Own {
            id: info.id,
            key: info.key.clone().unwrap_or_else(|| "F".into()),
            name: info.name.clone(),
            obj,
            codes,
            ascent: info.ascent as f64,
            descent: info.descent as f64,
            like,
        })
    }
}

/// Replace words everywhere on a page. Returns how often.
pub fn replace_on_page(doc: &mut Doc, painter: &mut Painter, page: Id, find: &crate::search::Query, with: &str) -> usize {
    let mut count = 0;
    // Paragraph by paragraph; each change makes the page be read anew.
    let mut done = 0;
    loop {
        let (t, s) = painter.text(doc, page, &Default::default());
        let hits = crate::search::find(&t, find);
        let s = Arc::new(s);
        let Some((which, hits)) = (done..t.blocks.len()).find_map(|b| {
            let l = &t.blocks[b].lines;
            let r = t.lines[l.start].chars.start..t.lines[l.end - 1].chars.end;
            let v: Vec<Range<usize>> = hits.iter().filter(|h| h.start >= r.start && h.end <= r.end).cloned().collect();
            (!v.is_empty()).then_some((b, v))
        }) else {
            return count;
        };
        done = which + 1;
        let Some(mut b) = Block::open(doc, painter, page, &t, &s, which) else { continue };
        // From letters of the page to letters of the paragraph, by the glyphs they were drawn with.
        let mut text = b.text.clone();
        let starts = b.starts();
        for h in hits.iter().rev() {
            let near = |i: usize| t.chars[i].glyph;
            let (Some(a), Some(z)) = (
                h.clone().find_map(|i| b.orig.iter().position(|o| near(i) != MADE && o.glyph == Some(near(i)))),
                h.clone().rev().find_map(|i| b.orig.iter().rposition(|o| near(i) != MADE && o.glyph == Some(near(i)))),
            ) else {
                continue;
            };
            text.replace_range(starts[a]..starts[z + 1], with);
            b.retext(&text);
            count += 1;
        }
        b.apply(doc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{Block as Flow, Look as FLook, Paper, Para, Span};
    fn sample(align: Align) -> (Doc, Id) {
        let mut d = Doc::blank();
        let look = FLook { size: 12., ..Default::default() };
        let bold = FLook { bold: true, ..look.clone() };
        let t = "The quick brown fox jumps over the lazy dog, and then it runs along the river until the evening comes and the light goes. ";
        let v = vec![
            Flow::Para(Para { spans: vec![Span::new("A heading that stands alone", &bold)], after: 14., ..Default::default() }),
            Flow::Para(Para { spans: vec![Span::new(t, &look), Span::new("Nobody", &bold), Span::new(&format!(" saw it. {t}"), &look)], align, after: 20., ..Default::default() }),
        ];
        let p = crate::flow::put(&mut d, &v, &Paper { w: 400., h: 400., margin: [50., 50., 50., 50.] });
        (d, p[0])
    }
    fn open(d: &Doc, pt: &mut Painter, p: Id, word: &str) -> (Block, String) {
        let (t, s) = pt.text(d, p, &Default::default());
        let i = t.plain().chars().collect::<String>().find(word).unwrap();
        let i = t.plain()[..i].chars().count();
        let li = t.lines.iter().position(|l| l.chars.contains(&i)).unwrap();
        let b = t.blocks.iter().position(|b| b.lines.contains(&li)).unwrap();
        (Block::open(d, pt, p, &t, &Arc::new(s), b).unwrap(), t.plain())
    }
    fn places(d: &Doc, p: Id) -> Vec<(String, i64, i64)> {
        let s = Painter::new().scene(d, p, false, &Default::default());
        s.glyphs.iter().filter(|g| !s.str(g).trim().is_empty()).map(|g| (s.str(g).to_string(), (g.p.x * 10.).round() as i64, (g.p.y * 10.).round() as i64)).collect()
    }
    #[test]
    fn nothing_changes_nothing() {
        let (d, p) = sample(Align::Justify);
        let mut pt = Painter::new();
        let (b, _) = open(&d, &mut pt, p, "quick");
        assert!(!b.is_changed() && b.rows.len() >= 5, "{}", b.rows.len());
        assert!(b.text.contains("Nobody saw it. The quick"), "{}", b.text);
        let mut e = d.clone();
        b.apply(&mut e);
        assert_eq!(e.rev(), d.rev());
    }
    /// Whatever a page leaves behind at its end, a moved paragraph stands where it should.
    #[test]
    fn moved_on_pages_that_leave_their_scale() {
        let (d, p) = sample(Align::Left);
        let old = String::from_utf8_lossy(&d.page_content(p)).into_owned();
        let clip = "0 0 10 10 re W n";
        for page in [
            old.clone(),
            format!("0.1 0 0 0.1 0 0 cm\nq\nq 10 0 0 10 0 0 cm\n{old}\nQ\nQ\n"),
            format!("0.1 0 0 0.1 0 0 cm\nq 10 0 0 10 0 0 cm\n{old}\nQ\nQ\nQ\n{clip}"),
            format!("q 2 0 0 2 0 0 cm q 0.5 0 0 0.5 0 0 cm\n{old}"),
        ] {
            let mut d = d.clone();
            d.set_page_content(p, page.as_bytes());
            let mut pt = Painter::new();
            let (b, _) = open(&d, &mut pt, p, "quick");
            let (h, _) = open(&d, &mut pt, p, "heading");
            let was = places(&d, p);
            let scene = b.scene.clone();
            let mut e = d.clone();
            let by = Vec2::new(7., -9.);
            shift_together(&mut e, p, &scene, &[], &[b.clone(), h], Some(by));
            let mut want: Vec<_> = was.iter().map(|w| (w.0.clone(), w.1 + 70, w.2 - 90)).collect();
            let mut now = places(&e, p);
            want.sort();
            now.sort();
            let near = want.len() == now.len() && want.iter().zip(&now).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 3 && (a.2 - b.2).abs() < 3);
            assert!(near, "{page}\n{want:?}\n{now:?}");
            // Seen, too: the same ink as before, not cut off.
            let ink = |d: &Doc| {
                let t = Painter::new().draw(d, p, Affine::IDENTITY, 400, 400, &Paint::default());
                t.rgba.chunks(4).filter(|c| c[0] < 128).count()
            };
            let (x, y) = (ink(&d), ink(&e));
            assert!(x > 100 && x.abs_diff(y) * 8 < x, "{x} {y}\n{page}");
            // The box that is pulled while its words are open goes the same way.
            let mut one = b.clone();
            one.shift(by);
            one.set_box(one.m, None, None);
            let mut f = d.clone();
            one.apply(&mut f);
            let y = ink(&f);
            assert!(x.abs_diff(y) * 8 < x, "{x} {y}\n{page}");
        }
    }
    #[test]
    fn one_word() {
        for align in [Align::Left, Align::Justify] {
            let (d, p) = sample(align);
            let mut pt = Painter::new();
            let (mut b, _) = open(&d, &mut pt, p, "quick");
            let new = b.text.replacen("lazy", "sleepy", 1);
            b.retext(&new);
            let mut e = d.clone();
            b.apply(&mut e);
            let t = pt.text(&e, p, &Default::default()).0;
            let flat = t.string(0..t.len(), true);
            assert!(flat.contains("over the sleepy dog, and then"), "{flat}");
            assert!(flat.contains("goes. Nobody saw it. The quick brown fox jumps over the lazy dog"), "{flat}");
            // The first line and the heading did not move by a hair; no letter was lost.
            let (was, now) = (places(&d, p), places(&e, p));
            assert_eq!(now.len(), was.len() + 2);
            let y = was.iter().map(|w| w.2).max().unwrap();
            assert_eq!(was.iter().filter(|w| w.2 == y).collect::<Vec<_>>(), now.iter().filter(|w| w.2 == y).collect::<Vec<_>>());
            // Back again: the very same place for every letter.
            b.retext(&new.replacen("sleepy", "lazy", 1));
            let mut f = d.clone();
            b.apply(&mut f);
            assert_eq!(places(&f, p).len(), was.len());
        }
    }
    #[test]
    fn longer_text_makes_room() {
        let (d, p) = sample(Align::Left);
        let mut pt = Painter::new();
        let (mut b, _) = open(&d, &mut pt, p, "quick");
        let n = b.rows.len();
        let new = b.text.replacen("evening", "late evening of a very long and quiet day in the middle of the summer", 1);
        b.retext(&new);
        assert!(b.rows.len() > n);
        assert!(b.rows.iter().all(|r| r.edges.iter().all(|e| e.1 <= b.width + 1.)));
        let (x, row) = b.caret(b.text.find("late").unwrap());
        assert!(x >= 0. && row > 0);
        assert_eq!(b.hit_in(x, row), b.text.find("late").unwrap());
        let mut e = d.clone();
        b.apply(&mut e);
        let t = pt.text(&e, p, &Default::default()).0;
        assert!(t.string(0..t.len(), true).contains("until the late evening of a very long and quiet day in the middle of the summer comes and"));
        // Deleting everything leaves the heading.
        b.retext("");
        let mut e = d.clone();
        b.apply(&mut e);
        assert!(pt.text(&e, p, &Default::default()).0.plain().trim().ends_with("alone"));
    }
    /// Words that are moved over a picture, or out of the part of the page they were cut to, can be seen.
    #[test]
    fn moved_words_are_on_top() {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 300., 300.);
        let mut pen = crate::draw::Pen::default();
        pen.say(&mut d, "Hello there", &Font::SANS, 20., 40., 240.);
        let (c, res) = (pen.out.clone(), pen.resources());
        let mut all = b"q 30 220 200 60 re W n\n".to_vec();
        all.extend(c);
        all.extend(b"\nQ\nq 0.9 0.2 0.2 rg 20 40 260 100 re f Q\n");
        d.set_page_content(p, &all);
        d.edit(p, |x| {
            x.set("Resources", res);
        });
        let mut pt = Painter::new();
        let (mut b, _) = open(&d, &mut pt, p, "Hello");
        b.set_box(Affine::translate((0., -150.)) * b.m, None, None);
        b.apply(&mut d);
        let t = pt.whole(&d, p, 1., &Paint::default());
        let dark = |y0: usize, y1: usize| (y0..y1).flat_map(|y| (0..300).map(move |x| (y * 300 + x) * 4)).filter(|i| t.rgba[*i] < 90).count();
        assert!(dark(20, 80) == 0 && dark(160, 260) > 100, "{} {}", dark(20, 80), dark(160, 260));
        assert!(pt.text(&d, p, &Default::default()).0.plain().contains("Hello there"));
    }
    #[test]
    fn another_width() {
        for align in [Align::Left, Align::Justify, Align::Center, Align::Right] {
            let (d, p) = sample(align);
            let mut pt = Painter::new();
            let (mut b, _) = open(&d, &mut pt, p, "quick");
            let (n, was, m) = (b.rows.len(), b.text.clone(), b.m);
            b.set_box(m, Some(160.), None);
            assert!(b.rows.len() > n && b.text == was, "{align:?}");
            let far = |b: &Block| b.rows.iter().flat_map(|r| &r.edges).fold((f64::MAX, 0f64), |a, e| (a.0.min(e.0), a.1.max(e.1)));
            // Spaces at the end of a line may stick out.
            let (x0, x1) = far(&b);
            assert!(x0 > -1. && x1 < 166. && x1 > 120., "{align:?} {x0} {x1}");
            assert!((b.area().x1 - 160.).abs() < 7., "{align:?} {:?}", b.area());
            let mut e = d.clone();
            b.apply(&mut e);
            let words = |s: String| s.split_whitespace().map(String::from).collect::<Vec<_>>();
            let now = pt.text(&e, p, &Default::default()).0.plain();
            assert_eq!(words(now), words(pt.text(&d, p, &Default::default()).0.plain()), "{align:?}");
            // Wider than it was, further down, and with room below.
            b.set_box(m * Affine::translate((0., 30.)), Some(330.), Some(200.));
            assert!(b.rows.len() <= n && b.area().y1 == 200. && b.words_height() < 200., "{align:?}");
        }
        // One line gets a width, and breaks.
        let (d, p) = sample(Align::Left);
        let (mut b, _) = open(&d, &mut Painter::new(), p, "stands");
        assert_eq!(b.rows.len(), 1);
        b.set_box(b.m, Some(70.), None);
        assert!(b.rows.len() > 1 && b.rows.iter().all(|r| r.edges.iter().all(|e| e.1 < 75.)));
    }
    #[test]
    fn looks() {
        let (d, p) = sample(Align::Left);
        let mut pt = Painter::new();
        let (mut b, _) = open(&d, &mut pt, p, "quick");
        let at = b.text.find("brown").unwrap();
        b.restyle(at..at + 5, &|l| l.set_color([1., 0., 0.]));
        b.restyle(at..at + 5, &|l| l.set_font("Times", true, false));
        let mut e = d.clone();
        b.apply(&mut e);
        let s = pt.scene(&e, p, false, &Default::default());
        let r = s.runs.iter().find(|r| r.fill == [255, 0, 0]).unwrap();
        assert!(s.fonts[r.font as usize].name.contains("Times"));
        assert!(pt.text(&e, p, &Default::default()).0.plain().contains("quick brown fox"));
    }
    /// Each cell of a table is written in alone, also where words stand close to the lines.
    #[test]
    fn cells_are_apart() {
        use crate::flow::{Block as Out, Cell, Look as Style, Paper, Para, Table, put};
        let l = Style::default();
        let cell = |t: &str| Cell { paras: vec![Para { after: 0., ..Para::plain(t, &l) }], span: 1, back: None };
        let row = |v: [&str; 4]| v.map(cell).to_vec();
        let rows = vec![row(["Rain (mm)", "Caught (litres)", "Used (litres)", "Left in the tank"]), row(["1.", "4,392", "2,100", "2,292"]), row(["2.", "3,456", "2,300 and some more", "3,448"])];
        let mut d = Doc::blank();
        put(&mut d, &[Out::Table(Table { rows, widths: vec![62., 78., 70., 84.], line: Some([0.5; 3]), pad: 3., head: 1, ..Table::default() })], &Paper::default());
        let page = d.page_ids()[0];
        let mut p = Painter::new();
        let (t, s) = p.text(&d, page, &Default::default());
        let of = |t: &PageText, b: &crate::text::Block| t.string(t.lines[b.lines.start].chars.start..t.lines[b.lines.end - 1].chars.end, true);
        let v: Vec<String> = t.blocks.iter().map(|b| of(&t, b)).collect();
        assert_eq!(v, ["Rain (mm)", "Caught (litres)", "Used (litres)", "Left in the tank", "1.", "4,392", "2,100", "2,292", "2.", "3,456", "2,300 and some more", "3,448"]);
        let mut b = Block::open(&d, &mut p, page, &t, &Arc::new(s), 1).expect("a cell");
        b.retext("Kept (litres)");
        b.apply(&mut d);
        let (t, _) = p.text(&d, page, &Default::default());
        assert!(t.plain().contains("Kept (litres)\n") && t.plain().contains("Rain (mm)\n") && t.plain().contains("Used (litres)\n"), "{}", t.plain());
        // One letter to a box is one word.
        let mut pen = crate::draw::Pen::default();
        for (i, c) in "RAIN7".chars().enumerate() {
            let x = 100. + i as f64 * 14.;
            pen.line([0.; 3]);
            pen.width(0.5);
            pen.rect(kurbo::Rect::new(x, 100., x + 14., 116.));
            pen.paint(false, true);
            pen.say(&mut d, &c.to_string(), &crate::fonts::Font::SANS, 11., x + 3., 104.);
        }
        let form = pen.form(kurbo::Rect::new(0., 0., 595., 842.));
        let form = d.add(form);
        d.stamp_page(page, form, Affine::IDENTITY, false, None);
        let (t, _) = p.text(&d, page, &Default::default());
        assert!(t.plain().lines().any(|l| l.replace(' ', "") == "RAIN7"), "{}", t.plain());
    }

    #[test]
    fn replace_everywhere() {
        let (mut d, p) = sample(Align::Justify);
        let mut pt = Painter::new();
        let q = crate::search::Query { words: "river".into(), whole: true, case: false, exact: false };
        assert_eq!(replace_on_page(&mut d, &mut pt, p, &q, "seashore"), 2);
        let t = pt.text(&d, p, &Default::default()).0.plain();
        assert!(!t.contains("river") && t.matches("seashore").count() == 2, "{t}");
    }
}
