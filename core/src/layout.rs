//! What a page is made of: headings, paragraphs, lists, tables and pictures, for use in other programs.

use crate::annots::Kind;
use crate::content::{ItemKind, Scene};
use crate::doc::Doc;
use crate::flow::{Block as Out, Cell, Look, Paper, Para, Section, Span, Table};
use crate::fonts::Align;
use crate::obj::*;
use crate::outline::Target;
use crate::render::{Paint, Painter};
use crate::text::{MADE, PageText, is_bullet};
use kurbo::{Affine, Point, Rect};
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;
use std::sync::Arc;

/// A part of a page and where it stands: as seen, in points, y down.
#[derive(Clone, Debug)]
pub struct Part {
    pub what: What,
    pub rect: Rect,
}
#[derive(Clone, Debug)]
pub enum What {
    Para(Para),
    Table(Table),
    Picture(Arc<Vec<u8>>),
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub size: (f64, f64),
    pub parts: Vec<Part>,
    /// Its place in the document, from 0.
    pub nr: usize,
    /// Lines from the edges, above and below, that are said here once for all pages.
    pub edge: [Vec<Part>; 2],
}

/// What to look for.
#[derive(Clone, Copy, Debug)]
pub struct Taste {
    pub pictures: bool,
    /// Tables without lines too, known by their columns.
    pub open_tables: bool,
}
impl Default for Taste {
    fn default() -> Self {
        Self { pictures: true, open_tables: true }
    }
}

/// The name of a family as people write it: `Times New Roman` for `ABCDEF+TimesNewRomanPS-BoldMT`.
pub fn family_name(n: &str) -> String {
    let n = n.split_once('+').filter(|x| x.0.len() == 6).map_or(n, |x| x.1);
    let n = n.split(['-', ',']).next().unwrap_or(n);
    let mut n = n.trim_end_matches("MT").trim_end_matches("PS").to_string();
    for t in ["BoldItalic", "BoldOblique", "Bold", "Italic", "Oblique", "Regular"] {
        if n.len() > t.len() && n.ends_with(t) {
            n.truncate(n.len() - t.len());
        }
    }
    let mut out = String::new();
    for c in n.chars() {
        if c.is_uppercase() && out.chars().last().is_some_and(char::is_lowercase) {
            out.push(' ');
        }
        out.push(c);
    }
    let out = out.trim().to_string();
    if out.is_empty() { "Helvetica".into() } else { out }
}

struct Read<'a> {
    text: &'a PageText,
    scene: &'a Scene,
    m: Affine,
    /// The box of each line as seen.
    lines: Vec<Rect>,
    links: Vec<(Rect, String)>,
    names: Vec<String>,
}

impl Read<'_> {
    fn char_rect(&self, l: usize, i: usize) -> Rect {
        let l = &self.text.lines[l];
        let c = &self.text.chars[i];
        let q = l.quad(c.a, c.b);
        q.iter().fold(Rect::from_points(self.m * q[0], self.m * q[0]), |r, p| r.union_pt(self.m * *p))
    }
    fn look(&self, i: usize, page_point: Point) -> Look {
        let g = &self.scene.glyphs[self.text.chars[i].glyph as usize];
        let r = &self.scene.runs[g.run as usize];
        let f = &self.scene.fonts[r.font as usize];
        let link = self.links.iter().find(|l| l.0.contains(page_point)).map(|l| l.1.clone());
        Look {
            family: self.names[r.font as usize].clone(),
            bold: f.bold,
            italic: f.italic,
            size: (r.up.hypot() * 2.).round() / 2.,
            color: r.fill.map(|c| c as f32 / 255.),
            link,
            ..Look::default()
        }
    }
    /// The words of some stretches, joined as one paragraph.
    fn spans(&self, parts: &[(usize, Range<usize>)]) -> Vec<Span> {
        let mut out: Vec<Span> = vec![];
        for (n, (l, r)) in parts.iter().enumerate() {
            let line = &self.text.lines[*l];
            if n > 0
                && let Some(s) = out.last_mut()
            {
                let small = self.text.chars[r.clone()].first().is_some_and(|c| c.ch.is_lowercase());
                if s.text.ends_with('\u{ad}') || s.text.ends_with('-') && small {
                    s.text.pop();
                } else if !s.text.ends_with(' ') && !s.text.chars().last().is_some_and(crate::script::is_cjk) {
                    s.text.push(' ');
                }
            }
            for i in r.clone() {
                let c = &self.text.chars[i];
                if c.ch == '\n' {
                    continue;
                }
                if c.glyph == MADE || c.ch == ' ' {
                    match out.last_mut() {
                        Some(s) if !s.text.ends_with(' ') => s.text.push(' '),
                        _ => {}
                    }
                    continue;
                }
                let g = &self.scene.glyphs[c.glyph as usize];
                let mut k = self.look(i, self.m * line.at((c.a + c.b) / 2., (line.lo + line.hi) / 2.));
                // Raised and lowered signs.
                let off = (g.p - line.base).dot(line.up);
                if k.size < line.size as f64 * 0.8 && off.abs() > line.size as f64 * 0.08 {
                    k.rise = off / k.size.max(1.);
                    k.size = (line.size as f64 * 2.).round() / 2.;
                }
                match out.last_mut() {
                    Some(s) if s.look == k => s.text.push(c.ch),
                    _ => out.push(Span { text: c.ch.to_string(), look: k }),
                }
            }
        }
        if let Some(s) = out.last_mut() {
            let n = s.text.trim_end().len();
            s.text.truncate(n);
        }
        out.retain(|s| !s.text.is_empty());
        out
    }
}

/// Find out what a page is made of.
pub fn read_page(doc: &Doc, painter: &mut Painter, page: Id, taste: &Taste) -> Page {
    let scene = painter.scene(doc, page, true, &doc.layers_off(&Default::default()));
    let text = PageText::new(&scene, doc.crop_box(page));
    let m = doc.page_matrix(page);
    let size = doc.page_size(page);
    let lines = text
        .lines
        .iter()
        .map(|l| {
            let (mut a, mut b) = (f32::MAX, f32::MIN);
            for c in text.chars[l.chars.clone()].iter().filter(|c| c.glyph != MADE) {
                a = a.min(c.a);
                b = b.max(c.b);
            }
            if a > b {
                (a, b) = (0., 0.);
            }
            let q = l.quad(a, b);
            q.iter().fold(Rect::from_points(m * q[0], m * q[0]), |r, p| r.union_pt(m * *p))
        })
        .collect();
    let links = doc
        .annots(page)
        .into_iter()
        .filter(|a| a.kind == Kind::Link)
        .filter_map(|a| match a.target {
            Some(Target::Web(w)) => Some((m.transform_rect_bbox(a.rect), w)),
            _ => None,
        })
        .collect();
    let names = scene.fonts.iter().map(|f| family_name(&f.name)).collect();
    let r = Read { text: &text, scene: &scene, m, lines, links, names };

    let mut used = vec![false; r.lines.len()];
    // Sideways and slanted words do not belong into the flow.
    let level: Vec<bool> = text.lines.iter().map(|l| (m * (l.base + l.dir) - m * l.base).atan2().abs() < 0.05).collect();
    let mut parts: Vec<Part> = vec![];
    for g in grids(&scene, m) {
        if let Some(t) = grid_table(&r, &g, &mut used, &level) {
            parts.push(t);
        }
    }
    if taste.open_tables {
        parts.extend(open_tables(&r, &mut used, &level));
    }
    if taste.pictures {
        parts.extend(pictures(doc, painter, page, &r, &mut used, size, &parts.iter().map(|p| p.rect).collect::<Vec<_>>()));
    }
    let paras = paragraphs(&r, &used, size);
    let nr = doc.page_ids().iter().position(|i| *i == page).unwrap_or(0);
    Page { size, parts: in_order(paras, parts), nr, ..Page::default() }
}

/// Tables and pictures take their place between the paragraphs.
fn in_order(paras: Vec<Part>, mut rest: Vec<Part>) -> Vec<Part> {
    let mut out = paras;
    rest.sort_by(|a, b| a.rect.y0.total_cmp(&b.rect.y0).then(a.rect.x0.total_cmp(&b.rect.x0)));
    for p in rest {
        let over = |q: &Rect| q.x0 < p.rect.x1 && q.x1 > p.rect.x0;
        // Right after the last part above it in the same column, or before the first one below it.
        let after = out.iter().rposition(|o| over(&o.rect) && o.rect.center().y < p.rect.y0 + 2.);
        let before = out.iter().position(|o| over(&o.rect) && o.rect.center().y > p.rect.y0);
        let at = match (after, before) {
            (Some(a), _) => a + 1,
            (None, Some(b)) => b,
            _ => out.iter().position(|o| o.rect.y0 > p.rect.y0).unwrap_or(out.len()),
        };
        out.insert(at, p);
    }
    out
}

// ---- Paragraphs --------------------------------------------------------------------------

fn paragraphs(r: &Read, used: &[bool], (pw, _): (f64, f64)) -> Vec<Part> {
    let t = r.text;
    let mut out = vec![];
    // The column that all words of the page stand in.
    let mut edge = (f64::MAX, f64::MIN);
    for (i, l) in r.lines.iter().enumerate() {
        if !used[i] {
            edge = (edge.0.min(l.x0), edge.1.max(l.x1));
        }
    }
    for b in &t.blocks {
        let mut at: Vec<usize> = vec![];
        let v: Vec<usize> = b.lines.clone().filter(|l| !used[*l]).collect();
        for (n, l) in v.iter().enumerate() {
            at.push(*l);
            let end = match v.get(n + 1) {
                None => true,
                Some(k) => {
                    let (a, z) = (&t.lines[*l], &t.lines[*k]);
                    *k != l + 1 || t.ends_early(*l, b) || starts_item(t, *k) || (a.size / z.size - 1.).abs() > 0.18 || !same_weight(r, *l, *k)
                }
            };
            if end {
                out.extend(paragraph(r, &std::mem::take(&mut at), b.lines.clone(), edge, pw));
            }
        }
    }
    out
}
fn same_weight(r: &Read, a: usize, b: usize) -> bool {
    // A bold line of its own above plain ones is a heading.
    let bold = |l: usize| {
        let (mut n, mut k) = (0, 0);
        for c in r.text.chars[r.text.lines[l].chars.clone()].iter().filter(|c| c.glyph != MADE && c.ch != ' ') {
            n += 1;
            let g = &r.scene.glyphs[c.glyph as usize];
            k += r.scene.fonts[r.scene.runs[g.run as usize].font as usize].bold as usize;
        }
        (k * 10 > n * 9, k * 10 < n)
    };
    let (x, y) = (bold(a), bold(b));
    !(x.0 && y.1 || x.1 && y.0)
}
fn starts_item(t: &PageText, l: usize) -> bool {
    first_word(t, l).is_some_and(|w| is_bullet(&w.0) && w.1 < t.lines[l].chars.end - 1)
}
/// The first word of a line, and where it ends.
fn first_word(t: &PageText, l: usize) -> Option<(String, usize)> {
    let mut s = String::new();
    for i in t.lines[l].chars.clone() {
        let c = t.chars[i];
        if c.ch == ' ' || c.ch == '\n' {
            return (!s.is_empty()).then_some((s, i));
        }
        s.push(c.ch);
        if s.chars().count() == 1 && c.glyph != MADE {
            // A bullet may stand without a space, only with a gap.
            let next = t.chars.get(i + 1).filter(|n| i + 1 < t.lines[l].chars.end && n.glyph != MADE);
            if let Some(n) = next
                && is_bullet(&s)
                && !matches!(c.ch, '-' | '*' | '–' | '—' | '·')
                && n.a - c.b > t.lines[l].size * 0.15
            {
                return Some((s, i + 1));
            }
        }
    }
    None
}

fn paragraph(r: &Read, v: &[usize], block: Range<usize>, edge: (f64, f64), pw: f64) -> Option<Part> {
    let t = r.text;
    let rect = v.iter().map(|l| r.lines[*l]).reduce(|a, b| a.union(b))?;
    let mut parts: Vec<(usize, Range<usize>)> = v.iter().map(|l| (*l, t.lines[*l].chars.clone())).collect();
    let mut p = Para { after: 0., ..Para::default() };
    let rtl = t.lines[v[0]].rtl;
    // Paragraphs from right to left follow the same rules, seen in a mirror.
    let flip = |q: Rect| if rtl { Rect::new(edge.0 + edge.1 - q.x1, q.y0, edge.0 + edge.1 - q.x0, q.y1) } else { q };
    let mut text_left = flip(r.lines[v[0]]).x0;
    if starts_item(t, v[0])
        && let Some((w, end)) = first_word(t, v[0])
    {
        let look = r.spans(&[(v[0], t.lines[v[0]].chars.start..end)]).first().map(|s| s.look.clone()).unwrap_or_default();
        // Signs of symbol fonts have no meaning outside of them.
        let w = if w.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || c == '\u{fffd}') { "•".to_string() } else { w };
        p.mark = Some(Span { text: w, look });
        let mut a = end;
        while a < parts[0].1.end && matches!(t.chars[a].ch, ' ' | '\u{a0}') {
            a += 1;
        }
        parts[0].1.start = a;
        if a < parts[0].1.end {
            text_left = flip(r.char_rect(v[0], a)).x0;
        }
    }
    p.spans = r.spans(&parts);
    if p.spans.is_empty() {
        return None;
    }
    let first = &t.lines[v[0]];
    p.rtl = rtl.then_some(true);
    // How the lines stand to each other and to the page.
    let em = first.size as f64;
    let (l0, l1) = edge;
    let near = |a: f64, b: f64| (a - b).abs() < em * 0.35;
    let rows: Vec<Rect> = v.iter().map(|l| flip(r.lines[*l])).collect();
    let group: Vec<Rect> = block.map(|l| flip(r.lines[l])).collect();
    let mid = |q: &Rect| (q.x0 + q.x1) / 2.;
    let centered = |v: &[Rect]| v.len() > 1 && v.iter().all(|q| near(mid(q), mid(&v[0]))) && v.iter().any(|q| !near(q.x0, v[0].x0));
    let page_mid = |q: &Rect| near(mid(q), (l0 + l1) / 2.) || !rtl && near(mid(q), pw / 2.);
    let short = |q: &Rect| q.x0 > l0 + (l1 - l0) * 0.08;
    p.align = if centered(&rows) || centered(&group) && rows.iter().all(|q| near(mid(q), mid(&group[0]))) || rows.len() == 1 && page_mid(&rows[0]) && short(&rows[0]) {
        Align::Center
    } else if rows.iter().all(|q| near(q.x1, l1)) && rows.iter().all(|q| q.x0 > l0 + (l1 - l0) * 0.35) {
        Align::Right
    } else if rows.len() > 2 && rows[..rows.len() - 1].iter().all(|q| near(q.x1, rows[0].x1)) && rows[1..].iter().all(|q| near(q.x0, rows[1].x0)) {
        Align::Justify
    } else {
        Align::Left
    };
    if matches!(p.align, Align::Left | Align::Justify) {
        let body = if rows.len() > 1 && p.mark.is_none() { rows[1..].iter().map(|q| q.x0).fold(f64::MAX, f64::min) } else { text_left };
        if p.mark.is_none() && rows.len() > 1 && !near(rows[0].x0, body) && (rows[0].x0 - body).abs() < em * 5. {
            p.first = rows[0].x0 - body;
        }
        p.left = body - l0;
        // Columns are not indents.
        if p.left > (l1 - l0) * 0.4 || p.left < em * 0.5 {
            p.left = 0.;
        }
        if p.mark.is_some() {
            p.left = p.left.max(18.);
        }
    }
    if rows.len() > 1 {
        let step = (rows[rows.len() - 1].y1 - rows[0].y1) / (rows.len() - 1) as f64;
        p.lead = (step / em).clamp(1., 2.4);
    }
    Some(Part { what: What::Para(p), rect })
}

// ---- Tables with lines -------------------------------------------------------------------

/// A net of level and upright lines.
pub(crate) struct Grid {
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
    /// Level lines: height, from, to.
    level: Vec<[f64; 3]>,
    upright: Vec<[f64; 3]>,
}

/// Join pieces of the same line.
pub(crate) fn tidy(mut v: Vec<[f64; 3]>) -> Vec<[f64; 3]> {
    v.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let mut out: Vec<[f64; 3]> = vec![];
    for l in v {
        let hit = out.iter_mut().rev().take_while(|o| l[0] - o[0] < 2.).find(|o| l[1] <= o[2] + 3. && l[2] >= o[1] - 3.);
        match hit {
            Some(o) => {
                o[1] = o[1].min(l[1]);
                o[2] = o[2].max(l[2]);
            }
            None => out.push(l),
        }
    }
    out
}
/// Positions that are nearly the same count as one.
fn places(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = vec![];
    for x in v {
        if out.last().is_none_or(|l| x - l > 3.5) {
            out.push(x);
        }
    }
    out
}

pub(crate) fn grids(s: &Scene, m: Affine) -> Vec<Grid> {
    let (mut h, mut v) = (vec![], vec![]);
    for r in &s.rules {
        let (a, b) = (m * r.a, m * r.b);
        if (a.y - b.y).abs() < 1. {
            h.push([(a.y + b.y) / 2., a.x.min(b.x), a.x.max(b.x)]);
        } else if (a.x - b.x).abs() < 1. {
            v.push([(a.x + b.x) / 2., a.y.min(b.y), a.y.max(b.y)]);
        }
        if h.len() + v.len() > 40_000 {
            return vec![];
        }
    }
    let mut h: Vec<_> = tidy(h);
    let mut v: Vec<_> = tidy(v);
    h.retain(|l| l[2] - l[1] > 8.);
    v.retain(|l| l[2] - l[1] > 5.);
    if h.len() * v.len() > 4_000_000 {
        return vec![];
    }
    // Lines that touch belong together.
    let n = h.len();
    let mut up: Vec<usize> = (0..n + v.len()).collect();
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    for (i, a) in h.iter().enumerate() {
        for (j, b) in v.iter().enumerate() {
            if b[0] > a[1] - 3. && b[0] < a[2] + 3. && a[0] > b[1] - 3. && a[0] < b[2] + 3. {
                let (x, y) = (root(&mut up, i), root(&mut up, n + j));
                up[x] = y;
            }
        }
    }
    let mut groups: FxHashMap<usize, (Vec<[f64; 3]>, Vec<[f64; 3]>)> = FxHashMap::default();
    for i in 0..n {
        let k = root(&mut up, i);
        groups.entry(k).or_default().0.push(h[i]);
    }
    for j in 0..v.len() {
        let k = root(&mut up, n + j);
        groups.entry(k).or_default().1.push(v[j]);
    }
    let mut out = vec![];
    for (_, (level, upright)) in groups {
        if level.len() < 2 || upright.is_empty() {
            continue;
        }
        let mut xs: Vec<f64> = upright.iter().map(|l| l[0]).collect();
        let mut ys: Vec<f64> = level.iter().map(|l| l[0]).collect();
        // The frame may be open at the sides.
        xs.push(level.iter().map(|l| l[1]).fold(f64::MAX, f64::min));
        xs.push(level.iter().map(|l| l[2]).fold(f64::MIN, f64::max));
        ys.push(upright.iter().map(|l| l[1]).fold(f64::MAX, f64::min));
        ys.push(upright.iter().map(|l| l[2]).fold(f64::MIN, f64::max));
        let (xs, ys) = (places(xs), places(ys));
        // A box around something is not a table.
        if xs.len() < 2 || ys.len() < 2 || (xs.len() - 1) * (ys.len() - 1) < 2 {
            continue;
        }
        out.push(Grid { xs, ys, level, upright });
    }
    out.sort_by(|a, b| a.ys[0].total_cmp(&b.ys[0]));
    out
}

impl Grid {
    pub fn rect(&self) -> Rect {
        Rect::new(self.xs[0], self.ys[0], self.xs[self.xs.len() - 1], self.ys[self.ys.len() - 1])
    }
    /// Is there a line to the right of this cell, and below it?
    pub fn wall(&self, row: usize, col: usize) -> bool {
        let (x, y) = (self.xs[col + 1], (self.ys[row] + self.ys[row + 1]) / 2.);
        self.upright.iter().any(|l| (l[0] - x).abs() < 3.6 && l[1] < y && l[2] > y)
    }
    pub fn floor(&self, row: usize, col: usize) -> bool {
        let (x, y) = ((self.xs[col] + self.xs[col + 1]) / 2., self.ys[row + 1]);
        self.level.iter().any(|l| (l[0] - y).abs() < 3.6 && l[1] < x && l[2] > x)
    }
}

/// A piece of a line of words inside a cell.
type Bit = (usize, Range<usize>, Rect);

fn grid_table(r: &Read, g: &Grid, used: &mut [bool], level: &[bool]) -> Option<Part> {
    let (rows, cols) = (g.ys.len() - 1, g.xs.len() - 1);
    if rows * cols > 60_000 {
        return None;
    }
    let area = g.rect();
    let mut cells: Vec<Vec<Bit>> = vec![vec![]; rows * cols];
    let mut taken = vec![];
    for (l, q) in r.lines.iter().enumerate() {
        if used[l] || !level[l] || !area.inflate(2., 2.).contains(q.center()) {
            continue;
        }
        let y = q.center().y;
        let row = g.ys.partition_point(|v| *v <= y).saturating_sub(1).min(rows - 1);
        // A line of words can run through several cells.
        let mut from = r.text.lines[l].chars.start;
        let mut col: Option<usize> = None;
        let mut put = |a: usize, b: usize, c: usize| {
            let (mut a, mut b) = (a, b);
            while a < b && r.text.chars[a].ch.is_whitespace() {
                a += 1;
            }
            while b > a && r.text.chars[b - 1].ch.is_whitespace() {
                b -= 1;
            }
            if a < b {
                let q = (a..b).filter(|i| r.text.chars[*i].glyph != MADE).map(|i| r.char_rect(l, i)).reduce(|x, y| x.union(y)).unwrap_or(*q);
                cells[row * cols + c].push((l, a..b, q));
            }
        };
        for i in r.text.lines[l].chars.clone() {
            let c = &r.text.chars[i];
            if c.glyph == MADE || c.ch == ' ' {
                continue;
            }
            let x = r.char_rect(l, i).center().x;
            let k = g.xs.partition_point(|v| *v <= x).saturating_sub(1).min(cols - 1);
            // Without a wall in between it is one cell.
            let same = col.is_some_and(|c| {
                let (a, b) = (c.min(k), c.max(k));
                (a..b).all(|j| !g.wall(row, j))
            });
            if col.is_some() && !same {
                put(from, i, col.unwrap_or(0));
                from = i;
                col = Some(k);
            } else if col.is_none() {
                col = Some(k);
            }
        }
        if let Some(c) = col {
            put(from, r.text.lines[l].chars.end, c);
        }
        taken.push(l);
    }
    let full = cells.iter().filter(|c| !c.is_empty()).count();
    // Lines of a drawing or a form without words in most places.
    if full < 2 || full * 8 < rows * cols {
        return None;
    }
    let mut out: Vec<Vec<Cell>> = vec![];
    let mut gaps: Vec<Vec<(f64, f64)>> = vec![vec![]; cols];
    for i in 0..rows {
        // Cells without a wall between them are one.
        let mut line: Vec<(usize, Vec<Bit>)> = vec![];
        let mut j = 0;
        while j < cols {
            let mut n = 1;
            while j + n < cols && !g.wall(i, j + n - 1) {
                n += 1;
            }
            let mut bits: Vec<Bit> = (j..j + n).flat_map(|k| std::mem::take(&mut cells[i * cols + k])).collect();
            bits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.start.cmp(&b.1.start)));
            line.push((n, bits));
            j += n;
        }
        // Without a line above, the cell belongs to the one above it.
        for s in split_rows(line) {
            let mut c = 0;
            out.push(
                s.into_iter()
                    .map(|(n, b)| {
                        if let Some(q) = b.iter().map(|x| x.2).reduce(|a, b| a.union(b)).filter(|_| n == 1) {
                            gaps[c].push((q.x0 - g.xs[c], g.xs[c + 1] - q.x1));
                        }
                        c += n;
                        Cell { paras: cell_paras(r, &b), span: n, back: None }
                    })
                    .collect(),
            );
        }
    }
    align_columns(&mut out, &gaps);
    // Cells that run down over several rows: their words may stand in the middle; they go to the top.
    if out.len() == rows {
        for j in 0..cols {
            let mut i = 0;
            while i < rows {
                let mut e = i;
                while e + 1 < rows && !g.floor(e, j) {
                    e += 1;
                }
                if e > i && out[i..=e].iter().all(|r| r.len() == cols) {
                    let hit: Vec<usize> = (i..=e).filter(|k| !out[*k][j].paras.is_empty()).collect();
                    if let [k] = hit[..]
                        && k != i
                    {
                        out[i][j].paras = std::mem::take(&mut out[k][j].paras);
                    }
                }
                i = e + 1;
            }
        }
    }
    out.retain(|r| r.iter().any(|c| !c.paras.is_empty()));
    taken.iter().for_each(|l| used[*l] = true);
    let widths = g.xs.windows(2).map(|w| w[1] - w[0]).collect();
    let (mut rows, mut widths) = drop_empty_columns(out, widths);
    let rtl = from_the_right(&mut rows, &mut widths);
    let head = head_rows(&rows);
    Some(Part { what: What::Table(Table { rows, widths, head, rtl: Some(rtl), ..Table::default() }), rect: area })
}

/// How the words of a column stand between its sides, by their distances from the two.
fn stands(v: &[(f64, f64)]) -> Align {
    // The words above a column often stand in another way than those in it.
    let v = if v.len() > 2 { &v[1..] } else { v };
    let Some(first) = v.first() else { return Align::Left };
    let spread = |f: fn(&(f64, f64)) -> f64| v.iter().map(f).fold(f64::MIN, f64::max) - v.iter().map(f).fold(f64::MAX, f64::min);
    let (l, r) = (spread(|x| x.0), spread(|x| x.1));
    if l < 1.5 && r < 1.5 {
        // All equally wide: the nearer side counts.
        return if first.0 < 9. || first.0 <= first.1 - 3. {
            Align::Left
        } else if (first.0 - first.1).abs() < 3. {
            Align::Center
        } else {
            Align::Right
        };
    }
    if l < 1.5 {
        Align::Left
    } else if r < 1.5 {
        Align::Right
    } else if spread(|x| x.0 - x.1) < 3. {
        Align::Center
    } else {
        Align::Left
    }
}
/// Give the cells the alignment of their columns.
fn align_columns(rows: &mut [Vec<Cell>], gaps: &[Vec<(f64, f64)>]) {
    let how: Vec<Align> = gaps.iter().map(|v| stands(v)).collect();
    for r in rows {
        let mut c = 0;
        for cell in r {
            if let Some(a) = how.get(c).filter(|_| cell.span <= 1) {
                for p in &mut cell.paras {
                    // Where the lines begin counts as left.
                    p.align = match a {
                        Align::Left if p.rtl == Some(true) => Align::Right,
                        Align::Right if p.rtl == Some(true) => Align::Left,
                        a => *a,
                    };
                }
            }
            c += cell.span.max(1);
        }
    }
}
/// In a table written from right to left the first column is the one at the right.
fn from_the_right(rows: &mut [Vec<Cell>], widths: &mut [f64]) -> bool {
    let rtl = crate::script::most_rtl(rows.iter().flatten().flat_map(|c| &c.paras).map(Para::text));
    if rtl {
        rows.iter_mut().for_each(|r| r.reverse());
        widths.reverse();
    }
    rtl
}

/// Many tables have lines between columns only: rows are known by words standing at the same height.
fn split_rows(line: Vec<(usize, Vec<Bit>)>) -> Vec<Vec<(usize, Vec<Bit>)>> {
    let mut base: Vec<(f64, f64, usize)> = vec![];
    for (_, b) in &line {
        let mut last = f64::MIN;
        for x in b {
            let (y, h) = (x.2.y1, x.2.height());
            if (y - last).abs() < h * 0.3 {
                continue;
            }
            last = y;
            match base.iter_mut().find(|q| (q.0 - y).abs() < h * 0.35) {
                Some(q) => q.2 += 1,
                None => base.push((y, h, 1)),
            }
        }
    }
    base.sort_by(|a, b| a.0.total_cmp(&b.0));
    let filled = line.iter().filter(|c| !c.1.is_empty()).count();
    let shared = base.iter().filter(|b| b.2 >= 2).count();
    // Most columns must have words at the same heights, otherwise it is one row with long words.
    let even = line.iter().filter(|c| c.1.len() * 2 >= shared.max(2)).count();
    if filled < 2 || shared < 2 || shared * 10 < base.len() * 6 || even * 2 < filled {
        return vec![line];
    }
    // Lines used by one column alone go with the row above.
    let starts: Vec<f64> = base.iter().filter(|b| b.2 >= 2).map(|b| b.0 - b.1 * 0.5).collect();
    let mut out: Vec<Vec<(usize, Vec<Bit>)>> = starts.iter().map(|_| line.iter().map(|c| (c.0, vec![])).collect()).collect();
    for (j, (_, b)) in line.into_iter().enumerate() {
        for x in b {
            let i = starts.partition_point(|y| *y <= x.2.y1).saturating_sub(1);
            out[i][j].1.push(x);
        }
    }
    out
}

fn cell_paras(r: &Read, b: &[Bit]) -> Vec<Para> {
    let mut out: Vec<Para> = vec![];
    let mut at: Vec<(usize, Range<usize>)> = vec![];
    let mut last: Option<Rect> = None;
    let flush = |at: &mut Vec<(usize, Range<usize>)>, out: &mut Vec<Para>| {
        let v = std::mem::take(at);
        let spans = r.spans(&v);
        if !spans.is_empty() {
            let rtl = r.text.lines[v[0].0].rtl.then_some(true);
            out.push(Para { spans, after: 0., rtl, ..Para::default() });
        }
    };
    for (l, w, q) in b {
        if let Some(p) = last
            && q.y0 - p.y1 > p.height() * 0.9
        {
            flush(&mut at, &mut out);
        }
        last = Some(*q);
        at.push((*l, w.clone()));
    }
    flush(&mut at, &mut out);
    // Numbers stand at the right in most tables; words that stand there are kept so.
    out
}

fn drop_empty_columns(mut rows: Vec<Vec<Cell>>, mut widths: Vec<f64>) -> (Vec<Vec<Cell>>, Vec<f64>) {
    let mut j = widths.len();
    while j > 0 {
        j -= 1;
        if widths.len() < 2 {
            break;
        }
        // Column `j` is empty when no cell that starts there has words, and none ends in it alone.
        let empty = rows.iter().all(|r| {
            let mut at = 0;
            for c in r {
                let n = c.span.max(1);
                if (at..at + n).contains(&j) {
                    return n > 1 || c.paras.is_empty();
                }
                at += n;
            }
            true
        });
        if !empty {
            continue;
        }
        for r in &mut rows {
            let mut at = 0;
            for k in 0..r.len() {
                let n = r[k].span.max(1);
                if (at..at + n).contains(&j) {
                    if n > 1 {
                        r[k].span = n - 1;
                    } else {
                        r.remove(k);
                    }
                    break;
                }
                at += n;
            }
        }
        let w = widths.remove(j);
        let k = j.min(widths.len() - 1);
        widths[k] += w;
    }
    (rows, widths)
}

/// How many rows at the top name the columns.
fn head_rows(rows: &[Vec<Cell>]) -> usize {
    let bold = |r: &Vec<Cell>| {
        let v: Vec<&Span> = r.iter().flat_map(|c| &c.paras).flat_map(|p| &p.spans).collect();
        !v.is_empty() && v.iter().all(|s| s.look.bold)
    };
    let words = |r: &Vec<Cell>| r.iter().filter(|c| !c.paras.is_empty()).all(|c| number(&c.paras.iter().map(Para::text).collect::<String>()).is_none());
    let n = rows.iter().take(3).take_while(|r| bold(r)).count();
    if n > 0 && n < rows.len() {
        return n;
    }
    let many = rows.iter().skip(1).filter(|r| !words(r)).count();
    (rows.len() > 2 && words(&rows[0]) && many * 2 > rows.len() - 1) as usize
}

// ---- Tables without lines ----------------------------------------------------------------

struct Line {
    y: f64,
    h: f64,
    at: Vec<usize>,
}

fn open_tables(r: &Read, used: &mut [bool], level: &[bool]) -> Vec<Part> {
    let mut v: Vec<usize> = (0..r.lines.len()).filter(|l| !used[*l] && level[*l] && r.lines[*l].width() > 0.5).collect();
    v.sort_by(|a, b| r.lines[*a].y1.total_cmp(&r.lines[*b].y1));
    let mut rows: Vec<Line> = vec![];
    for l in v {
        let q = r.lines[l];
        match rows.last_mut().filter(|o| (q.y1 - o.y).abs() < q.height().min(o.h) * 0.35) {
            Some(o) => o.at.push(l),
            None => rows.push(Line { y: q.y1, h: q.height(), at: vec![l] }),
        }
    }
    rows.iter_mut().for_each(|o| o.at.sort_by(|a, b| r.lines[*a].x0.total_cmp(&r.lines[*b].x0)));
    let mut out = vec![];
    let mut i = 0;
    while i < rows.len() {
        if rows[i].at.len() < 2 {
            i += 1;
            continue;
        }
        // As far down as rows with gaps go on, with single words of longer cells in between.
        let mut e = i + 1;
        let mut end = e;
        let mut single = 0;
        while e < rows.len() && rows[e].y - rows[e - 1].y < rows[e].h.max(rows[e - 1].h) * 3.2 {
            if rows[e].at.len() >= 2 {
                single = 0;
                end = e + 1;
            } else {
                single += 1;
                if single > 2 {
                    break;
                }
            }
            e += 1;
        }
        // The last cells may have a second line.
        while end < rows.len() && rows[end].at.len() < 2 && rows[end].y - rows[end - 1].y < rows[end].h * 1.35 && {
            let q = r.lines[rows[end].at[0]];
            q.x0 > r.lines[rows[i].at[0]].x0 + 10.
        } {
            end += 1;
        }
        match open_table(r, &rows[i..end]) {
            Some(p) => {
                rows[i..end].iter().flat_map(|o| &o.at).for_each(|l| used[*l] = true);
                out.push(p);
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

fn open_table(r: &Read, rows: &[Line]) -> Option<Part> {
    let several = rows.iter().filter(|o| o.at.len() >= 2).count();
    if rows.len() < 2 || several < 2 {
        return None;
    }
    // Stripes that no words cross are the gaps between columns.
    let mut spans: Vec<(f64, f64)> = rows.iter().filter(|o| o.at.len() >= 2).flat_map(|o| &o.at).map(|l| (r.lines[*l].x0, r.lines[*l].x1)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let em = rows.iter().map(|o| o.h).fold(f64::MAX, f64::min);
    let mut cols: Vec<(f64, f64)> = vec![];
    for (a, b) in spans {
        match cols.last_mut().filter(|c| a < c.1 + em * 0.5) {
            Some(c) => c.1 = c.1.max(b),
            None => cols.push((a, b)),
        }
    }
    let n = cols.len();
    if n < 2 || (n == 2 && several < 3) {
        return None;
    }
    let col = |x: f64| cols.iter().position(|c| x <= c.1 + em * 0.25).unwrap_or(n - 1);
    // Text set in columns has long lines in each; a table has short cells.
    let letters: usize = rows.iter().flat_map(|o| &o.at).map(|l| r.text.lines[*l].chars.len()).sum();
    let bits: usize = rows.iter().map(|o| o.at.len()).sum();
    let numbers = rows.iter().flat_map(|o| &o.at).filter(|l| number(r.text.string(r.text.lines[**l].chars.clone(), true).trim()).is_some()).count();
    if letters / bits.max(1) > 30 && numbers * 4 < bits {
        return None;
    }
    let mut out: Vec<Vec<Vec<Bit>>> = vec![];
    let mut last = f64::MIN;
    let back = crate::script::most_rtl(rows.iter().flat_map(|o| &o.at).map(|l| r.text.string(r.text.lines[*l].chars.clone(), true)));
    for o in rows {
        let mut line: Vec<Vec<Bit>> = vec![vec![]; n];
        for l in &o.at {
            let q = r.lines[*l];
            line[col(q.center().x)].push((*l, r.text.lines[*l].chars.clone(), q));
        }
        // The second line of a long cell: nothing in the first column, and close to the line above.
        let filled = line.iter().filter(|c| !c.is_empty()).count();
        if line[if back { n - 1 } else { 0 }].is_empty()
            && filled * 2 <= n
            && o.y - last < o.h * 1.4
            && let Some(p) = out.last_mut()
        {
            line.into_iter().enumerate().for_each(|(j, mut c)| p[j].append(&mut c));
        } else {
            out.push(line);
        }
        last = o.y;
    }
    if out.len() < 2 || out.len() < 3 && n < 3 {
        return None;
    }
    let rect = rows.iter().flat_map(|o| &o.at).map(|l| r.lines[*l]).reduce(|a, b| a.union(b))?;
    let mut gaps: Vec<Vec<(f64, f64)>> = vec![vec![]; n];
    let mut rows: Vec<Vec<Cell>> = vec![];
    for r2 in out {
        for (j, b) in r2.iter().enumerate() {
            if let Some(q) = b.iter().map(|x| x.2).reduce(|a, b| a.union(b)) {
                gaps[j].push((q.x0 - cols[j].0, cols[j].1 - q.x1));
            }
        }
        rows.push(r2.into_iter().map(|b| Cell { paras: cell_paras(r, &b), span: 1, back: None }).collect());
    }
    align_columns(&mut rows, &gaps);
    let mut widths: Vec<f64> = (0..n).map(|j| if j + 1 < n { cols[j + 1].0 - cols[j].0 } else { cols[j].1 - cols[j].0 }).collect();
    let rtl = from_the_right(&mut rows, &mut widths);
    let head = head_rows(&rows);
    Some(Part { what: What::Table(Table { rows, widths, head, line: None, rtl: Some(rtl), ..Table::default() }), rect })
}

// ---- Pictures ----------------------------------------------------------------------------

fn pictures(doc: &Doc, painter: &mut Painter, page: Id, r: &Read, used: &mut [bool], (pw, ph): (f64, f64), tables: &[Rect]) -> Vec<Part> {
    let mut out = vec![];
    let whole = pw * ph;
    let words = r.text.len() > 60;
    let sheet = Rect::new(0., 0., pw, ph);
    let mut done: FxHashSet<(Id, i64, i64)> = FxHashSet::default();
    for i in &r.scene.items {
        let ItemKind::Image { id: Some(id), mask: false, .. } = i.kind else { continue };
        let q = r.m.transform_rect_bbox(i.bbox).intersect(sheet);
        // Too small to matter, or the paper that everything stands on.
        if q.width() < 14. || q.height() < 14. || q.area() > whole * 0.85 && words {
            continue;
        }
        if !done.insert((id, q.x0 as i64, q.y0 as i64)) {
            continue;
        }
        if let Some(b) = painter.kept_file(doc, id) {
            out.push(Part { what: What::Picture(b), rect: q });
        }
    }
    // Drawings are many shapes close together. The page is laid out in small squares for that.
    const S: f64 = 6.;
    let (cw, ch) = ((pw / S).ceil() as usize + 1, (ph / S).ceil() as usize + 1);
    if cw * ch < 4_000_000 {
        let mut grid = vec![0u32; cw * ch];
        let mut boxes = vec![];
        for i in &r.scene.items {
            if !matches!(i.kind, ItemKind::Path { .. } | ItemKind::Shade) {
                continue;
            }
            let q = r.m.transform_rect_bbox(i.bbox).intersect(sheet);
            if q.area() > whole * 0.7 || q.width() < 0. || q.height() < 0. || tables.iter().any(|t| t.inflate(4., 4.).union(q) == t.inflate(4., 4.)) {
                continue;
            }
            // White paper under a picture says nothing, and neither does a line across the page.
            let plain = matches!(i.kind, ItemKind::Path { fill: true, stroke: false }) && i.fill == [255; 3];
            if plain || (q.height() < 2. && q.width() > pw * 0.3) || (q.width() < 2. && q.height() > ph * 0.3) {
                continue;
            }
            boxes.push(q);
            for y in (q.y0 / S) as usize..=((q.y1 / S) as usize).min(ch - 1) {
                for x in (q.x0 / S) as usize..=((q.x1 / S) as usize).min(cw - 1) {
                    grid[y * cw + x] += 1;
                }
            }
        }
        if boxes.len() >= 5 {
            for q in islands(&mut grid, cw, ch, S) {
                let n = boxes.iter().filter(|b| q.contains(b.center())).count();
                if n < 5 || q.width() < 40. || q.height() < 40. || out.iter().any(|p: &Part| p.rect.contains(q.center())) {
                    continue;
                }
                let inside: Vec<usize> = (0..r.lines.len()).filter(|l| !used[*l] && q.contains(r.lines[*l].center())).collect();
                let text: f64 = inside.iter().map(|l| r.lines[*l].area()).sum();
                // A colored box with words in it is no drawing.
                if text > q.area() * 0.22 {
                    continue;
                }
                // Labels at the edges belong to it.
                let mut q = q;
                for l in 0..r.lines.len() {
                    if !used[l] && r.lines[l].width() < q.width() * 0.4 && q.inflate(6., 6.).contains(r.lines[l].center()) {
                        q = q.union(r.lines[l]);
                    }
                }
                let q = q.inflate(2., 2.).intersect(sheet);
                let k = (200. / 72.0_f64).min(3000. / q.width().max(q.height()));
                let m = Affine::scale(k) * Affine::translate((-q.x0, -q.y0)) * r.m;
                let t = painter.draw(doc, page, m, (q.width() * k).ceil() as u16, (q.height() * k).ceil() as u16, &Paint { notes: false, ..Paint::default() });
                let px = crate::images::Pixels { w: t.w as u32, h: t.h as u32, n: 3, data: t.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect() };
                for l in 0..r.lines.len() {
                    if q.contains(r.lines[l].center()) {
                        used[l] = true;
                    }
                }
                out.push(Part { what: What::Picture(Arc::new(crate::images::to_png(&px))), rect: q });
            }
        }
    }
    out
}

/// Groups of touching squares, as boxes.
fn islands(g: &mut [u32], w: usize, h: usize, s: f64) -> Vec<Rect> {
    let mut out = vec![];
    let mut todo = vec![];
    for i in 0..g.len() {
        if g[i] == 0 {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        todo.push(i);
        g[i] = 0;
        while let Some(k) = todo.pop() {
            let (x, y) = (k % w, k / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            for dy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for dx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = dy * w + dx;
                    if g[j] != 0 {
                        g[j] = 0;
                        todo.push(j);
                    }
                }
            }
        }
        out.push(Rect::new(x0 as f64 * s, y0 as f64 * s, (x1 + 1) as f64 * s, (y1 + 1) as f64 * s));
    }
    out
}

/// A picture as a file of its own: photos as they are, everything else as PNG.
pub fn picture_file(doc: &Doc, painter: &mut Painter, id: Id) -> Option<Vec<u8>> {
    let o = doc.get(id);
    let s = o.as_stream()?;
    let f = doc.key(&s.dict, "Filter");
    let only = match &*f {
        Obj::Name(n) => n == "DCTDecode",
        Obj::Arr(v) => v.len() == 1 && v[0].as_name().is_some_and(|n| n == "DCTDecode"),
        _ => false,
    };
    let cmyk = doc.key(&s.dict, "ColorSpace").as_name().is_some_and(|n| n == "DeviceCMYK") || s.dict.has("Decode");
    if only && !cmyk && !s.dict.has("SMask") && !s.dict.has("Mask") {
        return doc.stream_raw(id).filter(|b| b.starts_with(&[0xff, 0xd8]));
    }
    painter.image(doc, id).map(|p| crate::images::to_png(&p))
}

// ---- Putting pages together --------------------------------------------------------------

/// The size of the plain text and those of the headings.
struct Levels {
    body: f64,
    large: Vec<i64>,
}
pub(crate) fn largest(p: &Para) -> f64 {
    p.spans.iter().map(|s| s.look.size).fold(0., f64::max)
}
/// The size of most letters is that of the plain text; larger ones are headings.
pub(crate) fn body_size(pages: &[Page]) -> f64 {
    let mut sizes: FxHashMap<i64, usize> = FxHashMap::default();
    for p in pages.iter().flat_map(|p| &p.parts) {
        if let What::Para(p) = &p.what {
            p.spans.iter().for_each(|s| *sizes.entry((s.look.size * 2.) as i64).or_default() += s.text.len());
        }
    }
    sizes.iter().max_by_key(|s| (*s.1, *s.0)).map_or(11., |s| *s.0 as f64 / 2.)
}
impl Levels {
    fn new(pages: &[Page]) -> Self {
        let mut me = Self { body: body_size(pages), large: vec![] };
        let mut v: Vec<i64> = pages
            .iter()
            .flat_map(|p| &p.parts)
            .filter_map(|p| if let What::Para(p) = &p.what { me.is_head(p).then(|| (largest(p) * 2.) as i64) } else { None })
            .collect();
        v.sort_unstable();
        v.dedup();
        // Sizes that differ by little are the same level.
        for s in v.into_iter().rev() {
            if me.large.last().is_none_or(|l| (*l - s) as f64 > *l as f64 * 0.08) {
                me.large.push(s);
            }
        }
        me
    }
    fn is_head(&self, p: &Para) -> bool {
        largest(p) > self.body * 1.12 && p.text().chars().count() < 180 && p.mark.is_none()
    }
    fn of(&self, p: &Para, height: f64) -> u8 {
        if self.is_head(p) {
            let s = largest(p) * 2.;
            return (self.large.iter().position(|l| s >= *l as f64 * 0.92).unwrap_or(self.large.len()) + 1).min(6) as u8;
        }
        let t = p.text();
        let bold = p.mark.is_none() && p.spans.iter().all(|s| s.look.bold);
        let one = t.chars().count() < 90 && !t.ends_with(['.', ',', ';']) && height < largest(p) * 1.8;
        if bold && one { (self.large.len() + 1).min(6) as u8 } else { 0 }
    }
}

/// One text from the pages of a document: headings get their levels, page numbers go, running
/// titles are said once, and paragraphs that run over the end of a page are joined.
pub fn join(pages: Vec<Page>, breaks: bool) -> Vec<Out> {
    sections(pages, breaks, false).into_iter().flat_map(|s| s.blocks).collect()
}

/// The same, apart for each size of paper. With `headers`, what stands on page after page
/// becomes a header or footer.
pub fn sections(mut pages: Vec<Page>, breaks: bool, headers: bool) -> Vec<Section> {
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 4. && (a.1 - b.1).abs() < 4.;
    let mut runs: Vec<Range<usize>> = vec![];
    for (i, p) in pages.iter().enumerate() {
        match runs.last_mut().filter(|r| same(pages[r.end - 1].size, p.size)) {
            Some(r) => r.end = i + 1,
            None => runs.push(i..i + 1),
        }
    }
    let edges = crate::running::take(&mut pages, &runs, headers);
    let levels = Levels::new(&pages);
    let mut it = pages.into_iter();
    let one = |(r, e): (&Range<usize>, _)| {
        let v: Vec<Page> = it.by_ref().take(r.len()).collect();
        let paper = paper_of(&v);
        Section { strips: crate::running::strips(e, &paper), blocks: flow(v, &levels, breaks), paper }
    };
    runs.iter().zip(edges).map(one).collect()
}

/// Paper with margins as wide as the pages leave them.
fn paper_of(v: &[Page]) -> Paper {
    let (w, h) = v[0].size;
    let mut m = [f64::MAX; 4];
    for r in v.iter().flat_map(|p| &p.parts).filter(|p| !matches!(p.what, What::Picture(_))).map(|p| p.rect) {
        for (m, k) in m.iter_mut().zip([r.x0, r.y0, w - r.x1, h - r.y1]) {
            *m = m.min(k);
        }
    }
    Paper { w, h, margin: m.map(|k| if k == f64::MAX { 62. } else { k.clamp(28., 110.) }) }
}

fn flow(pages: Vec<Page>, levels: &Levels, breaks: bool) -> Vec<Out> {
    let mut out: Vec<Out> = vec![];
    // Lines from the edges wait until a paragraph that runs over the end of a page is over.
    let mut held: Vec<Out> = vec![];
    let n = pages.len();
    for (i, pg) in pages.into_iter().enumerate() {
        let mut first = true;
        let mut last: Option<Rect> = None;
        let wide = pg.size.0;
        let edge = |v: Vec<Part>| {
            v.into_iter().map(move |p| match p.what {
                What::Para(q) => Out::Para(Para { head: 0, before: 0., ..q }),
                What::Table(t) => Out::Table(t),
                What::Picture(data) => picture(data, p.rect, wide),
            })
        };
        let [above, below] = pg.edge;
        held.extend(edge(above));
        for part in pg.parts {
            match part.what {
                What::Para(mut p) => {
                    p.head = levels.of(&p, part.rect.height());
                    // The distance between lines is part of each line; only what is more than that is a gap.
                    let em = largest(&p);
                    let gap = last.map_or(0., |l| part.rect.y0 - l.y1) - (p.lead - 1.2).max(0.) * em;
                    p.before = if last.is_some() && gap > em * 0.2 { gap.min(48.) } else { 0. };
                    p.keep = p.head > 0;
                    if first && !breaks && goes_on(out.last(), &p) {
                        if let Some(Out::Para(q)) = out.last_mut() {
                            join_spans(q, p);
                        }
                    } else {
                        out.append(&mut held);
                        out.push(Out::Para(p));
                    }
                }
                What::Table(t) => {
                    // A table that goes on at the top of the next page is one table.
                    if first
                        && let Some(Out::Table(o)) = out.last_mut()
                        && o.widths.len() == t.widths.len()
                        && o.widths.iter().zip(&t.widths).all(|(a, b)| (a - b).abs() < 6.)
                    {
                        let mut rows = t.rows;
                        if o.head > 0 && t.head > 0 && rows[..t.head] == o.rows[..o.head.min(t.head)] {
                            rows.drain(..t.head);
                        }
                        o.rows.append(&mut rows);
                    } else {
                        out.append(&mut held);
                        out.push(Out::Table(t));
                    }
                }
                What::Picture(data) => {
                    out.append(&mut held);
                    out.push(picture(data, part.rect, wide));
                }
            }
            first = false;
            last = Some(part.rect);
        }
        held.extend(edge(below));
        if breaks && i + 1 < n {
            out.append(&mut held);
            out.push(Out::Break);
        }
    }
    out.append(&mut held);
    out
}
fn picture(data: Arc<Vec<u8>>, r: Rect, wide: f64) -> Out {
    let mid = r.center().x;
    let align = if (mid - wide / 2.).abs() < 24. { Align::Center } else if mid > wide * 0.66 { Align::Right } else { Align::Left };
    Out::Picture { data, w: Some(r.width()), h: Some(r.height()), align }
}

fn goes_on(last: Option<&Out>, p: &Para) -> bool {
    let Some(Out::Para(q)) = last else { return false };
    let (a, b) = (q.text(), p.text());
    q.head == 0
        && p.head == 0
        && p.mark.is_none()
        && !a.trim_end().ends_with(['.', '!', '?', ':', '”', '"', '؟', '。'])
        && b.chars().next().is_some_and(|c| c.is_lowercase() || a.ends_with(['-', ',']) || crate::script::is_rtl(c))
        && a.chars().count() > 40
}
fn join_spans(q: &mut Para, p: Para) {
    if let Some(s) = q.spans.last_mut() {
        if s.text.ends_with('-') {
            s.text.pop();
        } else {
            s.text.push(' ');
        }
    }
    for s in p.spans {
        match q.spans.last_mut().filter(|l| l.look == s.look) {
            Some(l) => l.text += &s.text,
            None => q.spans.push(s),
        }
    }
}

// ---- Numbers -----------------------------------------------------------------------------

/// What a cell's words mean as a number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    /// Value, decimals, and whether thousands were set apart.
    Plain(f64, u8, bool),
    Percent(f64, u8),
    /// Days since the end of 1899, as spreadsheets count.
    Date(f64),
}

/// Read `1,234.50`, `(12)`, `45%`, `AED 1,200`, `24/12/2026` and the like.
pub fn number(t: &str) -> Option<Number> {
    let t = t.trim();
    if t.is_empty() || t.len() > 40 {
        return None;
    }
    if let Some(d) = date(t) {
        return Some(Number::Date(d));
    }
    let mut s: String = t.chars().map(|c| match c {
        '\u{2212}' | '–' => '-',
        '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
        '٬' => ',',
        '٫' => '.',
        '\u{a0}' | '\u{202f}' | '\u{2009}' => ' ',
        c => c,
    }).collect();
    let minus = s.starts_with('(') && s.ends_with(')');
    if minus {
        s = s[1..s.len() - 1].to_string();
    }
    let percent = s.ends_with('%');
    let s = s.trim_end_matches('%').trim();
    // The name of the money in front or behind.
    const MONEY: [&str; 16] = ["AED", "USD", "EUR", "GBP", "SAR", "QAR", "KWD", "BHD", "OMR", "INR", "Dhs.", "Dhs", "US$", "CHF", "JPY", "د.إ"];
    let mut s = s;
    let mut sign = false;
    for _ in 0..2 {
        if let Some(r) = s.strip_prefix('-') {
            sign = !sign;
            s = r.trim_start();
        }
        for m in MONEY {
            s = s.strip_prefix(m).or_else(|| s.strip_suffix(m)).unwrap_or(s).trim();
        }
        s = s.trim_start_matches(['$', '€', '£', '¥', '₹', '₽', '\u{20c3}']).trim_end_matches(['$', '€', '£', '¥', '₹']).trim();
    }
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | ' ' | '\'')) || !s.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    // Telephone numbers and codes such as 00971 stay words.
    if s.len() > 1 && s.starts_with('0') && s.as_bytes()[1].is_ascii_digit() {
        return None;
    }
    let (dot, comma) = (s.rfind('.'), s.rfind(','));
    // The last of the two signs sets off the decimals; one alone followed by three digits sets off thousands.
    let point = match (dot, comma) {
        (Some(d), Some(c)) => Some(d.max(c)),
        (Some(d), None) if s.matches('.').count() == 1 => Some(d),
        (None, Some(c)) if s.matches(',').count() == 1 && s.len() - c - 1 != 3 => Some(c),
        _ => None,
    };
    let whole = &s[..point.unwrap_or(s.len())];
    let rest = point.map_or("", |p| &s[p + 1..]);
    let groups: Vec<&str> = whole.split([',', '.', ' ', '\'']).collect();
    let set = groups.len() > 1;
    // Groups of three, or as in India of two before the last.
    if set && (groups[0].is_empty() || groups[0].len() > 3 || groups[groups.len() - 1].len() != 3 || groups[1..groups.len() - 1].iter().any(|g| !(2..=3).contains(&g.len()))) {
        return None;
    }
    if rest.contains([' ', ',', '.', '\'']) || whole.replace([',', '.', ' ', '\''], "").len() > 15 {
        return None;
    }
    let v: f64 = format!("{}.{}", groups.concat(), if rest.is_empty() { "0" } else { rest }).parse().ok()?;
    let v = if minus != sign { -v } else { v };
    let n = rest.len().min(12) as u8;
    Some(if percent { Number::Percent(v / 100., n) } else { Number::Plain(v, n, set) })
}

/// `24/12/2026`, `2026-12-24`, `24 Dec 2026`, `December 24, 2026`.
fn date(t: &str) -> Option<f64> {
    const M: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let v: Vec<&str> = t.split([' ', '/', '-', ',', '.']).filter(|p| !p.is_empty()).collect();
    if v.len() != 3 || !t.contains(['/', '-', ' ', '.']) {
        return None;
    }
    let month = |s: &str| (s.len() >= 3 && s.is_ascii()).then(|| M.iter().position(|m| s.to_lowercase().starts_with(m)).map(|i| i as i64 + 1)).flatten().filter(|_| s.chars().all(char::is_alphabetic));
    let num = |s: &str| (s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit())).then(|| s.parse::<i64>().ok()).flatten();
    let (y, m, d) = if let (Some(d), Some(m), Some(y)) = (num(v[0]), month(v[1]), num(v[2])) {
        (y, m, d)
    } else if let (Some(m), Some(d), Some(y)) = (month(v[0]), num(v[1]), num(v[2])) {
        (y, m, d)
    } else {
        let (a, b, c) = (num(v[0])?, num(v[1])?, num(v[2])?);
        // `1.2.3` is a version, not a day.
        if t.contains(['.', ' ']) && v[2].len() != 4 {
            return None;
        }
        if v[0].len() == 4 {
            (a, b, c)
        } else if v[2].len() == 4 || t.contains('/') {
            // Day first, unless that cannot be.
            if b > 12 { (c, a, b) } else { (c, b, a) }
        } else {
            return None;
        }
    };
    let y = if y < 100 { y + if y < 50 { 2000 } else { 1900 } } else { y };
    if !(1900..2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Days since 30 December 1899.
    let (yy, mm) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * yy + yy / 4 - yy / 100 + yy / 400 + (mm * 153 + 2) / 5 + d - 1;
    Some((days - 693_899) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::put;

    fn there_and_back(v: &[Out]) -> Vec<Out> {
        let mut d = Doc::blank();
        put(&mut d, v, &Paper::default());
        let mut p = Painter::new();
        let pages = d.page_ids().iter().map(|i| read_page(&d, &mut p, *i, &Taste::default())).collect();
        join(pages, false)
    }
    fn words(o: &Out) -> String {
        match o {
            Out::Para(p) => p.text(),
            Out::Table(t) => t.rows.iter().map(|r| r.iter().map(|c| c.paras.iter().map(Para::text).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join("\n"),
            _ => String::new(),
        }
    }

    #[test]
    fn numbers() {
        use Number::*;
        assert_eq!(number("1,234.50"), Some(Plain(1234.5, 2, true)));
        assert_eq!(number("(12)"), Some(Plain(-12., 0, false)));
        assert_eq!(number("45.5%"), Some(Percent(0.455, 1)));
        assert_eq!(number("AED 1,200"), Some(Plain(1200., 0, true)));
        assert_eq!(number("1.234,50 €"), Some(Plain(1234.5, 2, true)));
        assert_eq!(number("12,5"), Some(Plain(12.5, 1, false)));
        assert_eq!(number("24/12/2026"), Some(Date(46380.)));
        assert_eq!(number("24 Dec 2026"), Some(Date(46380.)));
        assert_eq!(number("2026-12-24"), Some(Date(46380.)));
        for t in ["0501234567", "1.2.3", "A4", "", "12 apples", "971 4 123 4567", "1,23,4"] {
            assert_eq!(number(t), None, "{t}");
        }
    }

    /// The columns of an Arabic table are told from the right, as they are read.
    #[test]
    fn arabic_table() {
        if crate::fonts::library().with('م', false, false).is_none() {
            return;
        }
        let l = Look::default();
        let cell = |t: &str| Cell { paras: vec![Para::plain(t, &l)], span: 1, back: None };
        let rows = vec![vec![cell("الشهر"), cell("المطر"), cell("الكمية")], vec![cell("يناير"), cell("61"), cell("4,392")], vec![cell("فبراير"), cell("48"), cell("3,456")]];
        for line in [Some([0.5; 3]), None] {
            let b = there_and_back(&[Out::Table(Table { rows: rows.clone(), head: 1, line, widths: vec![120., 90., 90.], ..Default::default() })]);
            let Some(t @ Out::Table(k)) = b.iter().find(|b| matches!(b, Out::Table(_))) else { panic!("no table with lines {line:?}") };
            assert_eq!(words(t), "الشهر|المطر|الكمية\nيناير|61|4,392\nفبراير|48|3,456", "{line:?}");
            assert_eq!(k.rtl, Some(true));
        }
    }

    #[test]
    fn headings_lists_and_joined_lines() {
        let plain = Look::default();
        let big = Look { size: 22., bold: true, ..Look::default() };
        let long = "The quick brown fox jumps over the lazy dog and then goes on for a good while, so that these words need more than one line on the page. ".repeat(3);
        let list = |t: &str| Out::Para(Para { mark: Some(Span::new("•", &plain)), left: 18., ..Para::plain(t, &plain) });
        let v = there_and_back(&[
            Out::Para(Para::plain("A Title", &big)),
            Out::Para(Para::plain(long.trim(), &plain)),
            list("First thing"),
            list("Second thing"),
        ]);
        let Out::Para(a) = &v[0] else { panic!() };
        assert_eq!((a.text().as_str(), a.head), ("A Title", 1));
        let Out::Para(b) = &v[1] else { panic!() };
        assert_eq!(b.text(), long.trim());
        assert_eq!(b.head, 0);
        let Out::Para(c) = &v[2] else { panic!() };
        assert_eq!((c.text().as_str(), c.mark.as_ref().map(|m| m.text.as_str())), ("First thing", Some("•")));
        assert_eq!(v.len(), 4, "{:?}", v.iter().map(words).collect::<Vec<_>>());
    }

    /// Headers and footers that Papermoth writes are found again, and set as they were.
    #[test]
    fn headers_there_and_back() {
        use crate::flow::{PAGE, PAGES, Strip, Strips, Tab, put_sections};
        let (l, small) = (Look::default(), Look { size: 9., ..Look::default() });
        let line = |p: Para| Strip { blocks: vec![Out::Para(Para { after: 0., lead: 1.2, ..p })], gap: 30., fixed: vec![] };
        let paper = Paper::default();
        let wide = paper.w - 124.;
        let foot = Para { tabs: vec![Tab { at: wide / 2., align: Align::Center, fill: None }, Tab { at: wide, align: Align::Right, fill: None }], ..Para::plain(format!("Rain Ltd\tPrivate\tPage {PAGE} of {PAGES}"), &small) };
        let head = |t: &str, align| line(Para { align, ..Para::plain(t, &small) });
        let strips = Strips {
            all: [head("How to catch rain", Align::Right), line(foot.clone())],
            even: Some([head("How to catch rain", Align::Left), line(foot)]),
            first: Some(Default::default()),
            start: None,
        };
        let text = |i: usize| format!("Part {} is about {}, and it takes a few words to say so.", i * i + 7, ["roofs", "pipes", "tanks", "taps", "drains", "wells", "pumps", "soil"][i]);
        let blocks: Vec<Out> = (0..8).flat_map(|i| [Out::Para(Para::plain(text(i), &l)), Out::Break]).take(15).collect();
        let mut d = Doc::blank();
        put_sections(&mut d, &[Section { strips, blocks, paper }]);
        let mut p = Painter::new();
        let mut read = || -> Vec<Page> { d.page_ids().iter().map(|i| read_page(&d, &mut p, *i, &Taste::default())).collect() };
        let v = sections(read(), true, true);
        assert_eq!(v.len(), 1);
        let s = &v[0].strips;
        let shown = |s: &Strip| s.blocks.iter().map(|b| if let Out::Para(p) = b { (p.text(), p.align, p.tabs.iter().map(|t| (t.at.round(), t.align)).collect::<Vec<_>>()) } else { panic!("{b:?}") }).collect::<Vec<_>>();
        let tabs = vec![((wide / 2.).round(), Align::Center), (wide.round(), Align::Right)];
        let foot = vec![(format!("Rain Ltd\tPrivate\tPage {PAGE} of {PAGES}"), Align::Left, tabs)];
        assert_eq!(shown(&s.all[0]), vec![("How to catch rain".to_string(), Align::Right, vec![])]);
        assert_eq!(shown(&s.all[1]), foot);
        let even = s.even.as_ref().expect("left pages differ");
        assert_eq!((shown(&even[0])[0].1, shown(&even[1])), (Align::Left, foot));
        assert_eq!((s.first.as_ref().map(|f| f.iter().all(Strip::is_empty)), s.start), (Some(true), None));
        assert!((s.all[0].gap - 30.).abs() < 3. && (s.all[1].gap - 30.).abs() < 3., "{} {}", s.all[0].gap, s.all[1].gap);
        assert!(v[0].blocks.iter().all(|b| !words(b).contains("Page") && !words(b).contains("catch")), "{:?}", v[0].blocks.iter().map(words).collect::<Vec<_>>());
        // Without headers each line is said once, and the numbers of pages not at all.
        let t: Vec<String> = join(read(), false).iter().map(words).collect();
        for w in ["How to catch rain", "Rain Ltd", "Private"] {
            assert_eq!(t.iter().filter(|t| *t == w).count(), 1, "{w} in {t:?}");
        }
        assert!(t.iter().all(|t| !t.contains("Page")) && (0..8).all(|i| t.contains(&text(i))), "{t:?}");
    }

    #[test]
    fn tables_with_and_without_lines() {
        let l = Look::default();
        let row = |v: &[&str]| v.iter().map(|t| Cell { paras: vec![Para { after: 0., ..Para::plain(*t, &l) }], span: 1, back: None }).collect::<Vec<_>>();
        let rows = vec![row(&["Item", "Count", "Price"]), row(&["Paper", "12", "4.50"]), row(&["Ink", "3", "19.00"]), row(&["Staples", "100", "1.25"])];
        for line in [Some([0.; 3]), None] {
            let t = Table { rows: rows.clone(), line, widths: vec![160., 90., 90.], ..Table::default() };
            let v = there_and_back(&[Out::Para(Para::plain("Before", &l)), Out::Table(t), Out::Para(Para::plain("After it all", &l))]);
            let w: Vec<String> = v.iter().map(words).collect();
            assert_eq!(w, ["Before", "Item|Count|Price\nPaper|12|4.50\nInk|3|19.00\nStaples|100|1.25", "After it all"]);
        }
    }
}
