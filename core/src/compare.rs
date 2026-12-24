//! What changed between two documents, and a report that shows it side by side.

use crate::annots::{Annot, Kind};
use crate::content::{ItemKind, Scene};
use crate::doc::Doc;
use crate::draw::{Pen, Rgb};
use crate::fonts::{Align, Font, Laid};
use crate::obj::Id;
use crate::render::{Paint, Painter, Tile};
use crate::script::is_cjk;
use crate::text::{MADE, PageText};
use crate::write::Importer;
use kurbo::{Affine, Point, Rect};
use rustc_hash::{FxHashMap, FxHasher};
use std::hash::{Hash, Hasher};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum What {
    Added,
    Removed,
    Replaced,
    Moved,
    /// Same words, other font, size or color.
    Look,
    Picture,
}

impl What {
    pub const ALL: [What; 6] = [What::Replaced, What::Added, What::Removed, What::Moved, What::Look, What::Picture];
    pub fn title(self) -> &'static str {
        match self {
            What::Added => "Added",
            What::Removed => "Removed",
            What::Replaced => "Changed",
            What::Moved => "Moved",
            What::Look => "Looks different",
            What::Picture => "Picture or drawing",
        }
    }
    pub fn color(self) -> Rgb {
        match self {
            What::Added => [0.35, 0.85, 0.35],
            What::Removed => [1., 0.42, 0.42],
            What::Replaced => [1., 0.72, 0.2],
            What::Moved => [0.45, 0.72, 1.],
            What::Look => [0.8, 0.6, 1.],
            What::Picture => [0.9, 0.35, 0.8],
        }
    }
}

/// Where something stands: rectangles in page space.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub page: usize,
    pub rects: Vec<Rect>,
}

#[derive(Clone, Debug)]
pub struct Change {
    pub what: What,
    pub old: Option<Place>,
    pub new: Option<Place>,
    pub was: String,
    pub now: String,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub looks: bool,
    pub pictures: bool,
    /// Lines at the top and bottom that repeat on every page are left out.
    pub running: bool,
    pub case: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self { looks: true, pictures: true, running: true, case: true }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Which page belongs to which.
    pub pairs: Vec<(Option<usize>, Option<usize>)>,
    pub changes: Vec<Change>,
    /// How many words both have.
    pub words: (usize, usize),
}

/// One word.
#[derive(Clone, Copy, Debug)]
struct Word {
    key: u32,
    page: u32,
    line: u32,
    /// Its letters in `Side::text`.
    text: (u32, u32),
    r: [f32; 4],
    look: u16,
}

#[derive(Default)]
struct Side {
    words: Vec<Word>,
    text: String,
    /// Which words stand on each page.
    pages: Vec<Range<usize>>,
    /// Pictures: a print of the contents, and where.
    pics: Vec<Vec<(u64, Rect)>>,
    shapes: Vec<usize>,
}

type LookKey = (String, i32, [u8; 3], bool, bool);

#[derive(Default)]
struct Keys {
    words: FxHashMap<String, u32>,
    looks: Vec<LookKey>,
    look_of: FxHashMap<LookKey, u16>,
}

fn same_mark(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{201b}' | '`' | '´' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201e}' | '«' | '»' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{a0}' | '\u{2007}' | '\u{202f}' => ' ',
        c => c,
    }
}

/// Lines that stand at the edge of many pages, such as titles and page numbers.
fn running(pages: &[(PageText, Scene)], sizes: &[(f64, f64)], ms: &[Affine]) -> Vec<Vec<bool>> {
    let mut count: FxHashMap<String, usize> = FxHashMap::default();
    let mut out = vec![];
    let mut keys = vec![];
    for (((t, _), (_, h)), m) in pages.iter().zip(sizes).zip(ms) {
        let mut v = vec![];
        for l in &t.lines {
            // From one end to the other, as a watermark across the page may begin at the edge too.
            let ends = t.chars[l.chars.clone()].iter().fold((f32::MAX, f32::MIN), |s, c| (s.0.min(c.a), s.1.max(c.b)));
            let y = [ends.0, ends.1].map(|a| (*m * l.at(a, 0.)).y);
            let edge = y.iter().all(|y| *y < h * 0.09) || y.iter().all(|y| *y > h * 0.92);
            let k: String = t.chars[l.chars.clone()].iter().map(|c| c.ch).filter(|c| !c.is_ascii_digit() && !c.is_whitespace()).collect();
            let numbers = k.chars().all(|c| "ivxlcIVXLC-–.|/".contains(c));
            let k = edge.then(|| if numbers { "#".to_string() } else { k });
            if let Some(k) = &k {
                *count.entry(k.clone()).or_default() += 1;
            }
            v.push(k);
        }
        keys.push(v);
    }
    let much = (pages.len() / 3).max(2);
    for v in keys {
        out.push(v.into_iter().map(|k| k.is_some_and(|k| k == "#" || pages.len() > 2 && count[&k] >= much)).collect());
    }
    out
}

fn read(doc: &Doc, painter: &mut Painter, o: &Options, keys: &mut Keys, step: &mut dyn FnMut() -> bool) -> Option<Side> {
    let ids = doc.page_ids();
    let mut pages = vec![];
    for id in ids.iter() {
        pages.push(painter.text(doc, *id, &Default::default()));
        if !step() {
            return None;
        }
    }
    let sizes: Vec<(f64, f64)> = ids.iter().map(|p| doc.page_size(*p)).collect();
    let ms: Vec<Affine> = ids.iter().map(|p| doc.page_matrix(*p)).collect();
    let skip = if o.running { running(&pages, &sizes, &ms) } else { vec![] };
    let mut s = Side::default();
    for (n, (t, scene)) in pages.iter().enumerate() {
        let from = s.words.len();
        // The letters of the word being read.
        let mut cur: Option<(String, Rect, u16, u32)> = None;
        let mut hyphen = false;
        let mut done = |s: &mut Side, w: Option<(String, Rect, u16, u32)>| {
            let Some((w, r, look, line)) = w else { return };
            if w.is_empty() {
                return;
            }
            let k: String = w.chars().map(same_mark).filter(|c| *c != '\u{ad}').collect();
            let k = if o.case { k } else { k.to_lowercase() };
            let next = keys.words.len() as u32;
            let key = *keys.words.entry(k).or_insert(next);
            let at = s.text.len() as u32;
            s.text += &w;
            s.words.push(Word { key, page: n as u32, line, text: (at, s.text.len() as u32), r: [r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32], look });
        };
        for (li, l) in t.lines.iter().enumerate() {
            if skip.get(n).is_some_and(|v: &Vec<bool>| v[li]) {
                continue;
            }
            // A word cut at the end of the line goes on here.
            if !std::mem::take(&mut hyphen) {
                done(&mut s, cur.take());
            }
            let v = &t.chars[l.chars.clone()];
            for (i, c) in v.iter().enumerate() {
                if c.ch.is_whitespace() || c.ch == '\u{a0}' {
                    if c.ch == '\n' && hyphen {
                        continue;
                    }
                    done(&mut s, cur.take());
                    hyphen = false;
                    continue;
                }
                let last = v[i + 1..].iter().all(|c| c.ch.is_whitespace());
                if last && matches!(c.ch, '-' | '\u{ad}' | '\u{2010}') && cur.as_ref().is_some_and(|w| w.0.chars().all(char::is_alphabetic)) {
                    hyphen = true;
                    continue;
                }
                let q = l.quad(c.a, c.b);
                let r = q.iter().fold(Rect::from_points(q[0], q[0]), |r, p| r.union_pt(*p));
                let one = is_cjk(c.ch);
                if one {
                    done(&mut s, cur.take());
                }
                match &mut cur {
                    Some(w) => {
                        w.0.push(c.ch);
                        if w.3 == li as u32 {
                            w.1 = w.1.union(r);
                        }
                    }
                    None => {
                        let look = if c.glyph == MADE {
                            0
                        } else {
                            let u = &scene.runs[scene.glyphs[c.glyph as usize].run as usize];
                            let f = &scene.fonts[u.font as usize];
                            let base = f.name.split_once('+').map_or(f.name.as_str(), |n| n.1).split([',', '-']).next().unwrap_or("").to_string();
                            let k = (base, (l.size * 2.).round() as i32, u.fill, f.bold, f.italic);
                            *keys.look_of.entry(k.clone()).or_insert_with(|| {
                                keys.looks.push(k);
                                (keys.looks.len() - 1) as u16
                            })
                        };
                        cur = Some((c.ch.to_string(), r, look, li as u32));
                    }
                }
                if one {
                    done(&mut s, cur.take());
                }
            }
        }
        done(&mut s, cur.take());
        s.pages.push(from..s.words.len());
        s.pics.push(vec![]);
        s.shapes.push(scene.items.iter().filter(|i| matches!(i.kind, ItemKind::Path { .. } | ItemKind::Shade)).count());
        if o.pictures {
            let sc = painter.scene(doc, ids[n], true, &Default::default());
            for i in &sc.items {
                if let ItemKind::Image { id: Some(x), w, h, .. } = i.kind
                    && i.bbox.width() > 4.
                    && i.bbox.height() > 4.
                {
                    let mut f = FxHasher::default();
                    (w, h).hash(&mut f);
                    if let Some(st) = doc.get(x).as_stream() {
                        st.data.bytes().hash(&mut f);
                    }
                    s.pics[n].push((f.finish(), i.bbox));
                }
            }
            s.shapes[n] = sc.items.iter().filter(|i| matches!(i.kind, ItemKind::Path { .. } | ItemKind::Shade)).count();
        }
    }
    Some(s)
}

// ---- Finding what is the same ------------------------------------------------------------

/// Where words came or went, the cut can often be made in several places that say the same: in "a b a b" either pair
/// may be the new one. Choose the place that begins best, such as where a page or a line begins.
fn settle(h: &mut [(Range<usize>, Range<usize>)], a: &[u32], b: &[u32], good: &dyn Fn(bool, usize) -> u8) {
    for k in 0..h.len() {
        let (x, y) = h[k].clone();
        if x.is_empty() == y.is_empty() {
            continue;
        }
        let old = y.is_empty();
        let (v, r) = if old { (a, x.clone()) } else { (b, y.clone()) };
        let before = k.checked_sub(1).map_or((0, 0), |i| (h[i].0.end, h[i].1.end));
        let after = h.get(k + 1).map_or((a.len(), b.len()), |n| (n.0.start, n.1.start));
        let left = (x.start - before.0).min(y.start - before.1);
        let right = (after.0 - x.end).min(after.1 - y.end);
        let mut best = (good(old, r.start), 0i64);
        for d in 1..=left {
            if v[r.start - d] != v[r.end - d] {
                break;
            }
            let g = good(old, r.start - d);
            if g > best.0 {
                best = (g, -(d as i64));
            }
        }
        for d in 1..=right {
            if v[r.start + d - 1] != v[r.end + d - 1] {
                break;
            }
            let g = good(old, r.start + d);
            if g > best.0 {
                best = (g, d as i64);
            }
        }
        let to = |r: &Range<usize>| (r.start as i64 + best.1) as usize..(r.end as i64 + best.1) as usize;
        h[k] = (to(&x), to(&y));
    }
}

/// The parts that differ, in order. What lies between them is the same.
pub fn diff(a: &[u32], b: &[u32]) -> Vec<(Range<usize>, Range<usize>)> {
    let mut out = vec![];
    part(a, b, 0, 0, &mut out, 0);
    // Neighbours without anything between them are one.
    let mut v: Vec<(Range<usize>, Range<usize>)> = vec![];
    for (x, y) in out {
        match v.last_mut() {
            Some(l) if l.0.end == x.start && l.1.end == y.start => {
                l.0.end = x.end;
                l.1.end = y.end;
            }
            _ => v.push((x, y)),
        }
    }
    v
}

fn part(mut a: &[u32], mut b: &[u32], mut ao: usize, mut bo: usize, out: &mut Vec<(Range<usize>, Range<usize>)>, depth: u32) {
    let n = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    (a, b) = (&a[n..], &b[n..]);
    ao += n;
    bo += n;
    let n = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    (a, b) = (&a[..a.len() - n], &b[..b.len() - n]);
    if a.is_empty() && b.is_empty() {
        return;
    }
    if a.is_empty() || b.is_empty() {
        out.push((ao..ao + a.len(), bo..bo + b.len()));
        return;
    }
    if a.len() * b.len() <= 250_000 {
        return small(a, b, ao, bo, out);
    }
    // Words that both have exactly once hold the two together.
    let mut seen: FxHashMap<u32, (u32, u32, u32, u32)> = FxHashMap::default();
    for (i, w) in a.iter().enumerate() {
        let e = seen.entry(*w).or_default();
        e.0 += 1;
        e.1 = i as u32;
    }
    for (i, w) in b.iter().enumerate() {
        if let Some(e) = seen.get_mut(w) {
            e.2 += 1;
            e.3 = i as u32;
        }
    }
    let mut pins: Vec<(u32, u32)> = seen.values().filter(|e| e.0 == 1 && e.2 == 1).map(|e| (e.1, e.3)).collect();
    pins.sort_unstable();
    let pins = rising(&pins);
    if pins.is_empty() || depth > 60 {
        // Cut in the middle, rather than comparing everything with everything.
        if a.len().min(b.len()) < 40 || depth > 60 {
            out.push((ao..ao + a.len(), bo..bo + b.len()));
            return;
        }
        let (x, y) = (a.len() / 2, b.len() / 2);
        part(&a[..x], &b[..y], ao, bo, out, depth + 1);
        part(&a[x..], &b[y..], ao + x, bo + y, out, depth + 1);
        return;
    }
    let (mut i, mut j) = (0, 0);
    for (x, y) in pins.iter().map(|p| (p.0 as usize, p.1 as usize)).chain([(a.len(), b.len())]) {
        if x < i || y < j {
            continue;
        }
        part(&a[i..x], &b[j..y], ao + i, bo + j, out, depth + 1);
        (i, j) = (x, y);
        // Take all that is the same from here on.
        while i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
        }
    }
}

/// The longest series of pairs in which both numbers rise.
fn rising(p: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut ends: Vec<usize> = vec![];
    let mut back = vec![usize::MAX; p.len()];
    for i in 0..p.len() {
        let k = ends.partition_point(|e| p[*e].1 < p[i].1);
        if k > 0 {
            back[i] = ends[k - 1];
        }
        if k == ends.len() { ends.push(i) } else { ends[k] = i }
    }
    let mut out = vec![];
    let mut at = ends.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        out.push(p[at]);
        at = back[at];
    }
    out.reverse();
    out
}

/// The longest common series, worked out in full.
fn small(a: &[u32], b: &[u32], ao: usize, bo: usize, out: &mut Vec<(Range<usize>, Range<usize>)>) {
    let w = b.len() + 1;
    let mut t = vec![0u32; (a.len() + 1) * w];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            t[i * w + j] = if a[i] == b[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut from: Option<(usize, usize)> = None;
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            if let Some((x, y)) = from.take() {
                out.push((ao + x..ao + i, bo + y..bo + j));
            }
            i += 1;
            j += 1;
            continue;
        }
        from.get_or_insert((i, j));
        if j >= b.len() || i < a.len() && t[(i + 1) * w + j] >= t[i * w + j + 1] { i += 1 } else { j += 1 }
    }
    if let Some((x, y)) = from {
        out.push((ao + x..ao + i, bo + y..bo + j));
    }
}

// ---- Which page belongs to which ---------------------------------------------------------

fn pair(a: &Side, b: &Side, votes: &FxHashMap<(u32, u32), u32>, blank: &dyn Fn(usize, usize) -> f32) -> Vec<(Option<usize>, Option<usize>)> {
    let (n, m) = (a.pages.len(), b.pages.len());
    if n * m > 40_000_000 {
        return (0..n.max(m)).map(|i| ((i < n).then_some(i), (i < m).then_some(i))).collect();
    }
    let w = m + 1;
    let mut t = vec![0f32; (n + 1) * w];
    let like = |i: usize, j: usize| -> f32 {
        let v = votes.get(&(i as u32, j as u32)).copied().unwrap_or(0) as f32;
        let most = a.pages[i].len().min(b.pages[j].len()) as f32;
        if most < 6. {
            // Little text: go by the looks.
            return if a.pages[i].len().max(b.pages[j].len()) < 12 { blank(i, j) } else { 0. };
        }
        if v / most > 0.12 { 0.2 + v / a.pages[i].len().max(b.pages[j].len()) as f32 } else { 0. }
    };
    let mut keep = vec![0f32; n * m];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let l = like(i, j);
            keep[i * m + j] = l;
            let both = if l > 0. { l + t[(i + 1) * w + j + 1] } else { -1. };
            t[i * w + j] = both.max(t[(i + 1) * w + j]).max(t[i * w + j + 1]);
        }
    }
    let mut out = vec![];
    let (mut i, mut j) = (0, 0);
    let (mut left, mut right): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
    let flush = |out: &mut Vec<(Option<usize>, Option<usize>)>, l: &mut Vec<usize>, r: &mut Vec<usize>| {
        // Pages that match nothing but stand at the same place are shown together.
        let same = l.len() == r.len();
        if same {
            out.extend(l.iter().zip(r.iter()).map(|(a, b)| (Some(*a), Some(*b))));
        } else {
            out.extend(l.iter().map(|a| (Some(*a), None)));
            out.extend(r.iter().map(|b| (None, Some(*b))));
        }
        l.clear();
        r.clear();
    };
    while i < n || j < m {
        if i < n && j < m && keep[i * m + j] > 0. && (t[i * w + j] - keep[i * m + j] - t[(i + 1) * w + j + 1]).abs() < 1e-4 {
            flush(&mut out, &mut left, &mut right);
            out.push((Some(i), Some(j)));
            i += 1;
            j += 1;
        } else if j >= m || i < n && t[(i + 1) * w + j] >= t[i * w + j + 1] {
            left.push(i);
            i += 1;
        } else {
            right.push(j);
            j += 1;
        }
    }
    flush(&mut out, &mut left, &mut right);
    out
}

fn small_print(d: &Doc, p: &mut Painter, id: Id) -> Vec<u8> {
    let (w, h) = d.page_size(id);
    let k = 32. / w.max(h);
    let t = p.whole(d, id, k, &Paint::default());
    let mut v: Vec<u8> = t.rgba.chunks_exact(4).map(|c| ((c[0] as u32 * 3 + c[1] as u32 * 6 + c[2] as u32) / 10) as u8).collect();
    v.push(t.w as u8);
    v
}

/// Where two pictures of a page differ, as boxes in their pixels.
fn spots(a: &Tile, b: &Tile) -> Vec<Rect> {
    const C: usize = 8;
    let (w, h) = (a.w.min(b.w), a.h.min(b.h));
    let (cw, ch) = (w.div_ceil(C), h.div_ceil(C));
    let mut grid = vec![false; cw * ch];
    let at = |t: &Tile, x: usize, y: usize| -> [i32; 3] {
        let i = (y * t.w + x) * 4;
        [t.rgba[i] as i32, t.rgba[i + 1] as i32, t.rgba[i + 2] as i32]
    };
    // A pixel counts when nothing like it is near in the other picture: edges may lie a little differently.
    let far = |p: [i32; 3], t: &Tile, x: usize, y: usize| -> bool {
        for yy in y.saturating_sub(1)..(y + 2).min(h) {
            for xx in x.saturating_sub(1)..(x + 2).min(w) {
                let q = at(t, xx, yy);
                if (0..3).all(|i| (p[i] - q[i]).abs() < 60) {
                    return false;
                }
            }
        }
        true
    };
    for y in 0..h {
        if a.rgba[y * a.w * 4..(y * a.w + w) * 4] == b.rgba[y * b.w * 4..(y * b.w + w) * 4] {
            continue;
        }
        for x in 0..w {
            let (p, q) = (at(a, x, y), at(b, x, y));
            if (0..3).any(|i| (p[i] - q[i]).abs() >= 60) && (far(p, b, x, y) || far(q, a, x, y)) {
                grid[y / C * cw + x / C] = true;
            }
        }
    }
    // Neighbouring cells belong together.
    let mut out = vec![];
    for i in 0..grid.len() {
        if !std::mem::take(&mut grid[i]) {
            continue;
        }
        let mut todo = vec![i];
        let mut r = Rect::new((i % cw) as f64, (i / cw) as f64, (i % cw + 1) as f64, (i / cw + 1) as f64);
        let mut n = 0;
        while let Some(k) = todo.pop() {
            n += 1;
            let (x, y) = (k % cw, k / cw);
            r = r.union(Rect::new(x as f64, y as f64, x as f64 + 1., y as f64 + 1.));
            for yy in y.saturating_sub(2)..(y + 3).min(ch) {
                for xx in x.saturating_sub(2)..(x + 3).min(cw) {
                    if std::mem::take(&mut grid[yy * cw + xx]) {
                        todo.push(yy * cw + xx);
                    }
                }
            }
        }
        if n >= 1 {
            out.push(Rect::new(r.x0 * C as f64, r.y0 * C as f64, r.x1 * C as f64, r.y1 * C as f64));
        }
    }
    out
}

// ---- All together ------------------------------------------------------------------------

/// Compare two documents. `step` is called for every page read or looked at.
pub fn compare(old: &Doc, new: &Doc, painter: &mut Painter, o: &Options, step: &mut dyn FnMut() -> bool) -> Option<Report> {
    let mut keys = Keys::default();
    let a = read(old, painter, o, &mut keys, step)?;
    let b = read(new, painter, o, &mut keys, step)?;
    let ka: Vec<u32> = a.words.iter().map(|w| w.key).collect();
    let kb: Vec<u32> = b.words.iter().map(|w| w.key).collect();
    let mut hunks = diff(&ka, &kb);
    // One lonely word between two changes makes them hard to read: join those.
    let mut v: Vec<(Range<usize>, Range<usize>)> = vec![];
    for (x, y) in hunks {
        if let Some(l) = v.last_mut() {
            let gap = x.start - l.0.end;
            let words = l.0.len() + l.1.len() + x.len() + y.len();
            let line = x.start < a.words.len() && l.0.end > 0 && a.words[l.0.end - 1].page == a.words[x.start.min(a.words.len() - 1)].page;
            if gap <= 2 && words > 3 * gap && line && !l.0.is_empty() && !x.is_empty() | !y.is_empty() {
                l.0.end = x.end;
                l.1.end = y.end;
                continue;
            }
        }
        v.push((x, y));
    }
    hunks = v;
    settle(&mut hunks, &ka, &kb, &|old, i| {
        let s = if old { &a } else { &b };
        let Some(w) = s.words.get(i) else { return 0 };
        let Some(before) = i.checked_sub(1).map(|i| &s.words[i]) else { return 3 };
        if before.page != w.page {
            3
        } else if before.line != w.line {
            2
        } else {
            s.text[..before.text.1 as usize].ends_with(['.', ':', '?', '!', ';', '؟']) as u8
        }
    });

    // Which words match, for pages and looks.
    let mut votes: FxHashMap<(u32, u32), u32> = FxHashMap::default();
    let mut same: Vec<(usize, usize)> = vec![];
    let (mut i, mut j) = (0, 0);
    for (x, y) in hunks.iter().cloned().chain([(ka.len()..ka.len(), kb.len()..kb.len())]) {
        while i < x.start && j < y.start {
            *votes.entry((a.words[i].page, b.words[j].page)).or_default() += 1;
            same.push((i, j));
            i += 1;
            j += 1;
        }
        (i, j) = (x.end, y.end);
    }
    let (ia, ib) = (old.page_ids(), new.page_ids());
    let bare = |s: &Side| s.pages.iter().map(|p| p.len() < 12).collect::<Vec<_>>();
    let prints = |d: &Doc, ids: &[Id], v: Vec<bool>, p: &mut Painter| -> Vec<Vec<u8>> { v.iter().zip(ids).map(|(b, i)| if *b { small_print(d, p, *i) } else { vec![] }).collect() };
    let (pa, pb) = (prints(old, &ia, bare(&a), painter), prints(new, &ib, bare(&b), painter));
    let blank = |i: usize, j: usize| -> f32 {
        let (x, y) = (&pa[i], &pb[j]);
        if x.is_empty() || x.len() != y.len() {
            return 0.01;
        }
        let d: u32 = x.iter().zip(y).map(|(a, b)| a.abs_diff(*b) as u32).sum();
        (1. - d as f32 / x.len() as f32 / 40.).max(0.02)
    };
    let pairs = pair(&a, &b, &votes, &blank);

    let mut out: Vec<Change> = vec![];
    let words = |s: &Side, r: &Range<usize>| -> String {
        let mut t = String::new();
        for w in &s.words[r.clone()] {
            if !t.is_empty() {
                t.push(' ');
            }
            t += &s.text[w.text.0 as usize..w.text.1 as usize];
        }
        t
    };
    // Boxes around words, one for each line.
    let place = |s: &Side, r: &Range<usize>| -> Vec<Place> {
        let mut v: Vec<Place> = vec![];
        let mut line = u32::MAX;
        for w in &s.words[r.clone()] {
            let q = Rect::new(w.r[0] as f64, w.r[1] as f64, w.r[2] as f64, w.r[3] as f64);
            if v.last().is_none_or(|p| p.page != w.page as usize) {
                v.push(Place { page: w.page as usize, rects: vec![] });
                line = u32::MAX;
            }
            let p = v.last_mut().expect("just added");
            if w.line == line {
                let l = p.rects.last_mut().expect("same line");
                *l = l.union(q);
            } else {
                p.rects.push(q);
                line = w.line;
            }
        }
        v
    };
    // Text that only went somewhere else.
    let mut gone: FxHashMap<Vec<u32>, usize> = FxHashMap::default();
    for (k, (x, y)) in hunks.iter().enumerate() {
        if x.len() >= 5 && y.is_empty() {
            gone.insert(ka[x.clone()].to_vec(), k);
        }
    }
    let mut moved: FxHashMap<usize, usize> = FxHashMap::default();
    for (k, (x, y)) in hunks.iter().enumerate() {
        if y.len() >= 5 && x.is_empty()
            && let Some(g) = gone.remove(&kb[y.clone()])
        {
            moved.insert(k, g);
            moved.insert(g, k);
        }
    }
    for (k, (x, y)) in hunks.iter().enumerate() {
        if let Some(g) = moved.get(&k) {
            // Told once, at the new place.
            if x.is_empty() {
                let (from, to) = (place(&a, &hunks[*g].0), place(&b, y));
                let t = words(&b, y);
                out.push(Change { what: What::Moved, old: from.into_iter().next(), new: to.into_iter().next(), was: t.clone(), now: t });
            }
            continue;
        }
        let (was, now) = (words(&a, x), words(&b, y));
        let what = match (x.is_empty(), y.is_empty()) {
            (true, _) => What::Added,
            (_, true) => What::Removed,
            _ => What::Replaced,
        };
        // What runs over several pages is marked on each.
        let (pa, pb) = (place(&a, x), place(&b, y));
        for n in 0..pa.len().max(pb.len()) {
            out.push(Change { what, old: pa.get(n).cloned(), new: pb.get(n).cloned(), was: was.clone(), now: now.clone() });
        }
    }
    if o.looks {
        let mut k = 0;
        while k < same.len() {
            let (i, j) = same[k];
            let (x, y) = (a.words[i].look, b.words[j].look);
            if x == y || !differs(&keys.looks[x as usize], &keys.looks[y as usize]) {
                k += 1;
                continue;
            }
            let mut e = k + 1;
            while e < same.len() && same[e] == (i + e - k, j + e - k) && a.words[same[e].0].look == x && b.words[same[e].1].look == y && a.words[same[e].0].page == a.words[i].page && b.words[same[e].1].page == b.words[j].page {
                e += 1;
            }
            let (r, q) = (i..i + e - k, j..j + e - k);
            let (from, to) = tell(&keys.looks[x as usize], &keys.looks[y as usize]);
            out.push(Change { what: What::Look, old: place(&a, &r).into_iter().next(), new: place(&b, &q).into_iter().next(), was: from, now: to });
            k = e;
        }
    }
    if o.pictures {
        for (x, y) in &pairs {
            if !step() {
                return None;
            }
            let (Some(x), Some(y)) = (*x, *y) else { continue };
            if a.shapes[x] == 0 && b.shapes[y] == 0 && a.pics[x].is_empty() && b.pics[y].is_empty() {
                continue;
            }
            // When the words stand where they stood, the two pages can be laid on each other.
            let mut n = 0;
            let mut off = 0.;
            for (i, j) in same.iter().filter(|(i, j)| a.words[*i].page as usize == x && b.words[*j].page as usize == y) {
                let (p, q) = (a.words[*i].r, b.words[*j].r);
                n += 1;
                off += ((p[0] - q[0]).abs() + (p[1] - q[1]).abs()) as f64;
            }
            let (sa, sb) = (old.page_size(ia[x]), new.page_size(ib[y]));
            let level = (sa.0 - sb.0).abs() < 1. && (sa.1 - sb.1).abs() < 1. && (n < 4 || off / (n as f64) < 1.);
            let words_changed: Vec<Rect> = out
                .iter()
                .filter(|c| c.what != What::Picture)
                .flat_map(|c| {
                    let m = |p: &Option<Place>, k: usize, m: Affine| p.as_ref().filter(|p| p.page == k).map(|p| p.rects.iter().map(|r| m.transform_rect_bbox(*r).inflate(3., 3.)).collect::<Vec<_>>()).unwrap_or_default();
                    let mut v = m(&c.old, x, old.page_matrix(ia[x]));
                    v.extend(m(&c.new, y, new.page_matrix(ib[y])));
                    v
                })
                .collect();
            if level {
                let k = 100. / 72.;
                let k = k * (2400. / (sa.0.max(sa.1) * k)).min(1.);
                let (ta, tb) = (painter.whole(old, ia[x], k, &Paint::default()), painter.whole(new, ib[y], k, &Paint::default()));
                let mut v: Vec<Rect> = spots(&ta, &tb).into_iter().map(|r| Rect::new(r.x0 / k, r.y0 / k, r.x1 / k, r.y1 / k)).collect();
                v.retain(|r| !words_changed.iter().any(|w| { let i = w.intersect(*r); i.x1 > i.x0 && i.y1 > i.y0 && i.area() > 0.3 * r.area() }) && r.area() > 30.);
                if v.len() > 12 {
                    let all = v.iter().copied().reduce(|a, b| a.union(b)).expect("some");
                    v = vec![all];
                }
                for r in v {
                    let (p, q) = (old.page_matrix(ia[x]).inverse().transform_rect_bbox(r), new.page_matrix(ib[y]).inverse().transform_rect_bbox(r));
                    out.push(Change { what: What::Picture, old: Some(Place { page: x, rects: vec![p] }), new: Some(Place { page: y, rects: vec![q] }), was: String::new(), now: String::new() });
                }
            } else {
                let mut rest = b.pics[y].clone();
                for (h, r) in &a.pics[x] {
                    match rest.iter().position(|p| p.0 == *h) {
                        Some(i) => drop(rest.remove(i)),
                        None => out.push(Change { what: What::Picture, old: Some(Place { page: x, rects: vec![*r] }), new: None, was: "A picture".into(), now: String::new() }),
                    }
                }
                for (_, r) in rest {
                    out.push(Change { what: What::Picture, old: None, new: Some(Place { page: y, rects: vec![r] }), was: String::new(), now: "A picture".into() });
                }
            }
        }
    }
    Some(Report { pairs, changes: out, words: (a.words.len(), b.words.len()) })
}

fn differs(a: &LookKey, b: &LookKey) -> bool {
    let far = |i: usize| (a.2[i] as i32 - b.2[i] as i32).abs() > 24;
    a.0 != b.0 && !a.0.is_empty() && !b.0.is_empty() || (a.1 - b.1).abs() > 1 || (0..3).any(far) || a.3 != b.3 || a.4 != b.4
}

/// `was Arial 10, now Arial bold 12`: only what differs.
fn tell(a: &LookKey, b: &LookKey) -> (String, String) {
    let one = |x: &LookKey, y: &LookKey| {
        let mut v: Vec<String> = vec![];
        if x.0 != y.0 {
            v.push(x.0.clone());
        }
        if (x.1 - y.1).abs() > 1 {
            v.push(format!("{} pt", x.1 as f64 / 2.));
        }
        if x.3 != y.3 {
            v.push(if x.3 { "bold".into() } else { "not bold".into() });
        }
        if x.4 != y.4 {
            v.push(if x.4 { "italic".into() } else { "upright".into() });
        }
        if x.2 != y.2 && v.is_empty() {
            v.push(format!("color #{:02X}{:02X}{:02X}", x.2[0], x.2[1], x.2[2]));
        }
        v.join(", ")
    };
    (one(a, b), one(b, a))
}

// ---- The report --------------------------------------------------------------------------

impl Report {
    pub fn count(&self, w: What) -> usize {
        self.changes.iter().filter(|c| c.what == w).count()
    }
}

/// A document with old and new side by side, changes marked and listed as comments.
pub fn book(old: &Doc, new: &Doc, r: &Report, names: (&str, &str), only_changed: bool, step: &mut dyn FnMut() -> bool) -> Option<Doc> {
    let mut d = Doc::blank();
    let (ia, ib) = (old.page_ids(), new.page_ids());
    let (mut ma, mut mb) = (Importer::for_pages(old), Importer::for_pages(new));
    let touched = |p: &(Option<usize>, Option<usize>)| {
        r.changes.iter().any(|c| c.old.as_ref().is_some_and(|o| Some(o.page) == p.0) || c.new.as_ref().is_some_and(|o| Some(o.page) == p.1))
    };
    let (bold, f) = (Font::pick("Helvetica", true, false), Font::pick("Helvetica", false, false));
    let mut told = vec![false; r.changes.len()];
    for pair in &r.pairs {
        if !step() {
            return None;
        }
        let alone = pair.0.is_none() || pair.1.is_none();
        if only_changed && !alone && !touched(pair) {
            continue;
        }
        let sa = pair.0.map(|p| old.page_size(ia[p]));
        let sb = pair.1.map(|p| new.page_size(ib[p]));
        let (wa, ha) = sa.or(sb).unwrap_or((595., 842.));
        let (wb, hb) = sb.or(sa).unwrap_or((595., 842.));
        const M: f64 = 18.;
        const TOP: f64 = 34.;
        let (w, h) = (wa + wb + 3. * M, ha.max(hb) + M + TOP);
        let at = d.page_count();
        let page = d.insert_blank(at, w, h);
        let mut pen = Pen::new();
        pen.fill([0.93; 3]).rect(Rect::new(0., 0., w, h)).paint(true, false);
        // Lower left corners of both.
        let oa = Point::new(M, h - TOP - ha);
        let ob = Point::new(2. * M + wa, h - TOP - hb);
        let sides = [
            (pair.0.map(|p| (p, d.import_page_form_with(&mut ma, ia[p]))), oa, (wa, ha), "Old", names.0),
            (pair.1.map(|p| (p, d.import_page_form_with(&mut mb, ib[p]))), ob, (wb, hb), "New", names.1),
        ];
        for (form, o, (pw, ph), title, name) in &sides {
            let q = Rect::new(o.x, o.y, o.x + pw, o.y + ph);
            pen.fill(if form.is_some() { [1.; 3] } else { [0.87; 3] }).line([0.6; 3]).width(0.6).rect(q).paint(true, true);
            let head = match form {
                Some((p, _)) => format!("{title}, page {}", p + 1),
                None => format!("Not in the {} file", title.to_lowercase()),
            };
            pen.fill([0.15; 3]).say(&mut d, &head, &bold, 11., o.x, h - 22.);
            let l = Laid::new(&head, &bold, 11., f64::INFINITY, Align::Left, 1.2).widest();
            let mut n = name.to_string();
            while n.chars().count() > 8 && Laid::new(&n, &f, 9., f64::INFINITY, Align::Left, 1.2).widest() > pw - l - 16. {
                n = n.chars().take(n.chars().count() - 6).collect::<String>() + "…";
            }
            pen.fill([0.42; 3]).say(&mut d, &n, &f, 9., o.x + l + 10., h - 22.);
            if let Some((_, form)) = form {
                pen.save().turn(Affine::translate((o.x, o.y))).object(*form).restore();
            }
        }
        // From the page of the file to this one.
        let place = |doc: &Doc, id: Id, o: Point, tall: f64| Affine::translate((o.x, o.y + tall)) * Affine::FLIP_Y * doc.page_matrix(id);
        let mut notes = vec![];
        for (k, c) in r.changes.iter().enumerate() {
            let left = c.old.as_ref().filter(|p| Some(p.page) == pair.0).map(|p| {
                let m = place(old, ia[p.page], oa, ha);
                p.rects.iter().map(|q| m.transform_rect_bbox(*q)).collect::<Vec<_>>()
            });
            let right = c.new.as_ref().filter(|p| Some(p.page) == pair.1).map(|p| {
                let m = place(new, ib[p.page], ob, hb);
                p.rects.iter().map(|q| m.transform_rect_bbox(*q)).collect::<Vec<_>>()
            });
            if left.is_none() && right.is_none() {
                continue;
            }
            // One comment for each change, at the new place when there is one; the other side is only colored.
            let main = right.as_ref().or(left.as_ref()).expect("one of them").clone();
            if right.is_some()
                && let Some(v) = &left
            {
                pen.save();
                pen.alpha(if c.what == What::Picture { 1. } else { 0.55 }, true);
                for q in v {
                    if c.what == What::Picture {
                        pen.line(c.what.color()).width(1.5).rect(*q).paint(false, true);
                    } else {
                        pen.fill(if c.what == What::Replaced { What::Removed.color() } else { c.what.color() }).rect(*q).paint(true, false);
                    }
                }
                pen.restore();
            }
            if std::mem::replace(&mut told[k], true) && right.is_none() {
                continue;
            }
            notes.push((k, main));
        }
        let form = d.add(pen.form(Rect::new(0., 0., w, h)));
        d.stamp_page(page, form, Affine::IDENTITY, false, None);
        for (k, rects) in notes {
            let c = &r.changes[k];
            let short = |t: &str| if t.chars().count() > 600 { t.chars().take(600).collect::<String>() + "…" } else { t.to_string() };
            let text = match c.what {
                What::Added => short(&c.now),
                What::Removed => short(&c.was),
                What::Replaced => format!("Was: {}\nNow: {}", short(&c.was), short(&c.now)),
                What::Moved => {
                    let from = c.old.as_ref().map_or(0, |p| p.page + 1);
                    format!("From page {from} of the old file: {}", short(&c.now))
                }
                What::Look => format!("Was: {}\nNow: {}", c.was, c.now),
                What::Picture => match (&c.old, &c.new) {
                    (Some(_), None) => "This picture is gone.".into(),
                    (None, Some(_)) => "This picture is new.".into(),
                    _ => "This looks different.".into(),
                },
            };
            let all = rects.iter().copied().reduce(|a, b| a.union(b)).unwrap_or_default();
            let base = Annot { contents: text, author: c.what.title().into(), subject: c.what.title().into(), color: Some(c.what.color()), created: Some(crate::unix_time()), rect: all, ..Annot::default() };
            let a = if c.what == What::Picture {
                Annot { kind: Kind::Square, width: 1.5, rect: all.inflate(1.5, 1.5), ..base }
            } else {
                Annot { kind: Kind::Highlight, quads: rects.iter().map(|q| Annot::quad_of(*q)).collect(), ..base }
            };
            d.add_annot(page, &a);
        }
    }
    if d.page_count() == 0 {
        let p = d.insert_blank(0, 595., 420.);
        let mut pen = Pen::new();
        pen.fill([0.15; 3]).say(&mut d, "No differences", &bold, 20., 50., 340.);
        pen.fill([0.35; 3]).say(&mut d, "The words, their looks and the pictures of both files are the same.", &f, 11., 50., 315.);
        for (i, (t, n)) in [("Old", names.0), ("New", names.1)].iter().enumerate() {
            pen.fill([0.35; 3]).say(&mut d, &format!("{t}: {n}"), &f, 10., 50., 280. - 16. * i as f64);
        }
        let form = d.add(pen.form(Rect::new(0., 0., 595., 420.)));
        d.stamp_page(p, form, Affine::IDENTITY, false, None);
    }
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{self, Block, Look, Paper, Para, Span};

    #[test]
    fn differences_of_lists() {
        let w = |s: &str| s.split(' ').map(|w| w.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32))).collect::<Vec<_>>();
        assert_eq!(diff(&w("a b c d"), &w("a b c d")), []);
        assert_eq!(diff(&w("a b c d"), &w("a x c d")), [(1..2, 1..2)]);
        assert_eq!(diff(&w("a b c d"), &w("a b new c d")), [(2..2, 2..3)]);
        assert_eq!(diff(&w("a b c d"), &w("c d")), [(0..2, 0..0)]);
        // The new pair begins where a line does (at 0, 2 and 4).
        let (x, y) = (w("a b c d"), w("a b a b c d"));
        let mut h = vec![(1..1, 1..3)];
        settle(&mut h, &x, &y, &|_, i| (i % 2 == 0) as u8);
        assert_eq!(h, [(0..0, 0..2)]);
        // A long one, through the pins, gives the same back when the changes are taken over.
        let a: Vec<u32> = (0..5000u32).map(|i| (i * 7919) % 1700).collect();
        let mut b = a.clone();
        b.splice(100..110, [9999, 9998]);
        b.splice(3000..3000, (20_000..20_040).collect::<Vec<_>>());
        b.truncate(4900);
        let h = diff(&a, &b);
        let mut c: Vec<u32> = vec![];
        let mut at = 0;
        for (x, y) in &h {
            c.extend(&a[at..x.start]);
            c.extend(&b[y.clone()]);
            at = x.end;
        }
        c.extend(&a[at..]);
        assert_eq!(c, b);
        assert!(h.iter().map(|x| x.0.len() + x.1.len()).sum::<usize>() < 400, "{h:?}");
    }

    fn doc(paras: &[(&str, bool)]) -> Doc {
        let mut d = Doc::blank();
        let v: Vec<Block> = paras.iter().map(|(t, b)| Block::Para(Para { spans: vec![Span::new(*t, &Look { bold: *b, ..Look::default() })], after: 8., ..Para::default() })).collect();
        flow::put(&mut d, &v, &Paper::default());
        d
    }

    #[test]
    fn a_contract_that_changed() {
        let long = "Neither party may hand over its rights without the consent of the other in writing.";
        let a = doc(&[("The rent is 90,000 dirhams a year.", false), (long, false), ("The keys are given back at the end of the lease, together with the parking card.", false), ("Notice", false), ("Two months are needed.", false)]);
        let b = doc(&[("The rent is 95,000 dirhams a year.", false), ("The keys are given back at the end of the lease, together with the parking card.", false), (long, false), ("Notice", true), ("Two months are needed.", false), ("Pets are allowed.", false)]);
        let mut p = Painter::new();
        let r = compare(&a, &b, &mut p, &Options::default(), &mut || true).unwrap();
        let v: Vec<(What, &str, &str)> = r.changes.iter().map(|c| (c.what, c.was.as_str(), c.now.as_str())).collect();
        assert!(v.contains(&(What::Replaced, "90,000", "95,000")), "{v:?}");
        assert!(v.contains(&(What::Added, "", "Pets are allowed.")), "{v:?}");
        assert!(v.iter().any(|x| x.0 == What::Moved), "{v:?}");
        assert!(v.contains(&(What::Look, "not bold", "bold")), "{v:?}");
        assert_eq!(r.pairs, [(Some(0), Some(0))]);
        let d = book(&a, &b, &r, ("a.pdf", "b.pdf"), false, &mut || true).unwrap();
        assert_eq!(d.page_count(), 1);
        let n = d.annots(d.page_ids()[0]);
        assert_eq!(n.iter().filter(|a| a.kind == Kind::Highlight).count(), r.changes.len());
        assert!(n.iter().any(|a| a.contents == "Was: 90,000\nNow: 95,000"));
        // The mark lies on the word of the new page, on the right.
        let q = n.iter().find(|a| a.contents.starts_with("Was: 90,000")).unwrap();
        let (t, _) = p.text(&d, d.page_ids()[0], &Default::default());
        assert_eq!(crate::share::marked_words(&t, q), "95,000");
        // The same file twice.
        let r = compare(&a, &a, &mut p, &Options::default(), &mut || true).unwrap();
        assert!(r.changes.is_empty(), "{:?}", r.changes);
        assert_eq!(book(&a, &a, &r, ("a", "a"), true, &mut || true).unwrap().page_count(), 1);
    }

    #[test]
    fn pages_and_drawings() {
        let draw = |x: f64| {
            let mut d = Doc::blank();
            for i in 0..3 {
                let p = d.insert_blank(i, 300., 300.);
                let mut pen = Pen::new();
                pen.fill([0.; 3]).say(&mut d, &format!("This is the plan for floor number {} of the new house by the sea", ["one", "two", "three"][i]), &Font::SANS, 8., 20., 270.);
                pen.fill([0.2, 0.4, 0.8]).rect(Rect::new(40. + if i == 1 { x } else { 0. }, 60., 100. + if i == 1 { x } else { 0. }, 120.)).paint(true, false);
                let f = d.add(pen.form(Rect::new(0., 0., 300., 300.)));
                d.stamp_page(p, f, Affine::IDENTITY, false, None);
            }
            d
        };
        let (a, mut b) = (draw(0.), draw(90.));
        let mut p = Painter::new();
        let r = compare(&a, &b, &mut p, &Options::default(), &mut || true).unwrap();
        assert!(!r.changes.is_empty() && r.changes.iter().all(|c| c.what == What::Picture && c.new.as_ref().unwrap().page == 1), "{:?}", r.changes);
        // A page that was taken out.
        let first = b.page_ids()[0];
        b.delete_pages(&[first]);
        let r = compare(&a, &b, &mut p, &Options { pictures: false, ..Options::default() }, &mut || true).unwrap();
        assert_eq!(r.pairs, [(Some(0), None), (Some(1), Some(0)), (Some(2), Some(1))]);
        assert_eq!(r.count(What::Removed), 1);
        assert_eq!(book(&a, &b, &r, ("a", "b"), true, &mut || true).unwrap().page_count(), 1);
    }
}
