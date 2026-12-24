//! Documents as Word files, workbooks, web pages, Markdown and plain text.

use crate::doc::Doc;
use crate::flow::{Block, Cell, LARGE_ROMAN, Look, PAGE, PAGES, Para, ROMAN, Section, Span, Strip, Table};
use crate::fonts::Align;
use crate::layout::{self, Number, Page, Taste, number};
use crate::obj::Id;
use crate::render::Painter;
use rustc_hash::FxHashMap;
use std::fmt::Write as _;

/// What was read from a document, ready to be written as something else.
#[derive(Default)]
pub struct Book {
    pub title: String,
    pub author: String,
    /// One part for each size of paper.
    pub parts: Vec<Section>,
}

impl Book {
    /// Read pages. With `headers`, lines that come again on every page are kept as headers and
    /// footers, otherwise they are said once. `step` is told how many pages are done and may stop
    /// the work by answering `false`.
    pub fn read(doc: &Doc, painter: &mut Painter, pages: &[Id], taste: &Taste, breaks: bool, headers: bool, step: &mut dyn FnMut(usize) -> bool) -> Option<Self> {
        let mut v: Vec<Page> = vec![];
        for (i, p) in pages.iter().enumerate() {
            if !step(i) {
                return None;
            }
            v.push(layout::read_page(doc, painter, *p, taste));
        }
        Some(Self::from_pages(doc, v, breaks, headers))
    }
    pub fn from_pages(doc: &Doc, pages: Vec<Page>, breaks: bool, headers: bool) -> Self {
        let i = doc.info();
        Self { title: i.title, author: i.author, parts: layout::sections(pages, breaks, headers) }
    }
    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.parts.iter().flat_map(|p| &p.blocks)
    }
    pub fn tables(&self) -> usize {
        self.blocks().filter(|b| matches!(b, Block::Table(_))).count()
    }
    /// The look that most words have.
    fn body(&self) -> Look {
        let mut n: Vec<(Look, usize)> = vec![];
        let mut add = |p: &Para| {
            for s in p.spans.iter().filter(|_| p.head == 0) {
                let k = Look { bold: false, italic: false, link: None, rise: 0., under: false, strike: false, back: None, ..s.look.clone() };
                match n.iter_mut().find(|x| x.0 == k) {
                    Some(x) => x.1 += s.text.len(),
                    None => n.push((k, s.text.len())),
                }
            }
        };
        for b in self.blocks() {
            match b {
                Block::Para(p) => add(p),
                Block::Table(t) => t.rows.iter().flatten().flat_map(|c| &c.paras).for_each(&mut add),
                _ => {}
            }
        }
        n.into_iter().max_by_key(|x| x.1).map(|x| x.0).unwrap_or_default()
    }
    fn is_rtl(&self) -> bool {
        let (mut a, mut b) = (0, 0);
        for p in self.blocks().filter_map(|b| if let Block::Para(p) = b { Some(p) } else { None }) {
            if p.rtl == Some(true) { a += 1 } else { b += 1 }
        }
        a > b
    }
}

fn esc(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '&' => o += "&amp;",
            '<' => o += "&lt;",
            '>' => o += "&gt;",
            '"' => o += "&quot;",
            '\t' | '\n' => o.push(c),
            // Signs that must not stand in such files at all.
            c if (c as u32) < 32 || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => o.push(c),
        }
    }
    o
}
fn hex(c: [f32; 3]) -> String {
    let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("{:02X}{:02X}{:02X}", b(c[0]), b(c[1]), b(c[2]))
}

// ---- Lists -------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sort {
    Bullet,
    Number,
    Small,
    Large,
    SmallRoman,
    LargeRoman,
}
/// Where a paragraph stands in a list.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    list: usize,
    depth: usize,
    sort: Sort,
    value: usize,
    /// Signs around the number.
    around: (&'static str, &'static str),
}

fn roman(t: &str) -> Option<usize> {
    let v: Option<Vec<usize>> = t.to_ascii_lowercase().chars().map(|c| Some(match c {
        'i' => 1,
        'v' => 5,
        'x' => 10,
        'l' => 50,
        'c' => 100,
        _ => return None,
    })).collect();
    let v = v?;
    let mut n = 0i64;
    for (i, k) in v.iter().enumerate() {
        n += if v.get(i + 1).is_some_and(|m| m > k) { -(*k as i64) } else { *k as i64 };
    }
    (n > 0).then_some(n as usize)
}

/// The number a mark such as `(iv)` stands for, in every way it can be read.
fn read_mark(t: &str) -> Vec<(Sort, usize, (&'static str, &'static str))> {
    let t = t.trim();
    if t.chars().count() == 1 && !t.chars().all(char::is_alphanumeric) {
        return vec![(Sort::Bullet, 1, ("", ""))];
    }
    let (core, around) = if let Some(c) = t.strip_prefix('(').and_then(|c| c.strip_suffix(')')) {
        (c, ("(", ")"))
    } else if let Some(c) = t.strip_suffix(')') {
        (c, ("", ")"))
    } else if let Some(c) = t.strip_suffix('.') {
        (c, ("", "."))
    } else {
        return vec![];
    };
    if let Ok(n) = core.parse::<usize>() {
        return vec![(Sort::Number, n, around)];
    }
    let mut out = vec![];
    let small = core.chars().all(|c| c.is_ascii_lowercase());
    if !small && !core.chars().all(|c| c.is_ascii_uppercase()) || core.is_empty() {
        return out;
    }
    if core.len() == 1 {
        let c = core.as_bytes()[0].to_ascii_lowercase();
        out.push((if small { Sort::Small } else { Sort::Large }, (c - b'a') as usize + 1, around));
    }
    if let Some(n) = roman(core) {
        out.push((if small { Sort::SmallRoman } else { Sort::LargeRoman }, n, around));
    }
    out
}

/// Find the lists among some blocks: one answer for each block.
fn lists(v: &[Block]) -> Vec<Option<Item>> {
    let mut out: Vec<Option<Item>> = vec![];
    // Lists that are open, from the outermost: indent, and the last item.
    let mut open: Vec<(f64, Item)> = vec![];
    let mut count = 0;
    let mut since = 0;
    for b in v {
        let Block::Para(p) = b else {
            since += 1;
            out.push(None);
            continue;
        };
        let marks = p.mark.as_ref().map(|m| read_mark(&m.text)).unwrap_or_default();
        if marks.is_empty() {
            // A paragraph inside a list item does not end the list, but a heading does.
            since += 1;
            if p.head > 0 || since > 3 {
                open.clear();
            }
            out.push(None);
            continue;
        }
        since = 0;
        while open.last().is_some_and(|o| o.0 > p.left + 5.) {
            open.pop();
        }
        let mut goes = None;
        if let Some((x, last)) = open.last()
            && (x - p.left).abs() <= 5.
        {
            goes = marks.iter().find(|m| m.0 == last.sort && m.2 == last.around && (m.0 == Sort::Bullet || m.1 == last.value + 1)).map(|m| Item { value: m.1, ..last.clone() });
        }
        let item = goes.unwrap_or_else(|| {
            if open.last().is_some_and(|o| (o.0 - p.left).abs() <= 5.) {
                open.pop();
            }
            count += 1;
            // `i.` begins a list of Roman numbers, `h.` goes on with letters.
            let m = marks.iter().find(|m| m.1 == 1 && !matches!(m.0, Sort::Small | Sort::Large) || m.1 == 1).unwrap_or(&marks[0]);
            Item { list: count, depth: open.len(), sort: m.0, value: m.1, around: m.2 }
        });
        match open.last_mut().filter(|o| (o.0 - p.left).abs() <= 5.) {
            Some(o) => o.1 = item.clone(),
            None => open.push((p.left, item.clone())),
        }
        out.push(Some(item));
    }
    out
}

// ---- Plain text --------------------------------------------------------------------------

pub fn text(b: &Book) -> String {
    let mut o = String::new();
    let mut last_item = false;
    for b in b.blocks() {
        match b {
            Block::Para(p) => {
                let item = p.mark.is_some();
                if !o.is_empty() && !(item && last_item) {
                    o.push('\n');
                }
                last_item = item;
                if let Some(m) = &p.mark {
                    let _ = write!(o, "{} ", m.text);
                }
                o += p.text().trim();
                o.push('\n');
            }
            Block::Table(t) => {
                o.push('\n');
                for r in &t.rows {
                    let mut line = vec![];
                    for c in r {
                        line.push(cell_text(c, " "));
                        line.extend((1..c.span.max(1)).map(|_| String::new()));
                    }
                    o += line.join("\t").trim_end();
                    o.push('\n');
                }
                last_item = false;
            }
            Block::Rule | Block::Break => o.push('\n'),
            Block::Picture { .. } => {}
        }
    }
    o
}
fn cell_text(c: &Cell, between: &str) -> String {
    c.paras.iter().map(Para::text).collect::<Vec<_>>().join(between).trim().to_string()
}

/// The words of a page where they stand, with spaces between them.
pub fn as_it_stands(doc: &Doc, painter: &mut Painter, page: Id) -> String {
    let (t, _) = painter.text(doc, page, &doc.layers_off(&Default::default()));
    let m = doc.page_matrix(page);
    let mut v: Vec<(f64, f64, f64, usize, String)> = vec![];
    let mut wide = vec![];
    for l in &t.lines {
        if (m * (l.base + l.dir) - m * l.base).atan2().abs() > 0.05 {
            continue;
        }
        // Pieces of a line that stand far apart are placed one by one.
        let mut run: Option<(f32, f32, String)> = None;
        let mut put = |r: Option<(f32, f32, String)>| {
            if let Some((a, b, w)) = r {
                let n = w.trim_end().chars().count();
                let p = m * l.at(a, 0.);
                let e = m * l.at(b, 0.);
                if n > 2 {
                    wide.push((e.x - p.x) / n as f64);
                }
                v.push((p.y, p.x, l.size as f64, n, w.trim_end().to_string()));
            }
        };
        for c in &t.chars[l.chars.clone()] {
            if c.ch == '\n' {
                continue;
            }
            match &mut run {
                Some(r) if c.glyph == crate::text::MADE || (c.a - r.1).abs() < l.size * 1.2 || l.rtl => {
                    if c.glyph != crate::text::MADE {
                        r.0 = r.0.min(c.a);
                        r.1 = r.1.max(c.b);
                    }
                    r.2.push(c.ch);
                }
                _ => put(run.replace((c.a, c.b, c.ch.to_string()))),
            }
        }
        put(run);
    }
    if v.is_empty() {
        return String::new();
    }
    wide.sort_by(f64::total_cmp);
    let w = wide.get(wide.len() / 3).copied().unwrap_or(5.).max(1.);
    let left = v.iter().map(|x| x.1).fold(f64::MAX, f64::min);
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut rows: Vec<Vec<(f64, f64, f64, usize, String)>> = vec![];
    for x in v {
        match rows.last_mut().filter(|r| (r[0].0 - x.0).abs() < r[0].2.min(x.2) * 0.4) {
            Some(r) => r.push(x),
            None => rows.push(vec![x]),
        }
    }
    let mut steps: Vec<f64> = rows.windows(2).map(|r| r[1][0].0 - r[0][0].0).collect();
    steps.sort_by(f64::total_cmp);
    let step = steps.get(steps.len() / 2).copied().unwrap_or(12.).max(1.);
    let mut o = String::new();
    let mut last: Option<f64> = None;
    for mut r in rows {
        if let Some(l) = last {
            for _ in 1..((r[0].0 - l) / step).round().clamp(1., 4.) as usize {
                o.push('\n');
            }
        }
        last = Some(r[0].0);
        r.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut at = 0;
        for (_, x, _, n, t) in r {
            let want = ((x - left) / w).round() as usize;
            let pad = want.saturating_sub(at).max((at > 0) as usize * 2).min(400);
            o.extend(std::iter::repeat_n(' ', pad));
            o += &t;
            at += pad + n;
        }
        o.push('\n');
    }
    o
}

// ---- Markdown ----------------------------------------------------------------------------

fn md_esc(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '~') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}
fn md_spans(v: &[Span], plain: bool) -> String {
    // Neighbors that look the same here are one.
    let mut parts: Vec<(bool, bool, bool, Option<&String>, String)> = vec![];
    for s in v {
        let k = (s.look.bold && !plain, s.look.italic, s.look.strike, s.look.link.as_ref());
        match parts.last_mut() {
            Some(p) if (p.0, p.1, p.2, p.3) == k => p.4 += &s.text,
            _ => parts.push((k.0, k.1, k.2, k.3, s.text.clone())),
        }
    }
    let mut o = String::new();
    for (b, i, s, l, t) in parts {
        let body = t.trim();
        if body.is_empty() {
            o += &t;
            continue;
        }
        let a = &t[..t.len() - t.trim_start().len()];
        let z = &t[t.trim_end().len()..];
        let sign = format!("{}{}{}", if s { "~~" } else { "" }, if b { "**" } else { "" }, if i { "*" } else { "" });
        let back: String = sign.chars().rev().collect();
        let w = format!("{sign}{}{back}", md_esc(body));
        o += a;
        o += &match l {
            Some(l) => format!("[{w}]({})", l.replace(' ', "%20").replace(')', "%29")),
            None => w,
        };
        o += z;
    }
    o
}

/// Markdown, and the pictures it shows, with their names.
pub fn markdown(b: &Book, folder: &str) -> (String, Vec<(String, Vec<u8>)>) {
    let mut o = String::new();
    let mut files = vec![];
    let all: Vec<&Block> = b.blocks().collect();
    let owned: Vec<Block> = all.iter().map(|b| (*b).clone()).collect();
    let items = lists(&owned);
    let mut was = false;
    for (b, item) in all.iter().zip(&items) {
        let is = item.is_some();
        if !o.is_empty() && !(is && was) {
            o.push('\n');
        }
        was = is;
        match b {
            Block::Para(p) => {
                if p.head > 0 {
                    let _ = writeln!(o, "{} {}", "#".repeat(p.head as usize), md_spans(&p.spans, true).trim());
                    continue;
                }
                let t = md_spans(&p.spans, false);
                let t = t.trim();
                match item {
                    Some(i) => {
                        let sign = if i.sort == Sort::Bullet { "-".to_string() } else { format!("{}.", i.value) };
                        let _ = writeln!(o, "{}{sign} {t}", "   ".repeat(i.depth));
                    }
                    None => {
                        let mark = p.mark.as_ref().map(|m| format!("{} ", md_esc(&m.text))).unwrap_or_default();
                        // A line must not begin like a heading or a list by accident.
                        let guard = if mark.is_empty() && (t.starts_with(['#', '+', '-']) || t.split_once('.').is_some_and(|x| !x.0.is_empty() && x.0.len() < 4 && x.0.bytes().all(|b| b.is_ascii_digit()))) { "\\" } else { "" };
                        if guard.is_empty() || !t.as_bytes()[0].is_ascii_digit() {
                            let _ = writeln!(o, "{mark}{guard}{t}");
                        } else {
                            let (n, r) = t.split_once('.').unwrap_or((t, ""));
                            let _ = writeln!(o, "{n}\\.{r}");
                        }
                    }
                }
            }
            Block::Table(t) => {
                let n = t.rows.iter().map(|r| r.iter().map(|c| c.span.max(1)).sum::<usize>()).max().unwrap_or(0);
                for (i, r) in t.rows.iter().enumerate() {
                    o.push('|');
                    let mut k = 0;
                    for c in r {
                        let w = c.paras.iter().map(|p| md_spans(&p.spans, i < t.head.max(1)).trim().to_string()).collect::<Vec<_>>().join("<br>");
                        let _ = write!(o, " {w} |");
                        (1..c.span.max(1)).for_each(|_| o += " |");
                        k += c.span.max(1);
                    }
                    (k..n).for_each(|_| o += " |");
                    o.push('\n');
                    if i == 0 {
                        o += "|";
                        (0..n).for_each(|_| o += " --- |");
                        o.push('\n');
                    }
                }
            }
            Block::Picture { data, .. } => {
                if !folder.is_empty() {
                    let n = format!("{folder}/picture {}.{}", files.len() + 1, kind_of(data));
                    let _ = writeln!(o, "![Picture {}]({})", files.len() + 1, n.replace(' ', "%20"));
                    files.push((n, data.to_vec()));
                }
            }
            Block::Rule | Block::Break => o += "---\n",
        }
    }
    (o, files)
}
fn kind_of(b: &[u8]) -> &'static str {
    if b.starts_with(&[0xff, 0xd8]) { "jpg" } else { "png" }
}

// ---- Web page ----------------------------------------------------------------------------

fn css_family(f: &str) -> String {
    let l = f.to_lowercase();
    let end = if ["courier", "mono", "consol", "menlo"].iter().any(|k| l.contains(k)) {
        "monospace"
    } else if ["times", "serif", "georgia", "garamond", "palatino", "cambria", "book", "roman", "minion"].iter().any(|k| l.contains(k)) && !l.contains("sans") {
        "serif"
    } else {
        "sans-serif"
    };
    format!("'{}',{end}", f.replace(['\'', '"', '\\', '<', '>', ';', '{', '}'], ""))
}

fn web_spans(v: &[Span], body: &Look, head: bool) -> String {
    let mut o = String::new();
    let base = v.first().map(|s| s.look.size).unwrap_or(body.size);
    for s in v {
        let l = &s.look;
        let mut css = String::new();
        if l.family != body.family {
            let _ = write!(css, "font-family:{};", css_family(&l.family));
        }
        if !head && (l.size - body.size).abs() > 0.6 || head && (l.size - base).abs() > 0.6 {
            let _ = write!(css, "font-size:{}pt;", l.size);
        }
        if l.color != body.color && l.link.is_none() {
            let _ = write!(css, "color:#{};", hex(l.color));
        }
        if let Some(b) = l.back {
            let _ = write!(css, "background:#{};", hex(b));
        }
        let mut t = esc(&s.text);
        if !css.is_empty() {
            t = format!("<span style=\"{css}\">{t}</span>");
        }
        for (on, n) in [(l.rise > 0.05, "sup"), (l.rise < -0.05, "sub"), (l.italic, "em"), (l.bold && !head, "strong"), (l.under, "u"), (l.strike, "s")] {
            if on {
                t = format!("<{n}>{t}</{n}>");
            }
        }
        if let Some(a) = &l.link {
            t = format!("<a href=\"{}\">{t}</a>", esc(a));
        }
        o += &t;
    }
    o
}

/// One file that holds everything, pictures too.
pub fn html(b: &Book, title: &str) -> String {
    let body = b.body();
    let mut o = String::new();
    let rtl = b.is_rtl();
    let title = if b.title.trim().is_empty() { title } else { b.title.trim() };
    let _ = write!(
        o,
        "<!doctype html>\n<html{}>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width\">\n<title>{}</title>\n<style>\nbody{{font:{}pt/1.45 {};color:#{};max-width:48em;margin:2em auto;padding:0 1.2em}}\nh1,h2,h3,h4,h5,h6{{line-height:1.2;margin:1.2em 0 .4em}}\np{{margin:.6em 0}}\nli>p{{margin:.2em 0}}\ntable{{border-collapse:collapse;margin:1em 0}}\ntd,th{{padding:.25em .6em;vertical-align:top;text-align:start}}\ntable.l td,table.l th{{border:1px solid #b5b5b5}}\nimg{{max-width:100%;height:auto}}\nfigure{{margin:1em 0}}\n</style>\n</head>\n<body>\n",
        if rtl { " dir=\"rtl\"" } else { "" },
        esc(title),
        body.size,
        css_family(&body.family),
        hex(body.color),
    );
    let all: Vec<Block> = b.blocks().cloned().collect();
    let items = lists(&all);
    // Lists that are open: their number, and the end of each.
    let mut open: Vec<(usize, &str)> = vec![];
    let para = |p: &Para, tag: &str| {
        let mut css = String::new();
        match p.align {
            Align::Center => css += "text-align:center;",
            Align::Right => css += "text-align:end;",
            Align::Justify => css += "text-align:justify;",
            Align::Left => {}
        }
        if p.left > 3. && p.mark.is_none() {
            let _ = write!(css, "margin-inline-start:{:.0}pt;", p.left);
        }
        if p.first.abs() > 3. {
            let _ = write!(css, "text-indent:{:.0}pt;", p.first);
        }
        if let Some(k) = p.back {
            let _ = write!(css, "background:#{};", hex(k));
        }
        let dir = if p.rtl == Some(true) && !rtl { " dir=\"rtl\"" } else if p.rtl != Some(true) && rtl && !p.text().chars().any(crate::script::is_rtl) { " dir=\"ltr\"" } else { "" };
        let style = if css.is_empty() { String::new() } else { format!(" style=\"{css}\"") };
        format!("<{tag}{dir}{style}>{}</{tag}>", web_spans(&p.spans, &body, p.head > 0))
    };
    for (b, item) in all.iter().zip(&items) {
        match item {
            Some(i) => {
                while open.last().is_some_and(|l| l.0 != i.list) && (open.len() > i.depth) {
                    let l = open.pop().unwrap_or((0, ""));
                    let _ = write!(o, "</li></{}>", l.1);
                }
                if open.last().is_some_and(|l| l.0 == i.list) {
                    o += "</li>\n<li>";
                } else {
                    let (tag, kind) = match i.sort {
                        Sort::Bullet => ("ul", ""),
                        Sort::Number => ("ol", ""),
                        Sort::Small => ("ol", " type=\"a\""),
                        Sort::Large => ("ol", " type=\"A\""),
                        Sort::SmallRoman => ("ol", " type=\"i\""),
                        Sort::LargeRoman => ("ol", " type=\"I\""),
                    };
                    let start = if i.value != 1 && tag == "ol" { format!(" start=\"{}\"", i.value) } else { String::new() };
                    let _ = write!(o, "\n<{tag}{kind}{start}>\n<li>");
                    open.push((i.list, tag));
                }
                if let Block::Para(p) = b {
                    o += &web_spans(&p.spans, &body, false);
                }
                continue;
            }
            None => {
                while let Some(l) = open.pop() {
                    let _ = writeln!(o, "</li></{}>", l.1);
                }
            }
        }
        match b {
            Block::Para(p) => {
                let tag = if p.head > 0 { format!("h{}", p.head.min(6)) } else { "p".into() };
                let mut p = p.clone();
                if let Some(m) = p.mark.take() {
                    p.spans.insert(0, Span { text: format!("{}\u{a0} ", m.text), look: m.look });
                }
                o += &para(&p, &tag);
                o.push('\n');
            }
            Block::Table(t) => {
                let back = t.rtl == Some(true);
                let dir = if back == rtl { "" } else if back { " dir=\"rtl\"" } else { " dir=\"ltr\"" };
                let _ = writeln!(o, "<table{}{dir}>", if t.line.is_some() { " class=\"l\"" } else { "" });
                for (i, r) in t.rows.iter().enumerate() {
                    o += "<tr>";
                    let tag = if i < t.head { "th" } else { "td" };
                    for c in r {
                        let span = if c.span > 1 { format!(" colspan=\"{}\"", c.span) } else { String::new() };
                        let mut css = c.back.map(|b| format!("background:#{};", hex(b))).unwrap_or_default();
                        match c.paras.first().map(|p| p.align) {
                            Some(Align::Center) => css += "text-align:center",
                            Some(Align::Right) => css += "text-align:end",
                            _ => {}
                        }
                        let back = if css.is_empty() { css } else { format!(" style=\"{css}\"") };
                        let inner = match &c.paras[..] {
                            [] => String::new(),
                            [p] => web_spans(&p.spans, &body, i < t.head),
                            v => v.iter().map(|p| web_spans(&p.spans, &body, i < t.head)).collect::<Vec<_>>().join("<br>"),
                        };
                        let _ = write!(o, "<{tag}{span}{back}>{inner}</{tag}>");
                    }
                    o += "</tr>\n";
                }
                o += "</table>\n";
            }
            Block::Picture { data, w, align, .. } => {
                let kind = if kind_of(data) == "jpg" { "jpeg" } else { "png" };
                let a = if *align == Align::Center { " style=\"text-align:center\"" } else { "" };
                let w = w.map(|w| format!(" style=\"width:{w:.0}pt\"")).unwrap_or_default();
                let _ = writeln!(o, "<figure{a}><img alt=\"\"{w} src=\"data:image/{kind};base64,{}\"></figure>", base64(data));
            }
            Block::Rule | Block::Break => o += "<hr>\n",
        }
    }
    while let Some(l) = open.pop() {
        let _ = writeln!(o, "</li></{}>", l.1);
    }
    o += "</body>\n</html>\n";
    o
}

pub fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    o
}

// ---- Word --------------------------------------------------------------------------------

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";

struct Word {
    body: Look,
    o: String,
    /// Kind, target, whether it lies outside.
    rels: Vec<(&'static str, String, bool)>,
    media: Vec<(String, Vec<u8>)>,
    links: FxHashMap<String, usize>,
    /// Sort, signs around, first value.
    nums: Vec<(Sort, (&'static str, &'static str), usize)>,
    list: FxHashMap<usize, usize>,
    page_break: bool,
    /// Headers and footers: their names, what is in them, and what that needs from other files.
    strips: Vec<(String, String, String)>,
    drawings: usize,
}

/// Twentieths of a point.
fn tw(p: f64) -> i64 {
    (p * 20.).round() as i64
}

impl Word {
    fn run_look(&self, l: &Look, base: &Look, tag: &str) -> String {
        let mut o = String::new();
        if l.family != base.family {
            let f = esc(&l.family);
            let _ = write!(o, "<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\" w:eastAsia=\"{f}\"/>");
        }
        if l.bold != base.bold {
            o += if l.bold { "<w:b/><w:bCs/>" } else { "<w:b w:val=\"0\"/><w:bCs w:val=\"0\"/>" };
        }
        if l.italic != base.italic {
            o += if l.italic { "<w:i/><w:iCs/>" } else { "<w:i w:val=\"0\"/><w:iCs w:val=\"0\"/>" };
        }
        if l.strike {
            o += "<w:strike/>";
        }
        if l.color != base.color {
            let _ = write!(o, "<w:color w:val=\"{}\"/>", hex(l.color));
        }
        if l.size != base.size {
            let n = (l.size * 2.).round().max(2.) as i64;
            let _ = write!(o, "<w:sz w:val=\"{n}\"/><w:szCs w:val=\"{n}\"/>");
        }
        if l.under {
            o += "<w:u w:val=\"single\"/>";
        }
        if let Some(b) = l.back {
            let _ = write!(o, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(b));
        }
        if l.rise.abs() > 0.05 {
            let _ = write!(o, "<w:vertAlign w:val=\"{}\"/>", if l.rise > 0. { "superscript" } else { "subscript" });
        }
        if o.is_empty() { o } else { format!("<{tag}>{o}</{tag}>") }
    }
    fn run(&self, t: &str, l: &Look, base: &Look, rtl: bool) -> String {
        let mut k = self.run_look(l, base, "w:rPr");
        if rtl && t.chars().any(crate::script::is_rtl) {
            k = if k.is_empty() { "<w:rPr><w:rtl/></w:rPr>".into() } else { k.replace("</w:rPr>", "<w:rtl/></w:rPr>") };
        }
        let mut o = String::new();
        for (i, line) in t.split('\n').enumerate() {
            for (j, w) in line.split('\t').enumerate() {
                let tab = if j > 0 { "<w:tab/>" } else { "" };
                let brk = if i > 0 && j == 0 { "<w:br/>" } else { "" };
                // The numbers of pages are worked out by the program that shows the file.
                let at = w.find([PAGE, ROMAN, LARGE_ROMAN, PAGES]).unwrap_or(w.len());
                if at > 0 || w.is_empty() || !tab.is_empty() || !brk.is_empty() {
                    let _ = write!(o, "<w:r>{k}{brk}{tab}<w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(&w[..at]));
                }
                let mut rest = &w[at..];
                while let Some(c) = rest.chars().next() {
                    let field = match c {
                        PAGE => " PAGE ",
                        ROMAN => " PAGE \\* roman ",
                        LARGE_ROMAN => " PAGE \\* ROMAN ",
                        PAGES => " NUMPAGES ",
                        _ => {
                            let e = rest.find([PAGE, ROMAN, LARGE_ROMAN, PAGES]).unwrap_or(rest.len());
                            let _ = write!(o, "<w:r>{k}<w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(&rest[..e]));
                            rest = &rest[e..];
                            continue;
                        }
                    };
                    let _ = write!(o, "<w:fldSimple w:instr=\"{field}\"><w:r>{k}<w:t>1</w:t></w:r></w:fldSimple>");
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
        o
    }
    fn link(&mut self, a: &str) -> usize {
        if let Some(i) = self.links.get(a) {
            return *i;
        }
        self.rels.push(("hyperlink", a.to_string(), true));
        self.links.insert(a.to_string(), self.rels.len());
        self.rels.len()
    }
    /// The look words of a heading have without saying so.
    fn base(&self, p: &Para) -> Look {
        if p.head == 0 {
            return self.body.clone();
        }
        self.heads(p.head)
    }
    fn heads(&self, n: u8) -> Look {
        const K: [f64; 6] = [1.8, 1.45, 1.25, 1.1, 1., 1.];
        Look { bold: true, size: (self.body.size * K[n.clamp(1, 6) as usize - 1] * 2.).round() / 2., ..self.body.clone() }
    }
    fn para(&mut self, p: &Para, item: Option<&Item>, cell: bool, sect: &str) {
        let mut k = String::new();
        if p.head > 0 {
            let _ = write!(k, "<w:pStyle w:val=\"Heading{}\"/>", p.head.min(6));
        } else if item.is_some() {
            k += "<w:pStyle w:val=\"ListParagraph\"/>";
        }
        if p.keep && p.head == 0 {
            k += "<w:keepNext/>";
        }
        if std::mem::take(&mut self.page_break) {
            k += "<w:pageBreakBefore/>";
        }
        if let Some(i) = item {
            let n = match self.list.get(&i.list) {
                Some(n) => *n,
                None => {
                    self.nums.push((i.sort, i.around, i.value));
                    self.list.insert(i.list, self.nums.len());
                    self.nums.len()
                }
            };
            let _ = write!(k, "<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{n}\"/></w:numPr>");
        }
        if let Some(b) = p.back {
            let _ = write!(k, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(b));
        }
        let own = p.mark.as_ref().filter(|_| item.is_none());
        let mut tabs: Vec<(i64, &str, &str)> = p.tabs.iter().map(|t| {
            let side = match t.align {
                Align::Center => "center",
                Align::Right => "right",
                _ => "left",
            };
            let fill = match t.fill {
                Some('.') => " w:leader=\"dot\"",
                Some('-') => " w:leader=\"hyphen\"",
                Some('_') => " w:leader=\"underscore\"",
                Some('·') => " w:leader=\"middleDot\"",
                _ => "",
            };
            (tw(t.at), side, fill)
        }).collect();
        if own.is_some() {
            tabs.push((tw(p.left), "left", ""));
        }
        if !tabs.is_empty() {
            tabs.sort_by_key(|t| t.0);
            k += "<w:tabs>";
            for (at, side, fill) in tabs {
                let _ = write!(k, "<w:tab w:val=\"{side}\"{fill} w:pos=\"{at}\"/>");
            }
            k += "</w:tabs>";
        }
        let rtl = p.rtl == Some(true);
        if rtl {
            k += "<w:bidi/>";
        }
        let lead = if cell { 1.2 } else { p.lead };
        let _ = write!(k, "<w:spacing w:before=\"{}\" w:after=\"{}\" w:line=\"{}\" w:lineRule=\"auto\"/>", tw(p.before), tw(p.after), (lead / 1.2 * 240.).round().clamp(200., 720.) as i64);
        if p.left != 0. || p.first != 0. || p.right != 0. {
            let _ = write!(k, "<w:ind w:left=\"{}\"", tw(p.left));
            if p.right != 0. {
                let _ = write!(k, " w:right=\"{}\"", tw(p.right));
            }
            if p.mark.is_some() {
                let _ = write!(k, " w:hanging=\"{}\"", tw(18f64.min(p.left)));
            } else if p.first < 0. {
                let _ = write!(k, " w:hanging=\"{}\"", tw(-p.first));
            } else if p.first > 0. {
                let _ = write!(k, " w:firstLine=\"{}\"", tw(p.first));
            }
            k += "/>";
        }
        match p.align {
            Align::Center => k += "<w:jc w:val=\"center\"/>",
            Align::Right => k += "<w:jc w:val=\"right\"/>",
            Align::Justify => k += "<w:jc w:val=\"both\"/>",
            Align::Left => {}
        }
        let _ = write!(self.o, "<w:p><w:pPr>{k}{sect}</w:pPr>");
        let base = self.base(p);
        if let Some(m) = own {
            let r = self.run(&format!("{}\t", m.text), &m.look, &base, rtl);
            self.o += &r;
        }
        for s in &p.spans {
            let r = self.run(&s.text, &s.look, &base, rtl);
            match &s.look.link {
                Some(a) => {
                    let i = self.link(a);
                    let _ = write!(self.o, "<w:hyperlink r:id=\"rId{i}\">{r}</w:hyperlink>");
                }
                None => self.o += &r,
            }
        }
        self.o += "</w:p>";
    }
    fn table(&mut self, t: &Table, width: f64) {
        let n = t.rows.iter().map(|r| r.iter().map(|c| c.span.max(1)).sum::<usize>()).max().unwrap_or(0);
        if n == 0 {
            return;
        }
        let mut w: Vec<f64> = t.widths.clone();
        w.resize(n, 0.);
        let some = w.iter().filter(|x| **x > 0.).sum::<f64>();
        let none = w.iter().filter(|x| **x <= 0.).count();
        w.iter_mut().filter(|x| **x <= 0.).for_each(|x| *x = ((width - some) / none as f64).max(24.));
        let sum: f64 = w.iter().sum();
        if sum > width + 8. || t.full {
            w.iter_mut().for_each(|x| *x *= width / sum);
        }
        self.o += "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/>";
        if t.rtl == Some(true) {
            self.o += "<w:bidiVisual/>";
        }
        let _ = write!(self.o, "<w:tblW w:w=\"{}\" w:type=\"dxa\"/>", w.iter().map(|x| tw(*x)).sum::<i64>());
        if t.left > 0. {
            let _ = write!(self.o, "<w:tblInd w:w=\"{}\" w:type=\"dxa\"/>", tw(t.left));
        }
        self.o += "<w:tblBorders>";
        for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            let _ = match t.line {
                Some(c) => write!(self.o, "<w:{side} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"{}\"/>", hex(c)),
                None => write!(self.o, "<w:{side} w:val=\"nil\"/>"),
            };
        }
        self.o += "</w:tblBorders><w:tblLayout w:type=\"fixed\"/><w:tblLook w:val=\"04A0\"/></w:tblPr><w:tblGrid>";
        for x in &w {
            let _ = write!(self.o, "<w:gridCol w:w=\"{}\"/>", tw(*x));
        }
        self.o += "</w:tblGrid>";
        for (i, r) in t.rows.iter().enumerate() {
            self.o += "<w:tr>";
            if i < t.head {
                self.o += "<w:trPr><w:tblHeader/></w:trPr>";
            }
            let mut at = 0;
            let empty = Cell { span: 1, ..Cell::default() };
            let used: usize = r.iter().map(|c| c.span.max(1)).sum();
            for c in r.iter().chain(std::iter::repeat_n(&empty, n - used.min(n))) {
                let k = c.span.max(1).min(n - at);
                let _ = write!(self.o, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", w[at..at + k].iter().map(|x| tw(*x)).sum::<i64>());
                if k > 1 {
                    let _ = write!(self.o, "<w:gridSpan w:val=\"{k}\"/>");
                }
                if let Some(b) = c.back {
                    let _ = write!(self.o, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(b));
                }
                self.o += "</w:tcPr>";
                for p in &c.paras {
                    self.para(p, None, true, "");
                }
                if c.paras.is_empty() {
                    self.o += "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\"/></w:pPr></w:p>";
                }
                self.o += "</w:tc>";
                at += k;
                if at >= n {
                    break;
                }
            }
            self.o += "</w:tr>";
        }
        self.o += "</w:tbl>";
    }
    /// The part of a drawing that says which picture it shows.
    fn graphic(&mut self, data: &[u8], w: f64, h: f64) -> String {
        let name = match self.media.iter().find(|m| m.1 == data) {
            Some(m) => m.0.clone(),
            None => {
                let name = format!("image{}.{}", self.media.len() + 1, kind_of(data));
                self.media.push((name.clone(), data.to_vec()));
                name
            }
        };
        self.rels.push(("image", format!("media/{name}"), false));
        self.drawings += 1;
        let (n, id) = (self.drawings, self.rels.len());
        let (cx, cy) = ((w * 12700.) as i64, (h * 12700.) as i64);
        format!(
            "<a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"Picture {n}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"
        )
    }
    fn picture(&mut self, data: &[u8], w: f64, h: f64, align: Align, width: f64) {
        let k = (width / w).min(1.);
        let (w, h) = (w * k, h * k);
        let g = self.graphic(data, w, h);
        let n = self.drawings;
        let (cx, cy) = ((w * 12700.) as i64, (h * 12700.) as i64);
        let jc = match align {
            Align::Center => "<w:jc w:val=\"center\"/>",
            Align::Right => "<w:jc w:val=\"right\"/>",
            _ => "",
        };
        let brk = if std::mem::take(&mut self.page_break) { "<w:pageBreakBefore/>" } else { "" };
        let _ = write!(
            self.o,
            "<w:p><w:pPr>{brk}<w:spacing w:before=\"120\" w:after=\"120\"/>{jc}</w:pPr><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Picture {n}\"/>{g}</wp:inline></w:drawing></w:r></w:p>"
        );
    }
    /// A picture with a place of its own on the paper, behind the text.
    fn fixed(&mut self, data: &[u8], r: kurbo::Rect) {
        let g = self.graphic(data, r.width(), r.height());
        let n = self.drawings;
        let e = |v: f64| (v * 12700.) as i64;
        let _ = write!(
            self.o,
            "<w:r><w:drawing><wp:anchor distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{n}\" behindDoc=\"1\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx=\"{}\" cy=\"{}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/><wp:docPr id=\"{n}\" name=\"Picture {n}\"/><wp:cNvGraphicFramePr/>{g}</wp:anchor></w:drawing></w:r>",
            e(r.x0), e(r.y0), e(r.width()), e(r.height())
        );
    }
    fn blocks(&mut self, v: &[Block], width: f64) {
        let items = lists(v);
        for (j, (x, item)) in v.iter().zip(&items).enumerate() {
            match x {
                Block::Para(p) => self.para(p, item.as_ref(), false, ""),
                Block::Table(t) => {
                    if std::mem::take(&mut self.page_break) {
                        self.o += "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>";
                    }
                    self.table(t, width);
                    // Two tables without anything between them would grow together.
                    if !matches!(v.get(j + 1), Some(Block::Para(_))) {
                        self.o += "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"120\" w:lineRule=\"exact\"/></w:pPr></w:p>";
                    }
                }
                Block::Picture { data, w: pw, h, align } => self.picture(data, pw.unwrap_or(200.), h.unwrap_or(150.), *align, width),
                Block::Rule => self.o += "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"1\" w:color=\"999999\"/></w:pBdr><w:spacing w:before=\"60\" w:after=\"60\"/></w:pPr></w:p>",
                Block::Break => self.page_break = true,
            }
        }
    }
    /// Write a header or a footer as a file of its own. Answers the number it is known by.
    fn strip(&mut self, s: &Strip, width: f64, low: bool) -> usize {
        let (tag, kind) = if low { ("ftr", "footer") } else { ("hdr", "header") };
        let name = format!("{kind}{}.xml", self.strips.len() + 1);
        let before = (std::mem::take(&mut self.o), std::mem::take(&mut self.rels), std::mem::take(&mut self.links), std::mem::take(&mut self.list));
        let _ = write!(self.o, "{HEAD}<w:{tag} {SPACES}>");
        self.blocks(&s.blocks, width);
        if !s.fixed.is_empty() {
            self.o += "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"20\" w:lineRule=\"exact\"/></w:pPr>";
            s.fixed.iter().for_each(|f| self.fixed(&f.0, f.1));
            self.o += "</w:p>";
        } else if s.blocks.is_empty() {
            self.o += "<w:p/>";
        }
        let _ = write!(self.o, "</w:{tag}>");
        self.page_break = false;
        let rels = relations(&self.rels);
        let o = std::mem::take(&mut self.o);
        (self.o, self.rels, self.links, self.list) = before;
        self.strips.push((name.clone(), o, rels));
        self.rels.push((kind, name, false));
        self.rels.len()
    }
    /// What is said at the end of a section: its paper, and its headers and footers. `all` tells
    /// that any section has some, and `even` that left pages differ anywhere.
    fn sect(&mut self, s: &Section, all: bool, even: bool) -> String {
        let p = &s.paper;
        let width = p.w - p.margin[0] - p.margin[2];
        let mut refs = String::new();
        if all {
            // Without a word about it a section would take over those of the one before.
            let left = even.then(|| s.strips.even.as_ref().unwrap_or(&s.strips.all));
            for (kind, pair) in [("default", Some(&s.strips.all)), ("even", left), ("first", s.strips.first.as_ref())] {
                for (i, strip) in pair.into_iter().flatten().enumerate() {
                    let n = self.strip(strip, width, i == 1);
                    let _ = write!(refs, "<w:{}Reference w:type=\"{kind}\" r:id=\"rId{n}\"/>", ["header", "footer"][i]);
                }
            }
        }
        let gap = |i: usize| {
            let v = [Some(&s.strips.all), s.strips.even.as_ref(), s.strips.first.as_ref()];
            v.into_iter().flatten().map(|p| &p[i]).find(|s| !s.blocks.is_empty()).map_or(400, |s| tw(s.gap))
        };
        let turn = if p.w > p.h { " w:orient=\"landscape\"" } else { "" };
        let m = p.margin.map(tw);
        let start = s.strips.start.map(|n| format!("<w:pgNumType w:start=\"{n}\"/>")).unwrap_or_default();
        let title = if s.strips.first.is_some() { "<w:titlePg/>" } else { "" };
        format!(
            "<w:sectPr>{refs}<w:pgSz w:w=\"{}\" w:h=\"{}\"{turn}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/>{start}{title}</w:sectPr>",
            tw(p.w), tw(p.h), m[1], m[2], m[3], m[0], gap(0), gap(1)
        )
    }
}

/// The names that the parts of a Word file use.
const SPACES: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"";

fn relations(v: &[(&str, String, bool)]) -> String {
    let mut o = format!("{HEAD}<Relationships xmlns=\"{PACKAGE}/relationships\">");
    for (i, (kind, to, out)) in v.iter().enumerate() {
        let _ = write!(o, "<Relationship Id=\"rId{}\" Type=\"{OFFICE}/{kind}\" Target=\"{}\"{}/>", i + 1, esc(to), if *out { " TargetMode=\"External\"" } else { "" });
    }
    o + "</Relationships>"
}

pub fn word(b: &Book) -> Vec<u8> {
    let mut body = b.body();
    body.under = false;
    let mut w = Word { body: body.clone(), o: String::new(), rels: vec![], media: vec![], links: FxHashMap::default(), nums: vec![], list: FxHashMap::default(), page_break: false, strips: vec![], drawings: 0 };
    w.rels.push(("styles", "styles.xml".into(), false));
    w.rels.push(("numbering", "numbering.xml".into(), false));
    w.rels.push(("settings", "settings.xml".into(), false));
    let _ = write!(w.o, "{HEAD}<w:document {SPACES}><w:body>");
    let last = b.parts.len().saturating_sub(1);
    let (all, even) = (b.parts.iter().any(|s| !s.strips.is_empty()), b.parts.iter().any(|s| s.strips.even.is_some()));
    for (i, s) in b.parts.iter().enumerate() {
        w.list.clear();
        w.blocks(&s.blocks, s.paper.w - s.paper.margin[0] - s.paper.margin[2]);
        w.page_break = false;
        let sect = w.sect(s, all, even);
        if i < last {
            let _ = write!(w.o, "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"20\" w:lineRule=\"exact\"/>{sect}</w:pPr></w:p>");
        } else {
            w.o += &sect;
        }
    }
    w.o += "</w:body></w:document>";
    let rels = relations(&w.rels);

    // Styles, so that headings can be found and the look of the text changed in one place.
    let f = esc(&body.family);
    let half = (body.size * 2.).round() as i64;
    let mut st = format!(
        "{HEAD}<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\" w:eastAsia=\"{f}\"/><w:color w:val=\"{}\"/><w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>",
        hex(body.color)
    );
    for i in 1..=6u8 {
        let n = (w.heads(i).size * 2.) as i64;
        let _ = write!(st, "<w:style w:type=\"paragraph\" w:styleId=\"Heading{i}\"><w:name w:val=\"heading {i}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"9\"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val=\"{n}\"/><w:szCs w:val=\"{n}\"/></w:rPr></w:style>", i - 1);
    }
    st += "<w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:uiPriority w:val=\"34\"/><w:qFormat/></w:style><w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"80\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"80\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style><w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:basedOn w:val=\"TableNormal\"/><w:uiPriority w:val=\"39\"/></w:style></w:styles>";

    let mut num = format!("{HEAD}<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">");
    for (i, (sort, around, first)) in w.nums.iter().enumerate() {
        let (fmt, text) = match sort {
            Sort::Bullet => ("bullet", "•".to_string()),
            s => (
                match s {
                    Sort::Small => "lowerLetter",
                    Sort::Large => "upperLetter",
                    Sort::SmallRoman => "lowerRoman",
                    Sort::LargeRoman => "upperRoman",
                    _ => "decimal",
                },
                format!("{}%1{}", around.0, around.1),
            ),
        };
        let _ = write!(num, "<w:abstractNum w:abstractNumId=\"{i}\"><w:multiLevelType w:val=\"singleLevel\"/><w:lvl w:ilvl=\"0\"><w:start w:val=\"{first}\"/><w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"360\" w:hanging=\"360\"/></w:pPr></w:lvl></w:abstractNum>");
    }
    for i in 0..w.nums.len() {
        let _ = write!(num, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{i}\"/></w:num>", i + 1);
    }
    num += "</w:numbering>";

    let strips: String = w.strips.iter().map(|s| format!("<Override PartName=\"/word/{}\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{}+xml\"/>", s.0, &s.0[..6])).collect();
    let types = format!("{HEAD}<Types xmlns=\"{PACKAGE}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/><Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>{strips}<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/></Types>");
    let settings = format!("{HEAD}<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:defaultTabStop w:val=\"720\"/>{}<w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>", if even { "<w:evenAndOddHeaders/>" } else { "" });
    let core = core_props(b);
    let root = root_rels("word/document.xml");
    let media: Vec<(String, &[u8])> = w.media.iter().map(|m| (format!("word/media/{}", m.0), &m.1[..])).collect();
    let mut files: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", root.as_bytes()),
        ("docProps/core.xml", core.as_bytes()),
        ("word/document.xml", w.o.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/styles.xml", st.as_bytes()),
        ("word/numbering.xml", num.as_bytes()),
        ("word/settings.xml", settings.as_bytes()),
    ];
    files.extend(media.iter().map(|m| (m.0.as_str(), m.1)));
    let names: Vec<(String, String)> = w.strips.iter().map(|s| (format!("word/{}", s.0), format!("word/_rels/{}.rels", s.0))).collect();
    for (n, s) in names.iter().zip(&w.strips) {
        files.push((&n.0, s.1.as_bytes()));
        files.push((&n.1, s.2.as_bytes()));
    }
    crate::zipped::write(&files)
}
fn root_rels(main: &str) -> String {
    format!("{HEAD}<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{OFFICE}/officeDocument\" Target=\"{main}\"/><Relationship Id=\"rId2\" Type=\"{PACKAGE}/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>")
}
fn core_props(b: &Book) -> String {
    let (y, m, d, h, mi, s) = crate::civil(crate::unix_time());
    format!("{HEAD}<cp:coreProperties xmlns:cp=\"{PACKAGE}/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator><dcterms:created xsi:type=\"dcterms:W3CDTF\">{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z</dcterms:created></cp:coreProperties>", esc(&b.title), esc(&b.author))
}

// ---- Workbook ----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sheets {
    /// Every table on a sheet of its own.
    Tables,
    /// All tables under each other on one sheet.
    One,
    /// Everything, the plain text too, on one sheet.
    All,
}

#[derive(Default)]
struct Styles {
    formats: Vec<String>,
    /// Number format, bold, line around, fill, at the right, wrapped.
    all: Vec<(usize, bool, bool, Option<[u8; 3]>)>,
    fills: Vec<[u8; 3]>,
}
impl Styles {
    fn get(&mut self, format: Option<String>, bold: bool, line: bool, fill: Option<[u8; 3]>) -> usize {
        let f = match format {
            None => 0,
            Some(f) => match self.formats.iter().position(|x| *x == f) {
                Some(i) => 164 + i,
                None => {
                    self.formats.push(f);
                    163 + self.formats.len()
                }
            },
        };
        if let Some(c) = fill
            && !self.fills.contains(&c)
        {
            self.fills.push(c);
        }
        let k = (f, bold, line, fill);
        match self.all.iter().position(|x| *x == k) {
            Some(i) => i + 1,
            None => {
                self.all.push(k);
                self.all.len()
            }
        }
    }
    fn xml(&self) -> String {
        let mut o = format!("{HEAD}<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">");
        if !self.formats.is_empty() {
            let _ = write!(o, "<numFmts count=\"{}\">", self.formats.len());
            for (i, f) in self.formats.iter().enumerate() {
                let _ = write!(o, "<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", 164 + i, esc(f));
            }
            o += "</numFmts>";
        }
        o += "<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>";
        let _ = write!(o, "<fills count=\"{}\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>", self.fills.len() + 2);
        for f in &self.fills {
            let _ = write!(o, "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{:02X}{:02X}{:02X}\"/><bgColor indexed=\"64\"/></patternFill></fill>", f[0], f[1], f[2]);
        }
        o += "</fills><borders count=\"2\"><border><left/><right/><top/><bottom/><diagonal/></border><border>";
        for s in ["left", "right", "top", "bottom"] {
            let _ = write!(o, "<{s} style=\"thin\"><color rgb=\"FFBFBFBF\"/></{s}>");
        }
        o += "<diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>";
        let _ = write!(o, "<cellXfs count=\"{}\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>", self.all.len() + 1);
        for (f, bold, line, fill) in &self.all {
            let fill = fill.and_then(|c| self.fills.iter().position(|x| *x == c)).map_or(0, |i| i + 2);
            let _ = write!(o, "<xf numFmtId=\"{f}\" fontId=\"{}\" fillId=\"{fill}\" borderId=\"{}\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\"><alignment vertical=\"top\" wrapText=\"1\"/></xf>", *bold as u8, *line as u8);
        }
        o += "</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>";
        o
    }
}

/// `A`, `B` … `AA`.
fn column(mut i: usize) -> String {
    let mut o = vec![];
    loop {
        o.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    o.reverse();
    String::from_utf8(o).unwrap_or_default()
}

struct Sheet {
    name: String,
    rows: String,
    at: usize,
    merged: Vec<String>,
    widths: Vec<f64>,
    freeze: usize,
    rtl: Option<bool>,
}

pub fn workbook(b: &Book, how: Sheets) -> Vec<u8> {
    let mut st = Styles::default();
    let mut words: Vec<String> = vec![];
    let mut known: FxHashMap<String, usize> = FxHashMap::default();
    let mut sheets: Vec<Sheet> = vec![];
    let mut name = String::new();
    let mut tables = 0;
    for x in b.blocks() {
        match x {
            Block::Para(p) => {
                if p.head > 0 || p.text().chars().count() < 60 {
                    name = p.text();
                }
                if how == Sheets::All {
                    let s = sheet(&mut sheets, "Text", false);
                    let t = Table { rows: vec![vec![Cell { paras: vec![p.clone()], span: 1, back: None }]], line: None, ..Table::default() };
                    put(s, &t, &mut st, &mut words, &mut known, false);
                }
            }
            Block::Table(t) => {
                tables += 1;
                let n = clean_sheet(&name);
                let title = if n.is_empty() { format!("Table {tables}") } else { n };
                let s = sheet(&mut sheets, if how == Sheets::Tables { &title } else { "Tables" }, how == Sheets::Tables);
                if s.at > 0 && how == Sheets::One {
                    s.at += 1;
                }
                s.rtl.get_or_insert(t.rtl == Some(true));
                if how == Sheets::Tables {
                    s.freeze = t.head;
                }
                put(s, t, &mut st, &mut words, &mut known, true);
                name.clear();
            }
            _ => {}
        }
    }
    if sheets.is_empty() {
        sheet(&mut sheets, "Sheet 1", true);
    }
    // Names must differ.
    for i in 0..sheets.len() {
        let mut k = 2;
        let base: String = sheets[i].name.chars().take(26).collect();
        while sheets[..i].iter().any(|s| s.name.to_lowercase() == sheets[i].name.to_lowercase()) {
            sheets[i].name = format!("{base} {k}");
            k += 1;
        }
    }
    let mut wb = format!("{HEAD}<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"{OFFICE}\"><sheets>");
    let mut rels = format!("{HEAD}<Relationships xmlns=\"{PACKAGE}/relationships\">");
    let mut types = format!("{HEAD}<Types xmlns=\"{PACKAGE}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/><Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>");
    let mut files: Vec<(String, String)> = vec![];
    for (i, s) in sheets.iter().enumerate() {
        let n = i + 1;
        let _ = write!(wb, "<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>", esc(&s.name));
        let _ = write!(rels, "<Relationship Id=\"rId{n}\" Type=\"{OFFICE}/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>");
        let _ = write!(types, "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>");
        let mut o = format!("{HEAD}<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"{}>", if s.rtl.unwrap_or_else(|| b.is_rtl()) { " rightToLeft=\"1\"" } else { "" });
        if s.freeze > 0 {
            let _ = write!(o, "<pane ySplit=\"{0}\" topLeftCell=\"A{1}\" activePane=\"bottomLeft\" state=\"frozen\"/>", s.freeze, s.freeze + 1);
        }
        o += "</sheetView></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>";
        if !s.widths.is_empty() {
            o += "<cols>";
            for (j, w) in s.widths.iter().enumerate() {
                let _ = write!(o, "<col min=\"{0}\" max=\"{0}\" width=\"{1:.1}\" customWidth=\"1\"/>", j + 1, w.clamp(6., 70.));
            }
            o += "</cols>";
        }
        let _ = write!(o, "<sheetData>{}</sheetData>", s.rows);
        if !s.merged.is_empty() {
            let _ = write!(o, "<mergeCells count=\"{}\">", s.merged.len());
            for m in &s.merged {
                let _ = write!(o, "<mergeCell ref=\"{m}\"/>");
            }
            o += "</mergeCells>";
        }
        o += "</worksheet>";
        files.push((format!("xl/worksheets/sheet{n}.xml"), o));
    }
    wb += "</sheets></workbook>";
    let n = sheets.len();
    let _ = write!(rels, "<Relationship Id=\"rId{}\" Type=\"{OFFICE}/styles\" Target=\"styles.xml\"/><Relationship Id=\"rId{}\" Type=\"{OFFICE}/sharedStrings\" Target=\"sharedStrings.xml\"/></Relationships>", n + 1, n + 2);
    types += "</Types>";
    let mut ss = format!("{HEAD}<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" uniqueCount=\"{}\">", words.len());
    for w in &words {
        let _ = write!(ss, "<si><t xml:space=\"preserve\">{}</t></si>", esc(w));
    }
    ss += "</sst>";
    let (root, core, styles) = (root_rels("xl/workbook.xml"), core_props(b), st.xml());
    let mut out: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", root.as_bytes()),
        ("docProps/core.xml", core.as_bytes()),
        ("xl/workbook.xml", wb.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/sharedStrings.xml", ss.as_bytes()),
    ];
    out.extend(files.iter().map(|f| (f.0.as_str(), f.1.as_bytes())));
    crate::zipped::write(&out)
}

/// The sheet to write on: a new one, or the last.
fn sheet<'a>(v: &'a mut Vec<Sheet>, name: &str, new: bool) -> &'a mut Sheet {
    if new || v.is_empty() {
        v.push(Sheet { name: name.into(), rows: String::new(), at: 0, merged: vec![], widths: vec![], freeze: 0, rtl: None });
    }
    let i = v.len() - 1;
    &mut v[i]
}
/// Names of sheets have few letters, and some signs are not allowed.
fn clean_sheet(n: &str) -> String {
    let t: String = n.chars().map(|c| if "[]:*?/\\'".contains(c) || c.is_control() { ' ' } else { c }).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(31).collect::<String>().trim().to_string()
}

fn put(s: &mut Sheet, t: &Table, st: &mut Styles, words: &mut Vec<String>, known: &mut FxHashMap<String, usize>, wide: bool) {
    for (i, r) in t.rows.iter().enumerate() {
        s.at += 1;
        let n = s.at;
        let _ = write!(s.rows, "<row r=\"{n}\">");
        let mut j = 0;
        for c in r {
            let v = cell_text(c, "\n");
            let at = format!("{}{n}", column(j));
            let bold = i < t.head || c.paras.iter().any(|p| p.head > 0) || !v.is_empty() && c.paras.iter().flat_map(|p| &p.spans).all(|s| s.look.bold);
            let fill = if i < t.head { Some([0xe9, 0xee, 0xf4]) } else { None };
            let line = t.line.is_some();
            match number(&v).filter(|_| i >= t.head) {
                Some(k) => {
                    let (value, format) = match k {
                        Number::Plain(x, d, set) => {
                            let zero = if d > 0 { format!(".{}", "0".repeat(d as usize)) } else { String::new() };
                            let base = if set { format!("#,##0{zero}") } else { format!("0{zero}") };
                            // The money's name stays beside the number.
                            let name: String = v.trim().chars().take_while(|c| !c.is_ascii_digit() && !"-(".contains(*c)).collect();
                            let base = if name.trim().is_empty() { base } else { format!("\"{}\"{base}", name.replace('"', "")) };
                            (x, if v.starts_with('(') { format!("{base};({base})") } else { base })
                        }
                        Number::Percent(x, d) => (x, if d > 0 { format!("0.{}%", "0".repeat(d as usize)) } else { "0%".into() }),
                        Number::Date(x) => (x, "dd/mm/yyyy".into()),
                    };
                    let k = st.get(Some(format), bold, line, fill);
                    let _ = write!(s.rows, "<c r=\"{at}\" s=\"{k}\"><v>{value}</v></c>");
                }
                None if v.is_empty() => {
                    if line || fill.is_some() {
                        let k = st.get(None, bold, line, fill);
                        let _ = write!(s.rows, "<c r=\"{at}\" s=\"{k}\"/>");
                    }
                }
                None => {
                    let k = st.get(None, bold, line, fill);
                    let w = *known.entry(v.clone()).or_insert_with(|| {
                        words.push(v.clone());
                        words.len() - 1
                    });
                    let _ = write!(s.rows, "<c r=\"{at}\" t=\"s\" s=\"{k}\"><v>{w}</v></c>");
                }
            }
            let span = c.span.max(1);
            if wide && span == 1 {
                if s.widths.len() <= j {
                    s.widths.resize(j + 1, 9.);
                }
                let w = v.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f64 * if bold { 1.15 } else { 1.05 } + 2.;
                s.widths[j] = s.widths[j].max(w.min(t.widths.get(j).map_or(60., |p| (p / 5.).max(12.)).max(12.)));
            }
            if span > 1 {
                s.merged.push(format!("{at}:{}{n}", column(j + span - 1)));
            }
            j += span;
        }
        s.rows += "</row>";
    }
}

/// Tables as plain values with commas between them.
pub fn csv(b: &Book) -> String {
    let one = |t: String| if t.contains([',', '"', '\n']) { format!("\"{}\"", t.replace('"', "\"\"")) } else { t };
    // The sign in front tells spreadsheets that letters may be of any script.
    let mut o = String::from("\u{feff}");
    for (n, t) in b.blocks().filter_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).enumerate() {
        if n > 0 {
            o += "\r\n";
        }
        for r in &t.rows {
            let mut v = vec![];
            for c in r {
                v.push(one(cell_text(c, "\n")));
                v.extend((1..c.span.max(1)).map(|_| String::new()));
            }
            o += &v.join(",");
            o += "\r\n";
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{Paper, Strips, Tab};
    use std::sync::Arc;

    fn book() -> Book {
        let l = Look::default();
        let p = |t: &str| Para { after: 0., ..Para::plain(t, &l) };
        let item = |m: &str, t: &str, left: f64| Block::Para(Para { mark: Some(Span::new(m, &l)), left, ..p(t) });
        let row = |v: &[&str]| v.iter().map(|t| Cell { paras: vec![p(t)], span: 1, back: None }).collect::<Vec<_>>();
        let t = Table { rows: vec![row(&["Item", "Price", "Share"]), row(&["Paper & ink", "1,234.50", "12%"]), row(&["Total", "(20)", "100%"])], head: 1, widths: vec![120., 80., 80.], ..Table::default() };
        let bold = Look { bold: true, ..l.clone() };
        let v = vec![
            Block::Para(Para { head: 1, ..Para::plain("Report <1>", &Look { size: 20., bold: true, ..l.clone() }) }),
            Block::Para(Para { spans: vec![Span::new("Some ", &l), Span::new("strong", &bold), Span::new(" words.", &l)], ..Para::default() }),
            item("•", "One", 18.),
            item("a)", "Inner first", 36.),
            item("b)", "Inner second", 36.),
            item("•", "Two", 18.),
            item("3.", "Third", 18.),
            item("4.", "Fourth", 18.),
            Block::Table(t),
            Block::Para(Para { rtl: Some(true), ..p("مرحبا بالعالم") }),
        ];
        Book { title: "T".into(), author: "A".into(), parts: vec![Section { blocks: v, ..Section::default() }] }
    }

    #[test]
    fn lists_are_understood() {
        let b = book();
        let v: Vec<Option<(usize, usize, Sort, usize)>> = lists(&b.parts[0].blocks).into_iter().map(|i| i.map(|i| (i.list, i.depth, i.sort, i.value))).collect();
        assert_eq!(v[2], Some((1, 0, Sort::Bullet, 1)));
        assert_eq!(v[3], Some((2, 1, Sort::Small, 1)));
        assert_eq!(v[4], Some((2, 1, Sort::Small, 2)));
        assert_eq!(v[5].map(|x| x.0), Some(1));
        assert_eq!(v[6], Some((3, 0, Sort::Number, 3)));
        assert_eq!(v[7], Some((3, 0, Sort::Number, 4)));
        assert_eq!(read_mark("(iv)"), vec![(Sort::SmallRoman, 4, ("(", ")"))]);
    }

    #[test]
    fn word_there_and_back() {
        let mut b = book();
        // Tabs, a header with a picture, a footer with numbers, and left pages that differ.
        let l = Look::default();
        let small = Look { size: 9., ..l.clone() };
        let line = |t: String| Block::Para(Para { tabs: vec![Tab { at: 470., align: Align::Right, fill: Some('.') }], after: 0., before: 0., left: -4., ..Para::plain(t, &small) });
        let logo = Arc::new(crate::images::to_png(&crate::images::Pixels { w: 4, h: 2, n: 3, data: vec![90; 24] }));
        let strip = |t: String| Strip { blocks: vec![line(t)], gap: 30., fixed: vec![] };
        let foot = strip(format!("Rain\tPage {PAGE} of {PAGES}"));
        b.parts[0].strips = Strips {
            all: [Strip { fixed: vec![(logo, kurbo::Rect::new(400., 20., 440., 40.))], ..strip("The book".into()) }, foot.clone()],
            even: Some([strip("The author & co".into()), strip(format!("{ROMAN}"))]),
            first: Some([Strip::default(), foot]),
            start: Some(3),
        };
        let f = word(&b);
        let files = crate::zipped::read(&f).unwrap();
        for (n, b) in &files {
            if n.ends_with(".xml") || n.ends_with(".rels") {
                roxmltree::Document::parse(std::str::from_utf8(b).unwrap()).unwrap_or_else(|e| panic!("{n}: {e}"));
            }
        }
        let v = crate::create::word(&f, &Paper::default()).unwrap();
        assert_eq!(v.len(), 1);
        let (s, o) = (&v[0].strips, &b.parts[0].strips);
        assert_eq!((s.start, s.all[0].gap, s.all[0].fixed.len()), (Some(3), 30., 1));
        assert!((s.all[0].fixed[0].1.x0 - 400.).abs() < 0.1 && (s.all[0].fixed[0].1.y1 - 40.).abs() < 0.1, "{:?}", s.all[0].fixed[0].1);
        let first = |s: &Strip| s.blocks.iter().find_map(|b| if let Block::Para(p) = b { Some((p.text(), p.tabs.clone(), p.left)) } else { None });
        for (a, b) in [(&s.all, &o.all), (s.even.as_ref().unwrap(), o.even.as_ref().unwrap()), (s.first.as_ref().unwrap(), o.first.as_ref().unwrap())] {
            assert_eq!([first(&a[0]), first(&a[1])], [first(&b[0]), first(&b[1])]);
        }
        let v = &v[0].blocks;
        let t: Vec<String> = v.iter().map(|b| match b {
            Block::Para(p) => p.text(),
            Block::Table(t) => t.rows.iter().map(|r| r.iter().map(|c| cell_text(c, " ")).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join("/"),
            _ => String::new(),
        }).collect();
        assert!(t.contains(&"Report <1>".to_string()), "{t:?}");
        assert!(t.contains(&"Item|Price|Share/Paper & ink|1,234.50|12%/Total|(20)|100%".to_string()), "{t:?}");
        assert!(t.contains(&"مرحبا بالعالم".to_string()));
    }

    #[test]
    fn workbook_has_numbers() {
        let f = workbook(&book(), Sheets::Tables);
        let files = crate::zipped::read(&f).unwrap();
        let get = |n: &str| String::from_utf8(files.iter().find(|f| f.0 == n).unwrap().1.clone()).unwrap();
        let s = get("xl/worksheets/sheet1.xml");
        assert!(s.contains("<v>1234.5</v>") && s.contains("<v>-20</v>") && s.contains("<v>0.12</v>"), "{s}");
        assert!(get("xl/sharedStrings.xml").contains("Paper &amp; ink"));
        for (n, b) in &files {
            roxmltree::Document::parse(std::str::from_utf8(b).unwrap()).unwrap_or_else(|e| panic!("{n}: {e}"));
        }
        assert_eq!((column(0), column(25), column(26), column(701), column(702)), ("A".into(), "Z".into(), "AA".into(), "ZZ".into(), "AAA".into()));
    }

    #[test]
    fn markdown_and_web() {
        let b = book();
        let (m, _) = markdown(&b, "");
        assert!(m.starts_with("# Report \\<1\\>\n\nSome **strong** words.\n\n- One\n   1. Inner first\n   2. Inner second\n- Two\n3. Third\n4. Fourth\n"), "{m}");
        assert!(m.contains("| Item | Price | Share |\n| --- | --- | --- |\n| Paper & ink | 1,234.50 | 12% |"), "{m}");
        let h = html(&b, "x");
        assert!(h.contains("<h1") && h.contains("Report &lt;1&gt;") && h.contains("<strong>strong</strong>") && h.contains("<ol type=\"a\">") && h.contains("<ol start=\"3\">"), "{h}");
        assert_eq!(h.matches("<li>").count(), h.matches("</li>").count());
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(text(&b).lines().next(), Some("Report <1>"));
        assert!(csv(&b).contains("Paper & ink,\"1,234.50\",12%"));
    }
}
