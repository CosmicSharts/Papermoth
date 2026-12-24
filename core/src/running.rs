//! Headers, footers and page numbers: lines that stand in the same place on page after page.
//!
//! They belong to the paper and not to the text. A Word file gets them as headers and footers;
//! everything else says them once, and the numbers of pages not at all.

use crate::flow::{Block, Cell, LARGE_ROMAN, PAGE, PAGES, Paper, Para, ROMAN, Span, Strip, Strips, Tab, Table, count_as};
use crate::fonts::Align;
use crate::layout::{Page, Part, What, body_size, largest};
use kurbo::Rect;
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// What was taken from the pages of a section: the parts above and those below the text.
#[derive(Debug, Default)]
pub struct Edges {
    pub all: [Vec<Part>; 2],
    pub even: Option<[Vec<Part>; 2]>,
    pub first: Option<[Vec<Part>; 2]>,
    pub start: Option<usize>,
}

/// A part near the edge of a page.
#[derive(Clone, Debug)]
struct Spot {
    page: usize,
    part: usize,
    /// The place of the page in the document.
    nr: usize,
    /// Distance from the edge of the paper.
    from: f64,
    /// Whether it is near enough to need nothing else that speaks for it.
    sure: bool,
    numbers: Vec<usize>,
}

/// The same line on several pages.
#[derive(Debug)]
struct Group {
    zone: usize,
    spots: Vec<Spot>,
    /// For each number in it the sign that takes its place, if it differs from page to page.
    signs: Vec<Option<char>>,
    /// The words with these signs in them.
    words: String,
    /// Nothing but the number of the page.
    bare: bool,
    /// A page number that is alone in its place, but follows from the others.
    alone: bool,
}

/// Stands for a number while lines are compared.
const NUMBER: char = '\u{fdd8}';
const SIGNS: [char; 4] = [PAGE, ROMAN, LARGE_ROMAN, PAGES];

// ---- Words -------------------------------------------------------------------------------

fn digit(c: char) -> Option<usize> {
    let from = match c {
        '0'..='9' => '0',
        '٠'..='٩' => '٠',
        '۰'..='۹' => '۰',
        _ => return None,
    };
    Some(c as usize - from as usize)
}

/// Go through the numbers in some words, and put the signs that `f` answers in their place.
fn numbers(t: &str, f: &mut dyn FnMut(usize) -> Option<char>) -> String {
    let mut o = String::with_capacity(t.len());
    let mut it = t.char_indices().peekable();
    while let Some((a, c)) = it.next() {
        let Some(mut v) = digit(c) else {
            o.push(c);
            continue;
        };
        let (mut n, mut e) = (1, a + c.len_utf8());
        while let Some((i, c)) = it.peek().copied() {
            let Some(d) = digit(c) else { break };
            v = v.saturating_mul(10).saturating_add(d);
            n += 1;
            e = i + c.len_utf8();
            it.next();
        }
        // Long ones are telephone numbers and codes.
        match if n <= 5 { f(v) } else { None } {
            Some(s) => o.push(s),
            None => o += &t[a..e],
        }
    }
    o
}

/// `iv` is 4. Only numbers written as they should be count, so that `mild` stays a word.
fn roman(t: &str) -> Option<(usize, char)> {
    let small = t.chars().all(|c| "ivxlcdm".contains(c));
    if t.is_empty() || t.len() > 12 || !small && !t.chars().all(|c| "IVXLCDM".contains(c)) {
        return None;
    }
    let low = t.to_ascii_lowercase();
    let v: Vec<i64> = low.chars().map(|c| match c {
        'i' => 1,
        'v' => 5,
        'x' => 10,
        'l' => 50,
        'c' => 100,
        'd' => 500,
        _ => 1000,
    }).collect();
    let n: i64 = v.iter().enumerate().map(|(i, k)| if v.get(i + 1).is_some_and(|m| m > k) { -k } else { *k }).sum();
    (n > 0 && count_as(n as usize, "lowerRoman") == low).then_some((n as usize, if small { ROMAN } else { LARGE_ROMAN }))
}
fn core(t: &str) -> &str {
    t.trim_matches(|c: char| !c.is_alphanumeric())
}

fn paras(w: &What) -> Vec<&Para> {
    match w {
        What::Para(p) => vec![p],
        What::Table(t) => t.rows.iter().flatten().flat_map(|c| &c.paras).collect(),
        What::Picture(_) => vec![],
    }
}
fn paras_mut(w: &mut What) -> Vec<&mut Para> {
    match w {
        What::Para(p) => vec![p],
        What::Table(t) => t.rows.iter_mut().flatten().flat_map(|c| &mut c.paras).collect(),
        What::Picture(_) => vec![],
    }
}

/// What a part is known by, the numbers in it, and how they are written.
fn key(p: &Part) -> Option<(String, Vec<usize>, char)> {
    if let What::Picture(d) = &p.what {
        let mut h = FxHasher::default();
        d.hash(&mut h);
        return Some((format!("{} {:x} {:.0} {:.0}", d.len(), h.finish(), p.rect.x0, p.rect.width()), vec![], '\0'));
    }
    let mut n = vec![];
    let mut o = String::new();
    for p in paras(&p.what) {
        let mut add = |t: &str| {
            o += &numbers(t, &mut |v| {
                n.push(v);
                Some(NUMBER)
            });
        };
        if let Some(m) = &p.mark {
            add(&m.text);
            add(" ");
        }
        p.spans.iter().for_each(|s| add(&s.text));
        add("\n");
    }
    let o = o.trim().to_string();
    if o.is_empty() || o.len() > 1600 {
        return None;
    }
    if n.is_empty()
        && let Some((v, sign)) = roman(core(&o))
    {
        return Some((o.replacen(core(&o), &NUMBER.to_string(), 1), vec![v], sign));
    }
    Some((o, n, PAGE))
}

/// Put signs into the words of a part. A sign in front of a list goes back to them too.
fn sign(p: &mut Part, signs: &[Option<char>]) {
    let old = signs.iter().flatten().find(|s| matches!(**s, ROMAN | LARGE_ROMAN)).copied();
    let mut it = signs.iter();
    for q in paras_mut(&mut p.what) {
        if let Some(m) = q.mark.take() {
            q.spans.insert(0, Span { text: m.text + " ", look: m.look });
        }
        for s in &mut q.spans {
            match old {
                Some(c) if roman(core(&s.text)).is_some() => s.text = s.text.replacen(core(&s.text), &c.to_string(), 1),
                Some(_) => {}
                None => s.text = numbers(&s.text, &mut |_| it.next().copied().flatten()),
            }
        }
    }
}

/// Words that go with the number of a page.
const PAGE_WORDS: [&str; 30] = [
    "page", "pages", "pg", "pp", "p", "seite", "seiten", "página", "páginas", "pagina", "pág", "pag", "sayfa", "sida", "side", "strona", "str", "strana", "oldal", "trang",
    "halaman", "страница", "стр", "сторінка", "σελίδα", "صفحة", "الصفحة", "ص", "صفحه", "पृष्ठ",
];
const OF_WORDS: [&str; 18] = ["of", "out", "von", "de", "sur", "di", "van", "da", "do", "из", "з", "من", "af", "av", "z", "od", "از", "από"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Token {
    Number,
    Page,
    Of,
    /// A line or a dot between other words.
    Sign,
    Word,
}
fn token(t: &str) -> Token {
    let number = t.contains(SIGNS);
    let rest: String = t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    let east = !rest.is_empty() && rest.chars().all(|c| "第页頁共ページ쪽페이지".contains(c));
    let (page, of) = (east || PAGE_WORDS.contains(&rest.as_str()), OF_WORDS.contains(&rest.as_str()));
    // `2-14` is page 14 of chapter 2, and `3/12` the third of twelve.
    match (number, rest.is_empty()) {
        (true, e) if e || page || of || rest.chars().all(|c| digit(c).is_some()) => Token::Number,
        (false, true) => Token::Sign,
        (false, _) if page => Token::Page,
        (false, _) if of => Token::Of,
        _ => Token::Word,
    }
}
fn tokens(t: &str) -> Vec<(&str, Token)> {
    let mut v: Vec<(&str, Token)> = t.split_whitespace().map(|w| (w, token(w))).collect();
    // The number behind `3 of` tells how many pages somebody counted, right or wrong.
    for i in 2..v.len() {
        let of = v[..i].iter().rev().take_while(|w| w.1 == Token::Of).count();
        let count = !v[i].0.contains(char::is_alphabetic) && v[i].0.contains(|c| digit(c).is_some() || c == NUMBER);
        if count && of > 0 && i > of && v[i - of - 1].1 == Token::Number {
            v[i].1 = Token::Number;
        }
    }
    v
}
/// The words without the number of the page and what belongs to it.
fn without_number(t: &str) -> String {
    let v = tokens(t);
    let mut out: Vec<&str> = vec![];
    for k in v.chunk_by(|a, b| (a.1 == Token::Word) == (b.1 == Token::Word)) {
        if !k.iter().any(|w| w.1 == Token::Number) {
            out.extend(k.iter().map(|w| w.0));
        }
    }
    out.join(" ").trim_matches(|c: char| !c.is_alphanumeric() && !"()[]\"“”'.!?%".contains(c)).to_string()
}

// ---- Finding them ------------------------------------------------------------------------

/// Do these numbers count the pages? Each comes with the place of its page in the document.
fn counts(v: &[(usize, usize)], pages: usize) -> bool {
    let good = v.windows(2).filter(|w| w[0].0 != w[1].0 && w[1].1 as i64 - w[0].1 as i64 == w[1].0 as i64 - w[0].0 as i64).count();
    v.len() > 1 && good * 2 >= v.len() - 1 || v.len() > 2 && v.len() * 10 >= pages * 6 && v.windows(2).all(|w| w[1].1 > w[0].1)
}

/// Make groups of lines that are the same but for the number of the page.
fn divide(zone: usize, text: &str, how: char, spots: Vec<Spot>, pages: usize, out: &mut Vec<Group>) {
    let n = spots[0].numbers.len();
    let mut signs = vec![None; n];
    for k in 0..n {
        let v: Vec<(usize, usize)> = spots.iter().map(|s| (s.nr, s.numbers[k])).collect();
        if v.iter().all(|x| x.1 == v[0].1) {
            continue;
        }
        if counts(&v, pages) {
            signs[k] = Some(how);
            continue;
        }
        // Something else that changes, such as the number of a chapter: a line of its own for each.
        let mut by: BTreeMap<usize, Vec<Spot>> = BTreeMap::new();
        for s in spots {
            by.entry(s.numbers[k]).or_default().push(s);
        }
        by.into_values().for_each(|v| divide(zone, text, how, v, pages, out));
        return;
    }
    if signs.iter().any(Option::is_some) {
        for (k, s) in signs.iter_mut().enumerate() {
            if s.is_none() && spots[0].numbers[k] == pages {
                *s = Some(PAGES);
            }
        }
    }
    let mut g = Group { zone, spots, signs, words: text.to_string(), bare: false, alone: false };
    g.name();
    out.push(g);
}

impl Group {
    fn name(&mut self) {
        let mut it = self.signs.iter();
        self.words = self.words.chars().map(|c| if c == NUMBER { it.next().copied().flatten().unwrap_or(NUMBER) } else { c }).collect();
        let v = tokens(&self.words);
        self.bare = v.iter().any(|w| w.1 == Token::Number) && v.iter().all(|w| w.1 == Token::Number || w.1 != Token::Word && !w.0.contains(NUMBER))
            || !self.words.contains(NUMBER) && !self.words.contains(char::is_alphanumeric) && !self.words.contains(SIGNS);
    }
    /// The number of the page, where this line says it.
    fn page_number(&self) -> Option<usize> {
        self.signs.iter().position(|s| s.is_some_and(|s| s != PAGES))
    }
    /// Is it on enough pages to belong to the paper?
    fn runs(&self, pages: &[Page], body: f64) -> bool {
        if self.alone {
            return true;
        }
        let Some(first) = self.spots.first() else { return false };
        // The longest row of pages after each other. Left and right pages may differ.
        let (mut best, mut row) = (1, 1);
        for w in self.spots.windows(2) {
            row = if w[1].page - w[0].page <= 2 { row + 1 } else { 1 };
            best = best.max(row);
        }
        if best < if pages.len() <= 4 || self.bare { 2 } else { 3 } {
            return false;
        }
        let pg = &pages[first.page];
        let part = &pg.parts[first.part];
        let v = paras(&part.what);
        let size = v.iter().map(|p| largest(p)).fold(0., f64::max);
        let number = self.page_number().is_some();
        // Large type names a chapter, unless it is there nearly always.
        if size > body * 1.3 && (number || self.spots.len() * 10 < pages.len() * 6) {
            return false;
        }
        // `Section 3` above one page and `Section 4` above the next are headings.
        if number && !self.bare && !tokens(&self.words).iter().any(|w| w.1 == Token::Page) {
            let outer = first.from + part.rect.height() < pg.size.1 * 0.075;
            let bold = v.iter().flat_map(|p| &p.spans).all(|s| s.look.bold);
            return outer && !bold && size < body * 1.05;
        }
        true
    }
}

fn find(pages: &[Page]) -> Vec<Group> {
    let body = body_size(pages);
    // The same words at the same edge.
    let mut same: BTreeMap<(usize, char, String, usize), Vec<Spot>> = BTreeMap::new();
    for (i, pg) in pages.iter().enumerate() {
        let h = pg.size.1;
        let mut nth: FxHashMap<(usize, String), usize> = FxHashMap::default();
        for (k, p) in pg.parts.iter().enumerate() {
            let (zone, from, near) = if p.rect.y1 < h * 0.25 {
                (0, p.rect.y0, p.rect.y1)
            } else if p.rect.y0 > h * 0.75 {
                (1, h - p.rect.y1, h - p.rect.y0)
            } else {
                continue;
            };
            let Some((t, numbers, how)) = key(p) else { continue };
            let n = nth.entry((zone, t.clone())).or_default();
            *n += 1;
            same.entry((zone, how, t, *n)).or_default().push(Spot { page: i, part: k, nr: pg.nr, from, sure: near < h * 0.12, numbers });
        }
    }
    let mut out: Vec<Group> = vec![];
    for ((zone, how, text, _), mut v) in same {
        v.sort_by(|a, b| a.from.total_cmp(&b.from));
        // At the same height, give or take a little.
        let mut rows: Vec<Vec<Spot>> = vec![];
        for s in v {
            match rows.last_mut().filter(|r| r.last().is_some_and(|l| s.from - l.from < 8.)) {
                Some(r) => r.push(s),
                None => rows.push(vec![s]),
            }
        }
        for mut r in rows {
            r.sort_by_key(|s| s.page);
            divide(zone, &text, how, r, pages.len(), &mut out);
        }
    }
    // A page number that stands alone in its place counts when it follows from the others.
    let mut ways: BTreeMap<i64, usize> = BTreeMap::new();
    for g in &out {
        if let Some(k) = g.page_number() {
            g.spots.iter().for_each(|s| *ways.entry(s.numbers[k] as i64 - s.nr as i64).or_default() += 1);
        }
    }
    let way = ways.into_iter().max_by_key(|w| w.1).map_or(1, |w| w.0);
    for g in &mut out {
        if let [s] = &g.spots[..]
            && s.sure
            && let [n] = s.numbers[..]
            && g.signs == [None]
            && n as i64 - s.nr as i64 == way
        {
            let words = g.words.clone();
            g.signs = vec![Some(PAGE)];
            g.name();
            g.alone = g.bare;
            if !g.alone {
                (g.signs, g.words, g.bare) = (vec![None], words, false);
            }
        }
    }
    // What is further from the edge counts only when nothing but such lines stands before it.
    for _ in 0..8 {
        out.retain(|g| g.runs(pages, body));
        let taken: FxHashSet<(usize, usize)> = out.iter().flat_map(|g| &g.spots).map(|s| (s.page, s.part)).collect();
        let mut lost = false;
        for g in &mut out {
            let (n, zone) = (g.spots.len(), g.zone);
            g.spots.retain(|s| {
                let pg = &pages[s.page];
                s.sure
                    || pg.parts.iter().enumerate().all(|(k, p)| {
                        let from = if zone == 0 { p.rect.y0 } else { pg.size.1 - p.rect.y1 };
                        from > s.from - 2. || taken.contains(&(s.page, k))
                    })
            });
            lost |= g.spots.len() < n;
        }
        if !lost {
            break;
        }
    }
    out.retain(|g| g.runs(pages, body));
    out
}

// ---- Taking them away --------------------------------------------------------------------

/// Take headers, footers and page numbers from the pages. `runs` are the pages that make up each
/// section. With `headers` they are the answer; what is no header after all, and without
/// `headers` everything, is said once, at the edge of the first page that has it.
pub fn take(pages: &mut [Page], runs: &[Range<usize>], headers: bool) -> Vec<Edges> {
    let mut out: Vec<Edges> = runs.iter().map(|_| Edges::default()).collect();
    if pages.len() < 2 {
        return out;
    }
    let groups = find(pages);
    if groups.is_empty() {
        return out;
    }
    let mut gone: FxHashSet<(usize, usize)> = FxHashSet::default();
    let mut said = vec![false; groups.len()];
    if headers {
        // The lines that most of these pages have.
        let mut class = |v: &[usize]| -> [Vec<Part>; 2] {
            let mut o: [Vec<Part>; 2] = Default::default();
            let mut hits: Vec<(usize, Vec<&Spot>)> =
                groups.iter().enumerate().map(|(k, g)| (k, g.spots.iter().filter(|s| v.contains(&s.page)).collect::<Vec<_>>())).filter(|h| !h.1.is_empty() && h.1.len() * 2 >= v.len()).collect();
            hits.sort_by_key(|h| std::cmp::Reverse(h.1.len()));
            for (k, s) in hits {
                let g = &groups[k];
                let mut p = pages[s[0].page].parts[s[0].part].clone();
                // Two lines that share a place differ from page to page.
                if o[g.zone].iter().any(|q| q.rect.intersect(p.rect).area() > p.rect.area().min(q.rect.area()) * 0.2) {
                    continue;
                }
                sign(&mut p, &g.signs);
                o[g.zone].push(p);
                said[k] = true;
                gone.extend(s.iter().map(|s| (s.page, s.part)));
            }
            o
        };
        let mut follow = 1;
        for (r, e) in runs.iter().zip(&mut out) {
            // The number of the first page, as its lines or those of later pages say it.
            let mut ways: BTreeMap<i64, usize> = BTreeMap::new();
            for g in &groups {
                if let Some(k) = g.page_number() {
                    g.spots.iter().filter(|s| r.contains(&s.page)).for_each(|s| *ways.entry(s.numbers[k] as i64 - (s.page - r.start) as i64).or_default() += 1);
                }
            }
            let start = ways.into_iter().max_by_key(|w| w.1).map(|w| w.0.max(0) as usize);
            let number = start.unwrap_or(follow);
            e.start = start.filter(|s| *s != follow);
            follow = number + r.len();
            let rest: Vec<usize> = if r.len() > 1 { (r.start + 1..r.end).collect() } else { vec![r.start] };
            let (even, odd): (Vec<usize>, Vec<usize>) = rest.iter().partition(|p| (number + **p - r.start).is_multiple_of(2));
            if even.len() > 1 && odd.len() > 1 {
                e.all = class(&odd);
                e.even = Some(class(&even)).filter(|v| !alike(v, &e.all));
            } else {
                e.all = class(&rest);
            }
            if r.len() > 1 {
                let like = e.even.as_ref().filter(|_| number.is_multiple_of(2)).unwrap_or(&e.all);
                let first = class(&[r.start]);
                e.first = (!alike(&first, like)).then_some(first);
            }
        }
    }
    // What is left is said once, unless the text has it too.
    let all: FxHashSet<(usize, usize)> = groups.iter().flat_map(|g| &g.spots).map(|s| (s.page, s.part)).collect();
    let plain = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let mut text: Option<String> = None;
    let mut keep: Vec<(usize, usize, Part)> = vec![];
    for (g, said) in groups.iter().zip(said) {
        let first = g.spots.iter().find(|s| !gone.contains(&(s.page, s.part)));
        let Some(s) = first.filter(|_| !said && !g.bare) else { continue };
        let mut p = pages[s.page].parts[s.part].clone();
        sign(&mut p, &g.signs);
        for q in paras_mut(&mut p.what) {
            let t = q.text();
            if t.contains(SIGNS) {
                let look = q.spans.first().map(|s| s.look.clone()).unwrap_or_default();
                q.spans = vec![Span { text: without_number(&t), look }];
                q.spans.retain(|s| !s.text.is_empty());
            }
        }
        let words = plain(&paras(&p.what).iter().map(|p| p.text()).collect::<String>());
        if !matches!(p.what, What::Picture(_)) {
            let text = text.get_or_insert_with(|| {
                let mut o = String::from("\n");
                for (i, pg) in pages.iter().enumerate() {
                    for (_, p) in pg.parts.iter().enumerate().filter(|(k, _)| !all.contains(&(i, *k))) {
                        paras(&p.what).iter().for_each(|p| o += &(plain(&p.text()) + "\n"));
                    }
                }
                o
            });
            // A few letters are in every text; they have to be a paragraph of their own.
            let there = if words.chars().count() < 12 { text.contains(&format!("\n{words}\n")) } else { text.contains(&words) };
            if words.is_empty() || there {
                continue;
            }
        }
        keep.push((s.page, g.zone, p));
    }
    for (i, pg) in pages.iter_mut().enumerate() {
        let mut k = 0;
        pg.parts.retain(|_| {
            k += 1;
            !all.contains(&(i, k - 1))
        });
    }
    keep.sort_by(|a, b| a.2.rect.y0.total_cmp(&b.2.rect.y0).then(a.2.rect.x0.total_cmp(&b.2.rect.x0)));
    keep.into_iter().for_each(|(i, zone, p)| pages[i].edge[zone].push(p));
    out
}

fn words(p: &Part) -> String {
    match &p.what {
        What::Picture(d) => format!("{} {:.0}", d.len(), p.rect.width()),
        w => paras(w).iter().map(|p| p.text()).collect::<Vec<_>>().join("\n"),
    }
}
/// The same lines in the same places.
fn alike(a: &[Vec<Part>; 2], b: &[Vec<Part>; 2]) -> bool {
    let near = |a: f64, b: f64, d: f64| (a - b).abs() < d;
    a.iter().zip(b).all(|(a, b)| {
        a.len() == b.len()
            && a.iter().all(|p| {
                b.iter().any(|q| {
                    let (r, s) = (p.rect, q.rect);
                    near(r.y0, s.y0, 8.) && (near(r.x0, s.x0, 4.) || near(r.x1, s.x1, 4.) || near(r.center().x, s.center().x, 4.)) && words(p) == words(q)
                })
            })
    })
}

// ---- Setting them anew -------------------------------------------------------------------

/// Headers and footers for paper with these margins.
pub fn strips(e: Edges, paper: &Paper) -> Strips {
    let pair = |[a, b]: [Vec<Part>; 2]| [strip(a, paper, false), strip(b, paper, true)];
    Strips { all: pair(e.all), even: e.even.map(pair), first: e.first.map(pair), start: e.start }
}

fn strip(mut v: Vec<Part>, paper: &Paper, low: bool) -> Strip {
    let mut s = Strip::default();
    v.retain(|p| {
        if let What::Picture(d) = &p.what {
            s.fixed.push((d.clone(), p.rect));
        }
        !matches!(p.what, What::Picture(_))
    });
    let Some(all) = v.iter().map(|p| p.rect).reduce(|a, b| a.union(b)) else { return s };
    s.gap = if low { paper.h - all.y1 } else { all.y0 }.max(0.);
    v.sort_by(|a, b| a.rect.y0.total_cmp(&b.rect.y0));
    // Pieces at the same height are one row.
    let mut rows: Vec<Vec<Part>> = vec![];
    for p in v {
        let level = |q: &Part| q.rect.y1.min(p.rect.y1) - q.rect.y0.max(p.rect.y0) > q.rect.height().min(p.rect.height()) * 0.5;
        match rows.last_mut().filter(|r| r.iter().any(level)) {
            Some(r) => r.push(p),
            None => rows.push(vec![p]),
        }
    }
    let mut last: Option<f64> = None;
    for r in rows {
        let Some(all) = r.iter().map(|p| p.rect).reduce(|a, b| a.union(b)) else { continue };
        let gap = last.map_or(0., |l| (all.y0 - l).max(0.));
        last = Some(all.y1);
        s.blocks.push(row(r, paper, gap));
    }
    s
}

fn one_line(p: &Part) -> bool {
    matches!(&p.what, What::Para(q) if p.rect.height() < largest(q) * 1.9)
}

/// The pieces of a row from left to right.
fn row(mut v: Vec<Part>, paper: &Paper, gap: f64) -> Block {
    v.sort_by(|a, b| a.rect.x0.total_cmp(&b.rect.x0));
    let wide = paper.w - paper.margin[0] - paper.margin[2];
    let rtl = crate::script::most_rtl(v.iter().map(words));
    // Seen from where the lines begin: start and end of a piece from the margin there.
    let along = |r: Rect| if rtl { (paper.w - paper.margin[2] - r.x1, paper.w - paper.margin[2] - r.x0) } else { (r.x0 - paper.margin[0], r.x1 - paper.margin[0]) };
    let middle = |a: f64, b: f64, d: f64| {
        let m = (a + b) / 2.;
        let paper_middle = if rtl { paper.w / 2. - paper.margin[2] } else { paper.w / 2. - paper.margin[0] };
        (m - wide / 2.).abs() < d || (m - paper_middle).abs() < d
    };
    if rtl {
        v.reverse();
    }
    let plain = |mut p: Para| {
        p.mark = None;
        (p.before, p.after, p.first, p.left, p.right) = (0., 0., 0., 0., 0.);
        (p.head, p.keep, p.align, p.sides) = (0, false, Align::Left, false);
        p.rtl = rtl.then_some(true);
        p
    };
    if v.len() == 1 {
        let part = v.remove(0);
        let line = one_line(&part);
        let (a, b) = along(part.rect);
        return match part.what {
            What::Para(q) => {
                let (align, first, lead) = (q.align, q.first, q.lead);
                let mut p = Para { before: gap, ..plain(q) };
                let far = |x: f64| if x.abs() > 1.5 { x } else { 0. };
                if !line {
                    // A little more room, or its lines would break elsewhere.
                    (p.align, p.first, p.lead) = (align, first, lead);
                    (p.left, p.right) = (far(a), far(wide - b - 2.));
                } else {
                    p.lead = 1.2;
                    if a > 12. && middle(a, b, 12.) {
                        p.align = Align::Center;
                        let off = far(a + b - wide);
                        (p.left, p.right) = (off.max(0.), (-off).max(0.));
                    } else if b > wide - 14. && a > wide - b {
                        (p.align, p.right) = (Align::Right, far(wide - b));
                    } else {
                        p.left = far(a);
                        // The end of a long line may stand out.
                        p.right = (wide - b - 2.).min(0.);
                    }
                }
                Block::Para(p)
            }
            What::Table(t) => Block::Table(Table { left: a.max(0.), after: 0., ..t }),
            What::Picture(data) => Block::Picture { data, w: Some(part.rect.width()), h: Some(part.rect.height()), align: Align::Left },
        };
    }
    if v.iter().all(one_line) {
        let mut p = plain(Para::default());
        (p.before, p.lead) = (gap, 1.2);
        for (i, part) in v.into_iter().enumerate() {
            let (a, b) = along(part.rect);
            let What::Para(q) = part.what else { continue };
            if i == 0 && a < 40. {
                p.left = if a.abs() > 1.5 { a } else { 0. };
            } else {
                let tab = if b > wide - 20. {
                    Tab { at: b, align: Align::Right, fill: None }
                } else if middle(a, b, 14.) {
                    Tab { at: (a + b) / 2., align: Align::Center, fill: None }
                } else {
                    Tab { at: a, align: Align::Left, fill: None }
                };
                p.right = p.right.min(wide - b).min(0.);
                p.tabs.push(tab);
                let look = q.spans.first().map(|s| s.look.clone()).unwrap_or_default();
                p.spans.push(Span { text: "\t".into(), look });
            }
            p.spans.extend(q.spans);
        }
        return Block::Para(p);
    }
    // Pieces with several lines stand beside each other in a table without lines.
    let at: Vec<(f64, f64)> = v.iter().map(|p| along(p.rect)).collect();
    let mut sides = vec![at[0].0.min(0.)];
    sides.extend(at.windows(2).map(|w| (w[0].1 + w[1].0) / 2.));
    sides.push(at[at.len() - 1].1.max(wide));
    let n = v.len();
    let cells = v.into_iter().enumerate().map(|(i, part)| {
        let (a, b) = at[i];
        let align = if i + 1 == n && b > wide - 20. {
            Align::Right
        } else if i > 0 && middle(a, b, 14.) {
            Align::Center
        } else {
            Align::Left
        };
        let paras = match part.what {
            What::Para(q) => vec![Para { align, ..plain(q) }],
            What::Table(t) => t.rows.into_iter().map(|r| {
                // A small table inside the row: its cells with gaps between them.
                let mut p = plain(Para::default());
                for (k, q) in r.into_iter().flat_map(|c| c.paras).enumerate() {
                    if k > 0 {
                        p.spans.push(Span::new("\t", &q.spans.first().map(|s| s.look.clone()).unwrap_or_default()));
                    }
                    p.spans.extend(q.spans);
                }
                p
            }).collect(),
            What::Picture(_) => vec![],
        };
        Cell { paras, span: 1, back: None }
    }).collect();
    let widths = sides.windows(2).map(|w| (w[1] - w[0]).max(10.)).collect();
    Block::Table(Table { rows: vec![cells], widths, line: None, pad: 0., after: 0., rtl: Some(rtl), ..Table::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_numbers() {
        assert_eq!(roman("xiv"), Some((14, ROMAN)));
        assert_eq!(roman("IX"), Some((9, LARGE_ROMAN)));
        assert_eq!(roman("mild"), None);
        assert_eq!(roman("iiii"), None);
        let mut n = vec![];
        let t = numbers("Page 12 of ٤٥, call 0501234567", &mut |v| {
            n.push(v);
            Some('#')
        });
        assert_eq!((t.as_str(), n), ("Page # of #, call 0501234567", vec![12, 45]));
        assert_eq!(without_number(&format!("ACME Manual | Page {PAGE} of {PAGES}")), "ACME Manual");
        assert_eq!(without_number(&format!("{PAGE} ACME Manual")), "ACME Manual");
        assert_eq!(without_number(&format!("Chapter 2 – {PAGE}")), "Chapter 2");
        assert_eq!(without_number(&format!("– {ROMAN} –")), "");
        assert_eq!(without_number(&format!("Page {PAGE} of 11 · Rules")), "Rules");
        assert_eq!(without_number(&format!("2-{PAGE}")), "");
        assert_eq!(token(&format!("第{PAGE}页")), Token::Number);
        assert!(counts(&[(0, 1), (1, 2), (3, 4)], 4));
        assert!(counts(&[(0, 3), (1, 7), (2, 12)], 3));
        assert!(!counts(&[(0, 1), (1, 1), (2, 1), (3, 2)], 4));
    }

    /// Pages with the given lines: distance from the top, from the left, size, words.
    fn page(nr: usize, v: &[(f64, f64, f64, String)]) -> Page {
        let parts = v.iter().map(|(y, x, size, t)| {
            let look = crate::flow::Look { size: *size, ..Default::default() };
            Part { what: What::Para(Para::plain(t.as_str(), &look)), rect: Rect::new(*x, *y, x + t.chars().count() as f64 * size * 0.5, y + size * 1.2) }
        }).collect();
        Page { size: (600., 800.), parts, nr, ..Page::default() }
    }
    fn said(v: &[Part]) -> Vec<String> {
        v.iter().map(words).collect()
    }

    #[test]
    fn found_and_taken() {
        // Left and right pages, a first page without lines, and numbers that begin at 5.
        let make = || -> Vec<Page> {
            (0..8usize).map(|i| {
                let mut v = vec![(200., 60., 11., format!("Text number {} of this page tells something new.", i * 37 + 4)), (700., 60., 11., format!("Its last words are {}.", ["one", "two", "red", "blue", "tall", "small", "new", "old"][i]))];
                if i > 0 {
                    let odd = (i + 5) % 2 == 1;
                    v.push((30., if odd { 420. } else { 60. }, 9., "The Rain Book".into()));
                    v.push((760., if odd { 520. } else { 60. }, 9., format!("{}", i + 5)));
                }
                page(i, &v)
            }).collect()
        };
        let mut v = make();
        let e = &take(&mut v, &[0..8], true)[0];
        assert!(v.iter().all(|p| p.parts.len() == 2 && p.edge.iter().all(Vec::is_empty)), "{v:?}");
        assert_eq!(e.start, Some(5));
        assert_eq!((said(&e.all[0]), said(&e.all[1])), (vec!["The Rain Book".to_string()], vec![PAGE.to_string()]));
        let even = e.even.as_ref().expect("left pages differ");
        assert!(even[0][0].rect.x0 < 100. && e.all[0][0].rect.x0 > 400.);
        assert!(e.first.as_ref().is_some_and(|f| f.iter().all(Vec::is_empty)));
        // As plain text the title is said once and the numbers go.
        let mut v = make();
        take(&mut v, &[0..8], false);
        assert_eq!(v.iter().map(|p| p.edge[0].len()).collect::<Vec<_>>(), [0, 1, 0, 0, 0, 0, 0, 0]);
        assert!(v.iter().all(|p| p.edge[1].is_empty() && p.parts.len() == 2));
    }

    #[test]
    fn headings_and_other_numbers_stay() {
        // `Section 1` on page one and `Section 2` on page two; a price that comes twice; a table's number.
        let mut v: Vec<Page> = (0..5usize).map(|i| {
            page(i, &[(60., 60., 14., format!("Section {}", i + 1)), (300., 60., 11., "Text".into()), (690., 60., 11., if i % 3 == 0 { "Total 120".into() } else { format!("Row {}", i * i + 3) })])
        }).collect();
        let e = &take(&mut v, &[0..5], true)[0];
        assert!(e.all.iter().all(Vec::is_empty) && e.first.is_none());
        assert!(v.iter().all(|p| p.parts.len() == 3), "{v:?}");
        // Two pages, the second with its number.
        let mut v = vec![page(0, &[(100., 60., 11., "Dear all".into())]), page(1, &[(100., 60., 11., "Yours".into()), (770., 290., 9., "2".into())])];
        take(&mut v, &[0..2], false);
        assert_eq!(v[1].parts.len(), 1);
    }
}
