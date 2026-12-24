//! Finding the places to fill in on a form that was only printed: lines, boxes, empty cells.

use crate::annots::Kind;
use crate::content::ItemKind;
use crate::doc::Doc;
use crate::forms::{Dress, FieldKind, flag};
use crate::layout::{Grid, grids, tidy};
use crate::obj::Id;
use crate::render::Painter;
use crate::text::MADE;
use kurbo::{Point, Rect};
use rustc_hash::FxHashSet;

/// A place to write in.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: FieldKind,
    /// In page space.
    pub rect: Rect,
    pub name: String,
    /// One letter in each of so many boxes.
    pub cells: Option<usize>,
    pub multi: bool,
    /// Radio buttons with the same number belong together; `name` is then the choice.
    pub group: usize,
}

/// Words that stand together, as seen.
#[derive(Clone, Debug)]
struct Seg {
    r: Rect,
    t: String,
    size: f64,
    /// Underscores or dots to write on.
    blank: bool,
    line: usize,
}

fn segments(doc: &Doc, painter: &mut Painter, page: Id) -> (Vec<Seg>, Vec<Rect>, Vec<(Rect, bool)>, Vec<Rect>, Vec<[f64; 3]>, Vec<Grid>) {
    let m = doc.page_matrix(page);
    let text = painter.text(doc, page, &Default::default()).0;
    let scene = painter.scene(doc, page, true, &Default::default());
    let (mut segs, mut letters, mut boxes, mut frames) = (vec![], vec![], vec![], vec![]);
    for (li, l) in text.lines.iter().enumerate() {
        if (m * (l.base + l.dir) - m * l.base).y.abs() > 0.2 {
            continue;
        }
        let rect = |i: usize| {
            let c = &text.chars[i];
            let q = l.quad(c.a, c.b);
            m.transform_rect_bbox(q.iter().fold(Rect::from_points(q[0], q[0]), |r, p| r.union_pt(*p)))
        };
        let v: Vec<usize> = l.chars.clone().collect();
        let runs = |i: usize| -> usize {
            let c = text.chars[v[i]].ch;
            let alike = |d: char| d == c || matches!((c, d), ('.', '…') | ('…', '.')) || matches!(d, ' ' | '\u{a0}');
            if !matches!(c, '_' | '.' | '…' | '‗' | '·') {
                return 0;
            }
            let mut n = v[i..].iter().take_while(|k| alike(text.chars[**k].ch)).count();
            while n > 0 && text.chars[v[i + n - 1]].ch != c {
                n -= 1;
            }
            let real = v[i..i + n].iter().filter(|k| text.chars[**k].ch == c).count();
            let least = match c { '_' | '‗' => 3, '…' => 3, _ => 7 };
            if real >= least { n } else { 0 }
        };
        let size = l.size as f64;
        let mut cur: Option<Seg> = None;
        let mut i = 0;
        while i < v.len() {
            let c = text.chars[v[i]];
            let n = runs(i);
            if n > 0 {
                segs.extend(cur.take());
                let r = v[i..i + n].iter().filter(|k| text.chars[**k].glyph != MADE).map(|k| rect(*k)).reduce(|a, b| a.union(b));
                if let Some(r) = r {
                    segs.push(Seg { r, t: String::new(), size, blank: true, line: li });
                }
                i += n;
                continue;
            }
            i += 1;
            // Letters that are boxes.
            let q = rect(v[i - 1]);
            if matches!(c.ch, '☐' | '□' | '▢' | '❏' | '❐' | '❑' | '❒' | '◻' | '⬜' | '\u{f06f}' | '\u{f071}' | '\u{f072}' | '\u{f0a8}' | '○' | '◯' | '❍' | '⚪') {
                segs.extend(cur.take());
                let k = size.min(q.width().max(5.)) * 0.92;
                let c0 = Point::new(q.center().x, q.y1 - (l.lo.abs() as f64) - k * 0.42);
                boxes.push((Rect::from_center_size(c0, (k, k)), matches!(c.ch, '○' | '◯' | '❍' | '⚪')));
                continue;
            }
            if c.ch.is_whitespace() || c.glyph == MADE {
                if let Some(s) = &mut cur
                    && !s.t.ends_with(' ')
                {
                    s.t.push(' ');
                }
                continue;
            }
            letters.push(q);
            match &mut cur {
                Some(s) if q.x0 - s.r.x1 < size * 1.6 && s.r.x0 - q.x1 < size * 1.6 => {
                    s.r = s.r.union(q);
                    s.t.push(c.ch);
                }
                _ => {
                    segs.extend(cur.take());
                    cur = Some(Seg { r: q, t: c.ch.to_string(), size, blank: false, line: li });
                }
            }
        }
        segs.extend(cur.take());
    }
    // "[ ]" and "( )" are boxes too.
    let mut more = vec![];
    for s in &mut segs {
        for (a, b, round) in [("[ ]", "]", false), ("( )", ")", true)] {
            let _ = b;
            if s.t.trim_start().starts_with(a) {
                let w = s.size * 0.95;
                more.push((Rect::new(s.r.x0, s.r.y0, s.r.x0 + w, s.r.y1), round));
                s.t = s.t.trim_start()[a.len()..].trim().to_string();
                s.r.x0 = (s.r.x0 + w + 1.).min(s.r.x1);
            }
        }
    }
    boxes.extend(more);
    let (mut h, mut v) = (vec![], vec![]);
    for r in scene.rules.iter().take(20_000) {
        let (a, b) = (m * r.a, m * r.b);
        if (a.y - b.y).abs() < 1. {
            h.push([(a.y + b.y) / 2., a.x.min(b.x), a.x.max(b.x)]);
        } else if (a.x - b.x).abs() < 1. {
            v.push([(a.x + b.x) / 2., a.y.min(b.y), a.y.max(b.y)]);
        }
    }
    let (h, v) = (tidy(h), tidy(v));
    for it in &scene.items {
        let ItemKind::Path { stroke, .. } = it.kind else { continue };
        let b = m.transform_rect_bbox(it.bbox);
        // The bounds of a drawn line reach half its width further out.
        let b = if stroke { b.inset(-(it.line_width as f64 / 2.).min(1.)) } else { b };
        let (w, t) = (b.width(), b.height());
        if !stroke || w < 5. || t < 5. {
            continue;
        }
        let edge = |y: f64| h.iter().any(|l| (l[0] - y).abs() < 1.5 && l[1] < b.x0 + w * 0.3 && l[2] > b.x1 - w * 0.3);
        let square = edge(b.y0) && edge(b.y1);
        if w < 22. && t < 22. && (w - t).abs() < 0.25 * w.max(t) {
            boxes.push((b, !square && !edge(b.y0) && !edge(b.y1)));
        } else if square && w >= 22. && t >= 10. {
            frames.push(b);
        }
    }
    // Boxes made of four lines.
    for a in &h {
        if a[2] - a[1] < 5. || a[2] - a[1] > 22. {
            continue;
        }
        let w = a[2] - a[1];
        let below = h.iter().find(|b| b[0] > a[0] + 5. && b[0] < a[0] + 22. && (b[0] - a[0] - w).abs() < 0.25 * w && (b[1] - a[1]).abs() < 1.5 && (b[2] - a[2]).abs() < 1.5);
        if let Some(b) = below {
            let side = |x: f64| v.iter().any(|l| (l[0] - x).abs() < 1.5 && l[1] < a[0] + 2. && l[2] > b[0] - 2.);
            if side(a[1]) && side(a[2]) {
                boxes.push((Rect::new(a[1], a[0], a[2], b[0]), false));
            }
        }
    }
    (segs, letters, boxes, frames, h.clone(), grids(&scene, m))
}

fn clean(t: &str) -> String {
    let t = t.trim().trim_matches(|c: char| matches!(c, ':' | '*' | '.' | ',' | ';' | '_' | '…' | '(' | ')' | '：' | '-' | '–' | '•' | '·') || c.is_whitespace());
    let mut o = String::new();
    for w in t.split_whitespace() {
        if o.chars().count() + w.chars().count() > 48 {
            break;
        }
        if !o.is_empty() {
            o.push(' ');
        }
        o += w;
    }
    // A dot in a name would make it part of another field.
    o.replace('.', "")
}

fn for_signing(t: &str) -> bool {
    let l = t.to_lowercase();
    (l.contains("signature") || l.contains("signed") || l.contains("sign here") || l.contains("unterschrift") || l.contains("توقيع")) && !l.contains("date")
}

fn over(a: f64, b: f64, c: f64, d: f64) -> f64 {
    (b.min(d) - a.max(c)).max(0.)
}

/// The words that say what goes into a place.
fn label(segs: &[Seg], r: Rect, tick: bool) -> String {
    let words = || segs.iter().filter(|s| !s.blank && s.t.chars().any(char::is_alphanumeric));
    let same = |s: &Seg| over(s.r.y0, s.r.y1, r.y0, r.y1) > 0.4 * s.r.height().min(r.height());
    let right = || words().filter(|s| same(s) && s.r.x0 >= r.x1 - 2. && s.r.x0 - r.x1 < 28.).min_by(|a, b| a.r.x0.total_cmp(&b.r.x0));
    let left = |far: f64| words().filter(|s| same(s) && s.r.x1 <= r.x0 + 3. && r.x0 - s.r.x1 < far).max_by(|a, b| a.r.x1.total_cmp(&b.r.x1));
    if tick {
        return right().or_else(|| left(30.)).or_else(|| left(200.)).map_or(String::new(), |s| clean(&s.t));
    }
    let above = || {
        words()
            .filter(|s| s.r.y1 <= r.y0 + 3. && r.y0 - s.r.y1 < 14. && over(s.r.x0, s.r.x1, r.x0, r.x1) > 0.3 * s.r.width().min(r.width()))
            .max_by(|a, b| a.r.y1.total_cmp(&b.r.y1).then(b.r.x0.total_cmp(&a.r.x0)))
    };
    let below = || {
        words()
            .filter(|s| s.r.y0 >= r.y1 - 2. && s.r.y0 - r.y1 < 10. && s.r.x0 >= r.x0 - 6. && s.r.x1 <= r.x1 + 12.)
            .min_by(|a, b| a.r.y0.total_cmp(&b.r.y0).then(a.r.x0.total_cmp(&b.r.x0)))
    };
    left(60.).or_else(below).or_else(|| left(220.)).or_else(above).map_or(String::new(), |s| clean(&s.t))
}

/// Look for places to fill in on a page.
pub fn find(doc: &Doc, painter: &mut Painter, page: Id) -> Vec<Found> {
    let (segs, letters, mut boxes, frames, lines, nets) = segments(doc, painter, page);
    let (pw, ph) = doc.page_size(page);
    let m = doc.page_matrix(page);
    let empty = |r: Rect| !letters.iter().any(|l| r.contains(l.center()));
    let mut out: Vec<(Rect, Found)> = vec![];
    let put = |out: &mut Vec<(Rect, Found)>, r: Rect, kind: FieldKind, name: String, cells: Option<usize>, multi: bool| {
        // Not twice at the same place.
        if r.width() < 4. || r.height() < 4. || out.iter().any(|(o, _)| o.intersect(r).area_or_zero() > 0.35 * r.area().min(o.area())) {
            return;
        }
        out.push((r, Found { kind, rect: Rect::ZERO, name, cells, multi, group: 0 }));
    };

    // Boxes side by side for one letter each.
    boxes.retain(|b| empty(b.0));
    boxes.sort_by(|a, b| (a.0.y0 as i64 / 4).cmp(&(b.0.y0 as i64 / 4)).then(a.0.x0.total_cmp(&b.0.x0)));
    boxes.dedup_by(|a, b| (a.0.center() - b.0.center()).hypot() < 3.);
    if boxes.len() > 600 {
        boxes.clear();
    }
    let mut i = 0;
    let mut ticks = vec![];
    while i < boxes.len() {
        let mut j = i + 1;
        while j < boxes.len() && (boxes[j].0.y0 - boxes[i].0.y0).abs() < 2. && (boxes[j].0.x0 - boxes[j - 1].0.x1).abs() < 1.6 && (boxes[j].0.width() - boxes[i].0.width()).abs() < 2. {
            j += 1;
        }
        if j - i >= 3 && !boxes[i].1 {
            let r = boxes[i].0.union(boxes[j - 1].0);
            put(&mut out, r, FieldKind::Text, label(&segs, r, false), Some(j - i), false);
        } else {
            ticks.extend(boxes[i..j].iter().copied());
        }
        i = j;
    }
    // Empty cells of tables, and cells with a small heading.
    let mut inside: Vec<Rect> = vec![];
    for g in &nets {
        let (rows, cols) = (g.ys.len() - 1, g.xs.len() - 1);
        if rows * cols > 3000 {
            continue;
        }
        inside.push(g.rect());
        let mut done = vec![false; rows * cols];
        let words = |r: Rect| -> Vec<&Seg> { segs.iter().filter(|s| r.contains(s.r.center()) && !s.t.trim().is_empty()).collect() };
        let cell = |a: usize, b: usize, c: usize, d: usize| Rect::new(g.xs[a], g.ys[b], g.xs[c + 1], g.ys[d + 1]);
        let mut row = 0;
        while row < rows {
            let mut col = 0;
            while col < cols {
                if done[row * cols + col] {
                    col += 1;
                    continue;
                }
                // Cells without a line between them are one.
                let mut to = col;
                while to + 1 < cols && !g.wall(row, to) {
                    to += 1;
                }
                let mut down = row;
                while down + 1 < rows && (col..=to).all(|c| !g.floor(down, c)) {
                    down += 1;
                }
                for y in row..=down {
                    for x in col..=to {
                        done[y * cols + x] = true;
                    }
                }
                let r = cell(col, row, to, down);
                // One letter each.
                let w = r.width();
                let mut end = to;
                if (7.0..=30.).contains(&w) && r.height() < 40. && empty(r) {
                    while end + 1 < cols && g.wall(row, end) && !done[row * cols + end + 1] && (cell(end + 1, row, end + 1, down).width() - w).abs() < 2.5 && empty(cell(end + 1, row, end + 1, down)) {
                        end += 1;
                        done[row * cols + end] = true;
                    }
                }
                let n = end - to + 1;
                if n >= 3 {
                    let r = cell(col, row, end, down);
                    put(&mut out, r, FieldKind::Text, head(g, &segs, row, col).unwrap_or_else(|| label(&segs, r, false)), Some(n), false);
                    col = end + 1;
                    continue;
                }
                for c in to + 1..=end {
                    done[row * cols + c] = false;
                }
                let w = words(r);
                let ticked = ticks.iter().any(|t| r.contains(t.0.center()));
                if w.is_empty() && !ticked {
                    if r.width() >= 16. && r.height() >= 9. {
                        let t = head(g, &segs, row, col).unwrap_or_else(|| label(&segs, r, false));
                        put(&mut out, r.inset(-1.2), FieldKind::Text, t, None, r.height() > 34.);
                    }
                } else if !ticked && !w.iter().any(|s| s.blank) {
                    // A heading in the corner of the cell, and room below or beside it.
                    let bottom = w.iter().map(|s| s.r.y1).fold(f64::MIN, f64::max);
                    let right = w.iter().map(|s| s.r.x1).fold(f64::MIN, f64::max);
                    let top = w.iter().map(|s| s.r.y0).fold(f64::MAX, f64::min);
                    let all = w.iter().map(|s| s.t.trim()).collect::<Vec<_>>().join(" ");
                    let asks = all.ends_with(':') || all.ends_with('?') || all.ends_with('：');
                    let small = w.iter().all(|s| s.size < 9.6);
                    if r.y1 - bottom >= 11. && top - r.y0 < 7. && (asks || small) && all.chars().count() < 90 {
                        let f = Rect::new(r.x0 + 1.5, bottom + 0.5, r.x1 - 1.5, r.y1 - 1.);
                        put(&mut out, f, FieldKind::Text, clean(&all), None, f.height() > 34.);
                    } else if asks && r.x1 - right > 50. && w.iter().all(|s| s.line == w[0].line) {
                        let f = Rect::new(right + 4., r.y0 + 1., r.x1 - 1.5, r.y1 - 1.);
                        put(&mut out, f, FieldKind::Text, clean(&all), None, false);
                    }
                }
                col = to + 1;
            }
            row += 1;
        }
    }
    // Single frames.
    for r in &frames {
        if r.width() > pw * 0.97 || r.height() > ph * 0.6 || inside.iter().any(|g| g.contains(r.center())) || frames.iter().any(|o| o != r && r.contains(o.center()) && o.area() < r.area() * 0.9) {
            continue;
        }
        let w: Vec<&Seg> = segs.iter().filter(|s| r.contains(s.r.center()) && !s.t.trim().is_empty()).collect();
        if w.is_empty() && empty(*r) && !ticks.iter().any(|t| r.contains(t.0.center())) {
            put(&mut out, r.inset(-1.), FieldKind::Text, label(&segs, *r, false), None, r.height() > 34.);
        } else if let [s] = w[..]
            && s.r.y0 - r.y0 < 8.
            && r.y1 - s.r.y1 >= 12.
            && (s.size < 9.6 || s.t.trim().ends_with(':'))
        {
            let f = Rect::new(r.x0 + 1.5, s.r.y1 + 0.5, r.x1 - 1.5, r.y1 - 1.);
            put(&mut out, f, FieldKind::Text, clean(&s.t), None, f.height() > 34.);
        }
    }
    // Underscores and dots.
    for s in segs.iter().filter(|s| s.blank && s.r.width() > 14.) {
        let base = s.r.y1 - s.r.height() * 0.2;
        let r = Rect::new(s.r.x0, base - (s.size * 1.25).clamp(10., 17.), s.r.x1, base + 1.);
        put(&mut out, r, FieldKind::Text, label(&segs, r, false), None, false);
    }
    // Lines to write on.
    let wide = segs.iter().map(|s| s.r.x1).fold(0., f64::max) - segs.iter().map(|s| s.r.x0).fold(pw, f64::min);
    let free: Vec<&[f64; 3]> = lines
        .iter()
        .filter(|l| l[2] - l[1] >= 26. && !inside.iter().any(|g| l[0] > g.y0 - 3. && l[0] < g.y1 + 3. && l[1] > g.x0 - 3. && l[2] < g.x1 + 3.))
        .filter(|l| !frames.iter().any(|f| ((f.y0 - l[0]).abs() < 2. || (f.y1 - l[0]).abs() < 2.) && l[1] > f.x0 - 2. && l[2] < f.x1 + 2.))
        .filter(|l| !boxes.iter().any(|b| ((b.0.y0 - l[0]).abs() < 2. || (b.0.y1 - l[0]).abs() < 2.) && b.0.x1 > l[1] && b.0.x0 < l[2]))
        .collect();
    for l in &free {
        let (y, x0, x1) = (l[0], l[1], l[2]);
        // How far up it is free.
        let roof = letters
            .iter()
            .filter(|q| over(q.x0, q.x1, x0 + 1., x1 - 1.) > 0. && q.center().y < y - 0.5)
            .map(|q| q.y1)
            .chain(free.iter().filter(|o| o[0] < y - 2. && over(o[1], o[2], x0, x1) > 2.).map(|o| o[0]))
            .fold(0., f64::max);
        let room = y - roof;
        if room < 9. {
            continue;
        }
        let near = |s: &&Seg| !s.blank && s.t.chars().any(char::is_alphanumeric);
        let beside = segs.iter().filter(near).any(|s| s.r.y1 > y - 7. && s.r.y0 < y - 1. && s.r.y1 < y + 7. && (s.r.x1 <= x0 + 3. && x0 - s.r.x1 < 40. || s.r.x0 >= x1 - 3. && s.r.x0 - x1 < 14.));
        let under = segs.iter().filter(near).any(|s| s.r.y0 > y - 1. && s.r.y0 - y < 9. && s.r.x0 > x0 - 6. && s.r.x1 < x1 + 6. && s.r.width() < (x1 - x0) * 0.75 && s.size < 11.5);
        let twin = free.iter().any(|o| (o[1] - x0).abs() < 2. && (o[2] - x1).abs() < 2. && (12.0..34.).contains(&(o[0] - y).abs()));
        let long = x1 - x0 > wide * 0.85;
        if !(beside || under && !long || twin && room >= 11.) {
            continue;
        }
        let r = Rect::new(x0, y - (room - 0.5).min(17.), x1, y + 0.5);
        put(&mut out, r, FieldKind::Text, label(&segs, r, false), None, false);
    }
    // Boxes to tick.
    let mut group = 0;
    let mut last: Option<Rect> = None;
    for (r, round) in ticks {
        let kind = if round { FieldKind::Radio } else { FieldKind::Check };
        if round {
            // Circles in one row or one column are one choice.
            let near = last.is_some_and(|l| (l.y0 - r.y0).abs() < 3. && r.x0 - l.x1 < 220. || (l.x0 - r.x0).abs() < 3. && r.y0 - l.y1 < 26.);
            group += !near as usize;
            last = Some(r);
        }
        let n = out.len();
        put(&mut out, r, kind, label(&segs, r, true), None, false);
        if out.len() > n {
            out[n].1.group = group;
        }
    }

    let have: Vec<Rect> = doc.annots(page).iter().filter(|a| a.kind == Kind::Widget).map(|a| m.transform_rect_bbox(a.rect)).collect();
    out.retain(|(r, _)| !have.iter().any(|h| h.intersect(*r).area_or_zero() > 0.3 * r.area()));
    out.sort_by(|a, b| (a.0.y1 as i64 / 8).cmp(&(b.0.y1 as i64 / 8)).then(a.0.x0.total_cmp(&b.0.x0)));
    let back = m.inverse();
    out.into_iter()
        .map(|(r, mut f)| {
            f.rect = back.transform_rect_bbox(r);
            if f.kind == FieldKind::Text && f.cells.is_none() && r.width() > 60. && for_signing(&f.name) {
                f.kind = FieldKind::Sign;
            }
            f
        })
        .collect()
}

trait Area {
    fn area_or_zero(&self) -> f64;
}
impl Area for Rect {
    fn area_or_zero(&self) -> f64 {
        if self.x1 <= self.x0 || self.y1 <= self.y0 { 0. } else { self.width() * self.height() }
    }
}

/// The name of a cell from the head of its row and its column.
fn head(g: &Grid, segs: &[Seg], row: usize, col: usize) -> Option<String> {
    let words = |r: usize, c: usize| -> String {
        let q = Rect::new(g.xs[c], g.ys[r], g.xs[c + 1], g.ys[r + 1]);
        clean(&segs.iter().filter(|s| !s.blank && q.contains(s.r.center())).map(|s| s.t.trim()).collect::<Vec<_>>().join(" "))
    };
    let side = (0..col).rev().map(|c| words(row, c)).find(|t| !t.is_empty());
    let top = (0..row).map(|r| words(r, col)).find(|t| !t.is_empty());
    match (side, top) {
        // A plain numbered row is named after its column.
        (Some(a), Some(b)) if a != b => Some(clean(&format!("{b} {a}"))),
        (Some(a), _) => Some(a),
        (None, Some(b)) => Some(if row > 0 { b } else { return None }),
        _ => None,
    }
}

/// Make fields of what was found. Returns their numbers.
pub fn add(doc: &mut Doc, page: Id, found: &[Found]) -> Vec<Id> {
    let turn = doc.rotation(page);
    let mut ids = vec![];
    let mut seen: FxHashSet<usize> = FxHashSet::default();
    let mut groups: Vec<(usize, String)> = vec![];
    for f in found {
        let h = f.rect.width().min(f.rect.height());
        let mut dress = Dress { turn, ..Dress::default() };
        match f.kind {
            FieldKind::Check => dress.caption = "4".into(),
            FieldKind::Radio => dress.caption = "l".into(),
            FieldKind::Text if f.multi || h > 18. && f.cells.is_none() => dress.size = 10.,
            _ => {}
        }
        let stem = if f.name.is_empty() { f.kind.stem().to_string() } else { f.name.clone() };
        if f.kind == FieldKind::Radio {
            let name = match groups.iter().find(|g| g.0 == f.group) {
                Some(g) => g.1.clone(),
                None => {
                    let n = doc.free_field_name("Group");
                    groups.push((f.group, n.clone()));
                    n
                }
            };
            let id = doc.add_field(page, f.rect, f.kind, &name, &dress);
            // The choice is stored under its own words, where they can be used as such.
            let on: String = f.name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-')).collect();
            let form = doc.form();
            if let Some((i, k)) = form.of.get(&id).copied()
                && !on.trim().is_empty()
                && !form.fields[i].widgets.iter().any(|w| w.on == on.trim())
            {
                doc.set_on_value(&form.fields[i].widgets[k].clone(), &on);
            }
            ids.push(id);
            seen.insert(f.group);
            continue;
        }
        let name = doc.free_field_name(&stem);
        let id = doc.add_field(page, f.rect, f.kind, &name, &dress);
        if f.cells.is_some() || f.multi || !f.name.is_empty() {
            let form = doc.form();
            if let Some((i, _)) = form.of.get(&id) {
                let mut g = form.fields[*i].clone();
                g.tip = f.name.clone();
                if let Some(n) = f.cells {
                    g.flags |= flag::COMB;
                    g.max_len = Some(n);
                }
                if f.multi {
                    g.flags |= flag::MULTILINE;
                }
                doc.set_field(&g);
            }
        }
        ids.push(id);
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::Pen;
    use crate::fonts::Font;
    use kurbo::Affine;

    #[test]
    fn a_printed_form() {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 600., 800.);
        let mut pen = Pen::new();
        let f = Font::SANS;
        pen.fill([0.; 3]).line([0.; 3]).width(0.8);
        pen.say(&mut d, "Application for a parking place", &f, 16., 50., 750.);
        // A rule below the title is not a place to write.
        pen.op(&[50., 742.], "m").op(&[550., 742.], "l").op(&[], "S");
        pen.say(&mut d, "First name:", &f, 10., 50., 700.);
        pen.op(&[110., 698.], "m").op(&[300., 698.], "l").op(&[], "S");
        pen.say(&mut d, "Phone ______________ Fax ______________", &f, 10., 50., 670.);
        pen.say(&mut d, "Your code", &f, 10., 50., 640.);
        for i in 0..6 {
            pen.rect(Rect::new(120. + 15. * i as f64, 634., 135. + 15. * i as f64, 650.)).paint(false, true);
        }
        for (i, w) in ["Car", "Motorbike"].iter().enumerate() {
            let x = 50. + 100. * i as f64;
            pen.rect(Rect::new(x, 600., x + 10., 610.)).paint(false, true);
            pen.say(&mut d, w, &f, 10., x + 15., 601.);
            pen.shape(&kurbo::Circle::new((x + 305., 605.), 5.)).paint(false, true);
            pen.say(&mut d, ["Day", "Night"][i], &f, 10., x + 315., 601.);
        }
        // A table with a head and two empty rows, and cells with small headings.
        for y in [560., 540., 520., 500.] {
            pen.op(&[50., y], "m").op(&[350., y], "l").op(&[], "S");
        }
        for x in [50., 150., 350.] {
            pen.op(&[x, 500.], "m").op(&[x, 560.], "l").op(&[], "S");
        }
        pen.say(&mut d, "Plate", &f, 10., 55., 546.);
        pen.say(&mut d, "Make", &f, 10., 155., 546.);
        pen.rect(Rect::new(50., 400., 400., 470.)).paint(false, true);
        pen.say(&mut d, "Remarks:", &f, 8., 54., 460.);
        pen.op(&[50., 340.], "m").op(&[250., 340.], "l").op(&[], "S");
        pen.say(&mut d, "Signature of the applicant", &f, 8., 60., 330.);
        // Underlined words stay as they are.
        pen.say(&mut d, "Please read the rules.", &f, 10., 50., 300.);
        pen.op(&[50., 298.], "m").op(&[150., 298.], "l").op(&[], "S");
        let form = d.add(pen.form(Rect::new(0., 0., 600., 800.)));
        d.stamp_page(p, form, Affine::IDENTITY, false, None);
        let mut painter = Painter::new();
        let v = find(&d, &mut painter, p);
        let names: Vec<(&str, FieldKind)> = v.iter().map(|f| (f.name.as_str(), f.kind)).collect();
        use FieldKind::*;
        let want = [
            ("First name", Text), ("Phone", Text), ("Fax", Text), ("Your code", Text), ("Car", Check), ("Motorbike", Check), ("Day", Radio), ("Night", Radio),
            ("Plate", Text), ("Make", Text), ("Remarks", Text), ("Signature of the applicant", Sign),
        ];
        for w in want {
            assert!(names.contains(&w), "{w:?} in {names:?}");
        }
        assert_eq!(v.len(), 14, "{names:?}");
        assert_eq!(v.iter().find(|f| f.name == "Your code").unwrap().cells, Some(6));
        assert!(v.iter().find(|f| f.name == "Remarks").unwrap().multi);
        let ids = add(&mut d, p, &v);
        assert_eq!(ids.len(), 14);
        let form = d.form();
        assert_eq!(form.fields.len(), 13);
        let g = form.fields.iter().find(|f| f.kind == Radio).unwrap();
        assert_eq!(g.widgets.iter().map(|w| w.on.as_str()).collect::<Vec<_>>(), ["Day", "Night"]);
        // Nothing more is found the second time.
        assert_eq!(find(&d, &mut painter, p).len(), 0);
    }
}
