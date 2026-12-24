//! Documents made from pictures, text, web pages and Word files.

use crate::doc::Doc;
use crate::draw::Rgb;
use crate::flow::{self, Align, Block, Cell, Look, Paper, Para, Section, Span, Strip, Strips, Tab, Table};
use crate::images::{Pic, Pixels};
use crate::obj::*;
use kurbo::{Affine, Rect};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Finds a file that a page refers to, by its address.
pub type Find<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// Make a document from a file of another kind, told by its name and contents.
pub fn from_file(file: &str, data: &[u8]) -> Result<Doc, String> {
    from_file_with(file, data, &Paper::default(), &|_| None)
}

pub fn from_file_with(file: &str, data: &[u8], paper: &Paper, find: Find) -> Result<Doc, String> {
    let ext = file.rsplit('.').next().unwrap_or("").to_lowercase();
    let stem = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let stem = stem.rsplit_once('.').map_or(stem, |s| s.0);
    if data.is_empty() {
        return Err(format!("“{file}” is empty."));
    }
    let picture = data.starts_with(&[0xff, 0xd8]) || data.starts_with(b"\x89PNG") || data.starts_with(b"GIF8") || data.starts_with(b"BM") && ext == "bmp"
        || data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") || data.starts_with(b"II*\0") || data.starts_with(b"MM\0*");
    if picture {
        return from_pictures(&[data]);
    }
    let mut d = Doc::blank();
    let blocks = match ext.as_str() {
        "docx" => {
            flow::put_sections(&mut d, &word(data, paper)?);
            return Ok(titled(d, stem));
        }
        "md" | "markdown" => markdown(&decode_words(data), find),
        "html" | "htm" | "xhtml" => html(&decode_words(data), find),
        "csv" | "tsv" => sheet(&decode_words(data), if ext == "tsv" { '\t' } else { ',' }),
        _ => {
            // Anything that reads like text.
            let head = &data[..data.len().min(4000)];
            let wide = data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]);
            if !wide && head.iter().filter(|b| **b < 9 || (14..32).contains(*b) && **b != 27).count() > head.len() / 100 {
                return Err(format!("“{file}” is not a kind of file Papermoth can open."));
            }
            plain(&decode_words(data))
        }
    };
    flow::put(&mut d, &blocks, paper);
    Ok(titled(d, stem))
}
fn titled(mut d: Doc, name: &str) -> Doc {
    let mut i = d.info();
    i.title = name.to_string();
    d.set_info(&i);
    d
}

/// Words of a text file, whatever way they are stored.
pub fn decode_words(b: &[u8]) -> String {
    let t = if b.starts_with(&[0xff, 0xfe]) {
        String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else if b.starts_with(&[0xfe, 0xff]) {
        String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
        match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            Err(_) => b.iter().map(|&c| win(c)).collect(),
        }
    };
    t.replace("\r\n", "\n").replace('\r', "\n")
}
/// The old Windows letters.
fn win(c: u8) -> char {
    const T: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—',
        '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    if (0x80..0xa0).contains(&c) { T[c as usize - 0x80] } else { c as char }
}

// ---- Pictures ----------------------------------------------------------------------------

/// One page for each picture, as large as the picture is.
pub fn from_pictures(v: &[&[u8]]) -> Result<Doc, String> {
    let mut d = Doc::blank();
    for b in v {
        add_pages(&mut d, b, None)?;
    }
    Ok(d)
}

/// Add a page for each picture of a file. With a paper size, pictures are fitted into it.
pub fn add_pages(d: &mut Doc, b: &[u8], paper: Option<(f64, f64)>) -> Result<Vec<Id>, String> {
    let pics = if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") { d.add_tiff(b)? } else { vec![d.add_picture(b)?] };
    Ok(pics.iter().map(|p| picture_page(d, p, paper)).collect())
}

pub fn picture_page(d: &mut Doc, p: &Pic, paper: Option<(f64, f64)>) -> Id {
    let (mut w, mut h) = p.points();
    // The largest page the format allows, and one that can still be seen.
    let k = (14400. / w.max(h)).min(1.).max(18. / w.min(h).max(0.01));
    (w, h) = (w * k, h * k);
    let (pw, ph, m) = match paper {
        None => (w, h, Affine::scale_non_uniform(w, h)),
        Some((a, b)) => {
            let (a, b) = if (w > h) == (a > b) { (a, b) } else { (b, a) };
            let k = (a / w).min(b / h);
            (a, b, Affine::translate(((a - w * k) / 2., (b - h * k) / 2.)) * Affine::scale_non_uniform(w * k, h * k))
        }
    };
    let page = d.insert_blank(usize::MAX, pw, ph);
    d.add_resource(page, "XObject", &Name::from("Im0"), p.id);
    let mut c = b"q\n".to_vec();
    crate::fonts::ins(&mut c, &(m * p.m).as_coeffs(), "cm");
    c.extend(b"/Im0 Do\nQ");
    d.set_page_content(page, &c);
    page
}

/// A page with one picture of these pixels (red, green, blue, opacity), at half a point each.
pub fn from_pixels(w: u32, h: u32, rgba: &[u8]) -> Result<Doc, String> {
    if w == 0 || h == 0 || rgba.len() < w as usize * h as usize * 4 {
        return Err("The picture is empty.".into());
    }
    let mut d = Doc::blank();
    let id = d.add_pixels(&Pixels { w, h, n: 4, data: rgba[..w as usize * h as usize * 4].to_vec() });
    picture_page(&mut d, &Pic { id, w, h, dpi: Some(144.), m: Affine::IDENTITY }, None);
    Ok(d)
}

// ---- Plain text and tables of values -----------------------------------------------------

const MONO: &str = "Courier";

fn plain(t: &str) -> Vec<Block> {
    let mut lines: Vec<String> = t
        .split('\n')
        .map(|l| {
            // Tabs go to every fourth column.
            let mut o = String::new();
            let mut n = 0;
            for c in l.trim_end().chars() {
                match c {
                    '\t' => {
                        let k = 4 - n % 4;
                        o.extend(std::iter::repeat_n(' ', k));
                        n += k;
                    }
                    '\u{c}' => o.push(c),
                    c if c.is_control() => {}
                    c => {
                        o.push(c);
                        n += 1;
                    }
                }
            }
            o
        })
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    // Letters and stories have long lines; lists and programs have short ones with gaps.
    let full: Vec<usize> = lines.iter().map(|l| l.chars().count()).filter(|n| *n > 0).collect();
    let long = full.iter().filter(|n| **n > 110).count() * 5 > full.len();
    let look = if long { Look::default() } else { Look { family: MONO.into(), size: 9.5, ..Look::default() } };
    let mut out = vec![];
    for l in lines {
        for (i, p) in l.split('\u{c}').enumerate() {
            if i > 0 {
                out.push(Block::Break);
            }
            // Blanks at the start must not be lost.
            let body = p.trim_start();
            let gap = p.len() - body.len();
            let left = if long { 0. } else { gap as f64 * look.size * 0.6 };
            out.push(Block::Para(Para { after: if long { 5. } else { 0. }, left: left.min(300.), lead: if long { 1.4 } else { 1.25 }, ..Para::plain(body, &look) }));
        }
    }
    out
}

/// Take values apart that are separated by commas (or whatever the file uses).
pub fn read_values(t: &str, sep: char) -> Vec<Vec<String>> {
    let first = t.lines().next().unwrap_or("");
    let sep = if sep == ',' && first.matches(';').count() > first.matches(',').count() { ';' } else { sep };
    let mut rows = vec![];
    let mut row = vec![];
    let mut cell = String::new();
    let mut quoted = false;
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                cell.push('"');
                it.next();
            }
            '"' if quoted || cell.is_empty() => quoted ^= true,
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    rows
}

fn sheet(t: &str, sep: char) -> Vec<Block> {
    let rows = read_values(t, sep);
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
    let size = if cols > 9 { 7. } else if cols > 6 { 8. } else { 9.5 };
    let l = Look { size, ..Look::default() };
    let number = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || ".,-+% ".contains(c));
    let rows = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            (0..cols)
                .map(|c| {
                    let s = r.get(c).map_or("", |s| s.trim());
                    let k = Look { bold: i == 0, ..l.clone() };
                    let p = Para { align: if i > 0 && number(s) { Align::Right } else { Align::Left }, after: 0., lead: 1.25, ..Para::plain(s, &k) };
                    Cell { paras: vec![p], span: 1, back: (i == 0).then_some([0.93; 3]) }
                })
                .collect()
        })
        .collect();
    vec![Block::Table(Table { rows, head: 1, pad: 3., ..Default::default() })]
}

// ---- Markdown ----------------------------------------------------------------------------

const HEAD: [f64; 6] = [22., 17., 14., 12., 11., 10.];
const LINK: Rgb = [0.05, 0.3, 0.7];

fn heading(level: usize, spans: Vec<Span>) -> Para {
    Para { spans, before: if level == 1 { 14. } else { 12. }, after: 6., lead: 1.2, keep: true, head: level as u8, ..Default::default() }
}
/// The name a heading can be linked by.
fn slug(t: &str) -> String {
    t.to_lowercase().chars().filter_map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { Some(c) } else if c == ' ' { Some('-') } else { None }).collect()
}

/// Bold, italic, code and links within a line.
fn inline(t: &str, base: &Look, out: &mut Vec<Span>) {
    let c: Vec<char> = t.chars().collect();
    let mut look = base.clone();
    let mut buf = String::new();
    let mut i = 0;
    let flush = |buf: &mut String, look: &Look, out: &mut Vec<Span>| {
        if !buf.is_empty() {
            out.push(Span::new(std::mem::take(buf), look));
        }
    };
    let find = |from: usize, what: &str| -> Option<usize> {
        let w: Vec<char> = what.chars().collect();
        (from..c.len().saturating_sub(w.len() - 1)).find(|k| c[*k..].starts_with(&w))
    };
    while i < c.len() {
        let at = |s: &str| c[i..].iter().take(s.len()).collect::<String>() == s;
        let near = |k: usize| c.get(k).is_some_and(|c| !c.is_whitespace());
        match c[i] {
            '\\' if c.get(i + 1).is_some_and(|c| c.is_ascii_punctuation()) => {
                buf.push(c[i + 1]);
                i += 2;
            }
            '`' => {
                let n = c[i..].iter().take_while(|c| **c == '`').count();
                if let Some(e) = find(i + n, &"`".repeat(n)) {
                    flush(&mut buf, &look, out);
                    let code: String = c[i + n..e].iter().collect();
                    out.push(Span::new(code.trim(), &Look { family: MONO.into(), size: look.size * 0.95, back: Some([0.94; 3]), ..look.clone() }));
                    i = e + n;
                } else {
                    buf.extend(std::iter::repeat_n('`', n));
                    i += n;
                }
            }
            // Lines to write on, and signs that stand alone, are no emphasis.
            m @ ('*' | '_')
                if {
                    let n = c[i..].iter().take_while(|x| **x == m).count();
                    n > 3 || !near(i + n) && (i == 0 || c[i - 1].is_whitespace())
                } =>
            {
                let n = c[i..].iter().take_while(|x| **x == m).count();
                buf.extend(std::iter::repeat_n(m, n));
                i += n;
            }
            '*' | '_' if at("**") || at("__") => {
                let m = if c[i] == '*' { "**" } else { "__" };
                if look.bold != base.bold || near(i + 2) && find(i + 2, m).is_some() {
                    flush(&mut buf, &look, out);
                    look.bold ^= true;
                } else {
                    buf.push_str(m);
                }
                i += 2;
            }
            '*' | '_' => {
                let inside = c[i] == '_' && i > 0 && c[i - 1].is_alphanumeric() && c.get(i + 1).is_some_and(|c| c.is_alphanumeric());
                if !inside && (look.italic != base.italic || near(i + 1) && find(i + 1, &c[i].to_string()).is_some()) {
                    flush(&mut buf, &look, out);
                    look.italic ^= true;
                } else {
                    buf.push(c[i]);
                }
                i += 1;
            }
            '~' if at("~~") => {
                flush(&mut buf, &look, out);
                look.strike ^= true;
                i += 2;
            }
            '[' => {
                // [words](address)
                let mut depth = 0;
                let e = (i..c.len()).find(|k| {
                    depth += match c[*k] {
                        '[' => 1,
                        ']' => -1,
                        _ => 0,
                    };
                    depth == 0
                });
                if let Some(e) = e.filter(|e| c.get(e + 1) == Some(&'('))
                    && let Some(f) = find(e + 2, ")")
                {
                    flush(&mut buf, &look, out);
                    let words: String = c[i + 1..e].iter().collect();
                    let to: String = c[e + 2..f].iter().collect();
                    let to = to.split_whitespace().next().unwrap_or("").to_string();
                    inline(&words, &Look { color: LINK, under: true, link: Some(to), ..look.clone() }, out);
                    i = f + 1;
                } else {
                    buf.push('[');
                    i += 1;
                }
            }
            '<' if at("<http") || at("<mailto") => {
                if let Some(e) = find(i, ">") {
                    flush(&mut buf, &look, out);
                    let u: String = c[i + 1..e].iter().collect();
                    out.push(Span::new(u.clone(), &Look { color: LINK, under: true, link: Some(u), ..look.clone() }));
                    i = e + 1;
                } else {
                    buf.push('<');
                    i += 1;
                }
            }
            'h' if (at("https://") || at("http://")) && (i == 0 || !c[i - 1].is_alphanumeric()) => {
                flush(&mut buf, &look, out);
                let e = (i..c.len()).find(|k| c[*k].is_whitespace() || "<>\"".contains(c[*k])).unwrap_or(c.len());
                let mut u: String = c[i..e].iter().collect();
                while u.ends_with(['.', ',', ';', ':', ')', '!', '?']) {
                    u.pop();
                }
                i += u.chars().count();
                out.push(Span::new(u.clone(), &Look { color: LINK, under: true, link: Some(u), ..look.clone() }));
            }
            x => {
                buf.push(x);
                i += 1;
            }
        }
    }
    flush(&mut buf, &look, out);
}

pub fn markdown(t: &str, find: Find) -> Vec<Block> {
    let base = Look::default();
    let lines: Vec<&str> = t.lines().collect();
    let mut out = vec![];
    let mut i = 0;
    // Notes for programs at the very top are not part of the text.
    if lines.first() == Some(&"---")
        && let Some(e) = lines.iter().skip(1).position(|l| *l == "---")
    {
        i = e + 2;
    }
    let bullet = |l: &str| -> Option<(usize, String, usize)> {
        let gap = l.len() - l.trim_start().len();
        let b = l.trim_start();
        let n = b.chars().take_while(|c| c.is_ascii_digit()).count();
        if n > 0 && n < 10 && (b[n..].starts_with(". ") || b[n..].starts_with(") ")) {
            return Some((gap, format!("{}.", &b[..n]), gap + n + 2));
        }
        if b.starts_with("- ") || b.starts_with("* ") || b.starts_with("+ ") {
            return Some((gap, "•".into(), gap + 2));
        }
        None
    };
    let cells = |l: &str| -> Vec<String> {
        let l = l.trim().trim_start_matches('|');
        let l = l.strip_suffix('|').unwrap_or(l);
        l.replace("\\|", "\u{1}").split('|').map(|c| c.trim().replace('\u{1}', "|")).collect()
    };
    while i < lines.len() {
        let l = lines[i];
        let b = l.trim();
        if b.is_empty() {
            i += 1;
            continue;
        }
        if b.starts_with("```") || b.starts_with("~~~") {
            let m = &b[..3];
            let mut code = vec![];
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with(m) {
                code.push(lines[i].replace('\t', "    ").trim_end().to_string());
                i += 1;
            }
            i += 1;
            let look = Look { family: MONO.into(), size: 9., ..base.clone() };
            // Blanks in front of a line are kept by a kind that is never cut off.
            let text: Vec<String> = code.iter().map(|l| {
                let b = l.trim_start();
                "\u{a0}".repeat(l.len() - b.len()) + b
            }).collect();
            out.push(Block::Para(Para { back: Some([0.95; 3]), lead: 1.3, before: 2., after: 10., ..Para::plain(text.join("\n"), &look) }));
            continue;
        }
        let n = b.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&n) && b[n..].starts_with(' ') {
            let w = b[n..].trim().trim_end_matches('#').trim_end();
            let mut s = vec![];
            inline(w, &Look { size: HEAD[n - 1], bold: true, ..base.clone() }, &mut s);
            let mut p = heading(n, s);
            p.anchor = Some(slug(&p.text()));
            out.push(Block::Para(p));
            i += 1;
            continue;
        }
        if b.len() >= 3 && ["-", "*", "_"].iter().any(|c| b.replace(' ', "").chars().all(|x| c.starts_with(x))) {
            out.push(Block::Rule);
            i += 1;
            continue;
        }
        // A table: a line with bars, and below it one of dashes.
        if b.contains('|') && lines.get(i + 1).is_some_and(|n| n.contains('-') && n.trim().chars().all(|c| "|:- ".contains(c))) {
            let al: Vec<(Align, bool)> = cells(lines[i + 1])
                .iter()
                .map(|c| match (c.starts_with(':'), c.ends_with(':')) {
                    (true, true) => (Align::Center, true),
                    (false, true) => (Align::Right, true),
                    (named, _) => (Align::Left, named),
                })
                .collect();
            let mut rows = vec![];
            let mut k = i;
            while k < lines.len() && lines[k].contains('|') {
                if k != i + 1 {
                    let head = k == i;
                    let r = cells(lines[k]);
                    rows.push(
                        (0..al.len())
                            .map(|c| {
                                let mut s = vec![];
                                inline(r.get(c).map_or("", String::as_str), &Look { size: 10., bold: head, ..base.clone() }, &mut s);
                                Cell { paras: vec![Para { spans: s, align: al[c].0, sides: al[c].1, after: 0., ..Default::default() }], span: 1, back: head.then_some([0.93; 3]) }
                            })
                            .collect(),
                    );
                }
                k += 1;
            }
            out.push(Block::Table(Table { rows, head: 1, after: 12., ..Default::default() }));
            i = k;
            continue;
        }
        if b.starts_with("![")
            && let Some(p) = b.find("](")
            && b.ends_with(')')
        {
            let to = b[p + 2..b.len() - 1].split_whitespace().next().unwrap_or("");
            if let Some(d) = find(to) {
                out.push(Block::Picture { data: Arc::new(d), w: None, h: None, align: Align::Left });
            }
            i += 1;
            continue;
        }
        if b.starts_with('>') {
            let mut w = vec![];
            while i < lines.len() && lines[i].trim().starts_with('>') {
                w.push(lines[i].trim().trim_start_matches('>').trim());
                i += 1;
            }
            for p in w.join("\n").split("\n\n") {
                let mut s = vec![];
                inline(&p.replace('\n', " "), &Look { color: [0.3; 3], ..base.clone() }, &mut s);
                out.push(Block::Para(Para { spans: s, bar: Some([0.75; 3]), after: 8., ..Default::default() }));
            }
            continue;
        }
        if let Some((gap, mark, body)) = bullet(l) {
            let mut w = l.get(body..).unwrap_or("").trim().to_string();
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() && bullet(lines[i]).is_none() && !lines[i].trim_start().starts_with(['#', '`', '|', '>']) {
                w.push(' ');
                w += lines[i].trim();
                i += 1;
            }
            let deep = (gap / 2).min(6) as f64;
            let mut m = mark;
            if let Some(r) = w.strip_prefix("[ ] ") {
                (m, w) = ("☐".into(), r.into());
            } else if let Some(r) = w.strip_prefix("[x] ").or(w.strip_prefix("[X] ")) {
                (m, w) = ("☑".into(), r.into());
            }
            let mut s = vec![];
            inline(&w, &base, &mut s);
            out.push(Block::Para(Para { spans: s, left: 20. + deep * 18., after: 3., mark: Some(Span::new(m, &base)), ..Default::default() }));
            if lines.get(i).is_none_or(|l| l.trim().is_empty())
                && let Some(Block::Para(p)) = out.last_mut()
                && lines.get(i + 1).is_none_or(|l| bullet(l).is_none())
            {
                p.after = 8.;
            }
            continue;
        }
        // Lines up to an empty one make a paragraph.
        let mut w = String::new();
        while i < lines.len() && !lines[i].trim().is_empty() {
            let l = lines[i];
            let b = l.trim();
            if !w.is_empty() && (b.starts_with(['#', '>']) || b.starts_with("```") || bullet(l).is_some_and(|b| b.0 < 4)) {
                break;
            }
            // Underlined headings.
            if !w.is_empty() && b.len() > 1 && (b.chars().all(|c| c == '=') || b.chars().all(|c| c == '-')) {
                let n = if b.starts_with('=') { 1 } else { 2 };
                let mut s = vec![];
                inline(w.trim(), &Look { size: HEAD[n - 1], bold: true, ..base.clone() }, &mut s);
                let mut p = heading(n, s);
                p.anchor = Some(slug(&p.text()));
                out.push(Block::Para(p));
                w.clear();
                i += 1;
                break;
            }
            w += b;
            w.push(if l.ends_with("  ") || l.ends_with('\\') { '\n' } else { ' ' });
            i += 1;
        }
        if !w.trim().is_empty() {
            let mut s = vec![];
            inline(w.trim_end(), &base, &mut s);
            out.push(Block::Para(Para { spans: s, after: 8., ..Default::default() }));
        }
    }
    out
}

// ---- Web pages ---------------------------------------------------------------------------

/// Named signs such as `&nbsp;`.
pub fn unescape(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find('&') {
        o.push_str(&rest[..i]);
        rest = &rest[i..];
        let e = rest.char_indices().take(12).find(|c| c.1 == ';').map(|c| c.0);
        let c = e.and_then(|e| {
            let n = &rest[1..e];
            let c = match n {
                "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => '\u{a0}', "ndash" => '–', "mdash" => '—',
                "hellip" => '…', "lsquo" => '‘', "rsquo" => '’', "ldquo" => '“', "rdquo" => '”', "bull" => '•', "middot" => '·', "copy" => '©',
                "reg" => '®', "trade" => '™', "euro" => '€', "pound" => '£', "yen" => '¥', "cent" => '¢', "sect" => '§', "para" => '¶',
                "deg" => '°', "plusmn" => '±', "times" => '×', "divide" => '÷', "frac12" => '½', "frac14" => '¼', "laquo" => '«', "raquo" => '»',
                "larr" => '←', "rarr" => '→', "uarr" => '↑', "darr" => '↓', "eacute" => 'é', "egrave" => 'è', "agrave" => 'à', "ccedil" => 'ç',
                "uuml" => 'ü', "ouml" => 'ö', "auml" => 'ä', "szlig" => 'ß', "ntilde" => 'ñ', "shy" => '\u{ad}', "ensp" => ' ', "emsp" => ' ', "thinsp" => ' ',
                _ => {
                    let n = n.strip_prefix('#')?;
                    let v = match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(v)?
                }
            };
            Some((c, e + 1))
        });
        match c {
            Some((c, n)) => {
                o.push(c);
                rest = &rest[n..];
            }
            None => {
                o.push('&');
                rest = &rest[1..];
            }
        }
    }
    o.push_str(rest);
    o
}

type Css = Vec<(String, String)>;

fn css_pairs(t: &str) -> Css {
    t.split(';').filter_map(|p| p.split_once(':')).map(|(a, b)| (a.trim().to_lowercase(), b.trim().replace("!important", "").trim().to_string())).collect()
}
/// Rules of a style sheet that name a tag, a class, or both.
fn css_rules(t: &str) -> Vec<(String, String, Css)> {
    let mut t = t.to_string();
    while let Some(a) = t.find("/*") {
        let e = t[a..].find("*/").map_or(t.len(), |e| a + e + 2);
        t.replace_range(a..e, "");
    }
    let mut out = vec![];
    for r in t.split('}') {
        let Some((s, b)) = r.split_once('{') else { continue };
        if s.contains('@') {
            continue;
        }
        let css = css_pairs(b);
        for s in s.split(',') {
            let s = s.trim().to_lowercase();
            if s.contains([' ', '>', ':', '#', '[', '+', '~']) {
                continue;
            }
            let (tag, class) = s.split_once('.').unwrap_or((&s, ""));
            out.push((tag.replace('*', ""), class.to_string(), css.clone()));
        }
    }
    out
}
pub fn css_color(t: &str) -> Option<Rgb> {
    let t = t.trim().to_lowercase();
    if let Some(h) = t.strip_prefix('#') {
        let v = u32::from_str_radix(h, 16).ok()?;
        return match h.len() {
            3 => Some([(v >> 8) as f32 / 15., (v >> 4 & 15) as f32 / 15., (v & 15) as f32 / 15.]),
            6 => Some([(v >> 16) as f32 / 255., (v >> 8 & 255) as f32 / 255., (v & 255) as f32 / 255.]),
            8 => Some([(v >> 24) as f32 / 255., (v >> 16 & 255) as f32 / 255., (v >> 8 & 255) as f32 / 255.]),
            _ => None,
        };
    }
    if let Some(b) = t.strip_prefix("rgb") {
        let b = b.trim_start_matches('a').trim_start_matches('(').trim_end_matches(')');
        let v: Vec<f32> = b.split([',', ' ', '/']).filter(|x| !x.is_empty()).filter_map(|x| x.trim_end_matches('%').parse().ok()).collect();
        if v.len() < 3 || v.get(3) == Some(&0.) {
            return None;
        }
        return Some([v[0] / 255., v[1] / 255., v[2] / 255.]);
    }
    Some(match t.as_str() {
        "black" => [0.; 3], "white" => [1.; 3], "red" => [1., 0., 0.], "green" => [0., 0.5, 0.], "blue" => [0., 0., 1.], "gray" | "grey" => [0.5; 3],
        "silver" => [0.75; 3], "lightgray" | "lightgrey" => [0.83; 3], "darkgray" | "darkgrey" => [0.66; 3], "yellow" => [1., 1., 0.],
        "orange" => [1., 0.65, 0.], "purple" => [0.5, 0., 0.5], "navy" => [0., 0., 0.5], "teal" => [0., 0.5, 0.5], "maroon" => [0.5, 0., 0.],
        "brown" => [0.65, 0.16, 0.16], "pink" => [1., 0.75, 0.8], "cyan" | "aqua" => [0., 1., 1.], "magenta" | "fuchsia" => [1., 0., 1.],
        "olive" => [0.5, 0.5, 0.], "lime" => [0., 1., 0.], "whitesmoke" => [0.96; 3], "darkblue" => [0., 0., 0.55], "darkred" => [0.55, 0., 0.],
        _ => return None,
    })
}
/// A length in points; `em` is what 1em and 100% mean.
fn css_len(t: &str, em: f64) -> Option<f64> {
    let t = t.trim().to_lowercase();
    let n = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(t.len());
    let v: f64 = t[..n].parse().ok()?;
    Some(match &t[n..] {
        "px" => v * 0.75,
        "pt" => v,
        "em" => v * em,
        "rem" => v * 12.,
        "%" => v / 100. * em,
        "in" => v * 72.,
        "cm" => v * 28.346,
        "mm" => v * 2.8346,
        "" if v == 0. => 0.,
        _ => return None,
    })
}

#[derive(Clone)]
struct Style {
    look: Look,
    align: Align,
    /// The alignment names a side of the page, and not the beginning or end of the lines.
    sides: bool,
    left: f64,
    pre: bool,
    back: Option<Rgb>,
    bar: Option<Rgb>,
    rtl: Option<bool>,
    hidden: bool,
}
#[derive(Clone)]
struct Open {
    tag: String,
    style: Style,
    before: f64,
    after: f64,
    /// Numbered lists count here; None for bullets.
    count: Option<usize>,
}

struct TableNow {
    t: Table,
    row: Vec<Cell>,
    cell: Option<Cell>,
    head: bool,
    back: Option<Rgb>,
}

struct Web<'a> {
    out: Vec<Block>,
    stack: Vec<Open>,
    para: Option<Para>,
    tables: Vec<TableNow>,
    rules: Vec<(String, String, Css)>,
    find: Find<'a>,
    anchor: Option<String>,
    mark: Option<Span>,
    space: f64,
}

impl Web<'_> {
    fn now(&self) -> Style {
        self.stack.last().map(|o| o.style.clone()).unwrap_or_else(|| Style {
            look: Look::default(), align: Align::Left, sides: false, left: 0., pre: false, back: None, bar: None, rtl: None, hidden: false,
        })
    }
    fn end_para(&mut self) {
        let Some(mut p) = self.para.take() else { return };
        // No blanks at the end.
        while let Some(s) = p.spans.last_mut() {
            let n = s.text.trim_end_matches([' ', '\n']).len();
            s.text.truncate(n);
            if n > 0 {
                break;
            }
            p.spans.pop();
        }
        if p.spans.is_empty() && p.mark.is_none() {
            if p.anchor.is_some() {
                self.anchor = p.anchor;
            }
            return;
        }
        if p.spans.is_empty() {
            p.spans.push(Span::new(" ", &self.now().look));
        }
        match self.tables.last_mut().and_then(|t| t.cell.as_mut()) {
            Some(c) => c.paras.push(p),
            None => {
                p.before = self.space;
                self.space = 0.;
                self.out.push(Block::Para(p));
            }
        }
    }
    fn gap(&mut self, g: f64) {
        self.space = self.space.max(g);
    }
    fn para(&mut self) -> &mut Para {
        if self.para.is_none() {
            let s = self.now();
            let head = self.stack.iter().rev().find_map(|o| {
                let b = o.tag.as_bytes();
                (b.len() == 2 && b[0] == b'h' && (b'1'..=b'6').contains(&b[1])).then(|| b[1] - b'0')
            });
            self.para = Some(Para {
                align: s.align, sides: s.sides, left: s.left, after: 0., back: s.back, bar: s.bar, rtl: s.rtl, head: head.unwrap_or(0), keep: head.is_some(),
                lead: if head.is_some() { 1.2 } else { 1.35 }, anchor: self.anchor.take(), mark: self.mark.take(), ..Default::default()
            });
        }
        self.para.as_mut().expect("just made")
    }
    fn words(&mut self, t: &str) {
        let s = self.now();
        if s.hidden {
            return;
        }
        let t = unescape(t);
        if s.pre {
            let t = t.replace('\t', "    ").replace(' ', "\u{a0}");
            self.para().spans.push(Span::new(t, &s.look));
            return;
        }
        let mut o = String::new();
        let mut blank = match &self.para {
            None => true,
            Some(p) => p.spans.last().is_none_or(|s| s.text.ends_with([' ', '\n'])),
        };
        for c in t.chars() {
            if c.is_whitespace() && c != '\u{a0}' && c != '\u{202f}' {
                if !blank {
                    o.push(' ');
                }
                blank = true;
            } else {
                o.push(c);
                blank = false;
            }
        }
        if !o.is_empty() && (self.para.is_some() || !o.trim().is_empty()) {
            self.para().spans.push(Span::new(o, &s.look));
        }
    }
    fn apply(&self, css: &Css, o: &mut Open) {
        let s = &mut o.style;
        for (k, v) in css {
            let low = v.to_lowercase();
            match k.as_str() {
                "color" => {
                    if let Some(c) = css_color(v) {
                        s.look.color = c;
                    }
                }
                "font-size" => {
                    let up = self.now().look.size;
                    s.look.size = match low.as_str() {
                        "small" => 9.75,
                        "smaller" => up * 0.83,
                        "larger" => up * 1.2,
                        "large" => 13.5,
                        _ => css_len(v, up).unwrap_or(s.look.size),
                    }
                    .clamp(3., 200.);
                }
                "font" => {
                    // As in “bold 12.0px Helvetica”.
                    s.look.bold = low.contains("bold");
                    s.look.italic = low.contains("italic") || low.contains("oblique");
                    if let Some(i) = low.find(|c: char| c.is_ascii_digit()) {
                        let r = &v[i..];
                        let (z, f) = r.split_once(' ').unwrap_or((r, ""));
                        let z = z.split('/').next().unwrap_or("");
                        if let Some(z) = css_len(z, s.look.size) {
                            s.look.size = z.clamp(3., 200.);
                        }
                        if !f.trim().is_empty() {
                            family(&mut s.look, f);
                        }
                    }
                }
                "font-family" => family(&mut s.look, v),
                "font-weight" => s.look.bold = low == "bold" || low == "bolder" || low.parse::<f64>().is_ok_and(|w| w >= 600.),
                "font-style" => s.look.italic = low == "italic" || low == "oblique",
                "text-decoration" | "text-decoration-line" => {
                    s.look.under = low.contains("underline");
                    s.look.strike = low.contains("line-through");
                }
                "text-align" => {
                    (s.align, s.sides) = match low.as_str() {
                        "center" => (Align::Center, false),
                        "right" => (Align::Right, true),
                        "end" => (Align::Right, false),
                        "justify" => (Align::Justify, false),
                        "left" => (Align::Left, true),
                        _ => (Align::Left, false),
                    }
                }
                "direction" => s.rtl = Some(low == "rtl"),
                "background-color" | "background" => {
                    if let Some(c) = css_color(v).filter(|c| *c != [1.; 3]) {
                        if block(&o.tag) { s.back = Some(c) } else { s.look.back = Some(c) }
                    }
                }
                "margin" => {
                    let p: Vec<f64> = v.split_whitespace().filter_map(|x| css_len(x, s.look.size)).collect();
                    if let Some(t) = p.first() {
                        o.before = *t;
                        o.after = p.get(2).copied().unwrap_or(*t);
                        s.left += p.get(3).or(p.get(1)).copied().unwrap_or(*t).max(0.).min(200.);
                    }
                }
                "margin-top" => o.before = css_len(v, s.look.size).unwrap_or(o.before),
                "margin-bottom" => o.after = css_len(v, s.look.size).unwrap_or(o.after),
                "margin-left" => s.left += css_len(v, s.look.size).unwrap_or(0.).clamp(0., 200.),
                "display" if low == "none" => s.hidden = true,
                "visibility" if low == "hidden" => s.hidden = true,
                "white-space" => s.pre = low.starts_with("pre"),
                _ => {}
            }
        }
    }
}
fn family(l: &mut Look, v: &str) {
    let f = v.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).to_string();
    l.family = match f.to_lowercase().as_str() {
        "sans-serif" | "system-ui" | "-apple-system" | "" => "Helvetica".into(),
        "serif" => "Times".into(),
        "monospace" | "ui-monospace" => MONO.into(),
        _ => f,
    };
}
fn block(t: &str) -> bool {
    matches!(
        t,
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li" | "blockquote" | "pre" | "section" | "article" | "header" | "footer"
            | "main" | "aside" | "nav" | "figure" | "figcaption" | "address" | "dl" | "dt" | "dd" | "form" | "fieldset" | "body" | "center" | "td" | "th" | "caption"
    )
}

/// Attributes of a tag.
fn attrs(t: &str) -> FxHashMap<String, String> {
    let mut m = FxHashMap::default();
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let a = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' {
            i += 1;
        }
        if i == a {
            i += 1;
            continue;
        }
        let k = t[a..i].to_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut v = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let a = i + 1;
                i = a;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                v = unescape(&t[a..i]);
                i += 1;
            } else {
                let a = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                v = unescape(&t[a..i]);
            }
        }
        m.insert(k, v);
    }
    m
}

/// Data kept inside an address.
pub fn data_address(u: &str) -> Option<Vec<u8>> {
    let r = u.strip_prefix("data:")?;
    let (head, body) = r.split_once(',')?;
    if !head.ends_with("base64") {
        return None;
    }
    base64(body)
}
pub fn base64(t: &str) -> Option<Vec<u8>> {
    let mut o = Vec::with_capacity(t.len() * 3 / 4);
    let (mut acc, mut n) = (0u32, 0);
    for c in t.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            o.push((acc >> n) as u8);
            acc &= (1 << n) - 1;
        }
    }
    Some(o)
}

pub fn html(t: &str, find: Find) -> Vec<Block> {
    let mut w = Web { out: vec![], stack: vec![], para: None, tables: vec![], rules: vec![], find, anchor: None, mark: None, space: 0. };
    // Lowering only plain letters keeps every place in the text the same.
    let low = t.to_ascii_lowercase();
    let mut i = 0;
    while i < t.len() {
        let Some(k) = t[i..].find('<').map(|k| k + i) else {
            w.words(&t[i..]);
            break;
        };
        if k > i {
            w.words(&t[i..k]);
        }
        if t[k..].starts_with("<!--") {
            i = t[k..].find("-->").map_or(t.len(), |e| k + e + 3);
            continue;
        }
        let Some(e) = tag_end(t, k) else {
            w.words("&lt;");
            i = k + 1;
            continue;
        };
        let body = &t[k + 1..e];
        i = e + 1;
        let shut = body.starts_with('/');
        let b = body.trim_start_matches('/');
        let n = b.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(b.len());
        let tag = b[..n].to_lowercase();
        if !tag.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        if shut {
            w.close(&tag);
            continue;
        }
        if matches!(tag.as_str(), "script" | "style" | "title" | "template" | "noscript" | "svg") {
            let end = low[i..].find(&format!("</{tag}")).map_or(t.len(), |e| i + e);
            if tag == "style" {
                w.rules.extend(css_rules(&t[i..end]));
            }
            i = t[end..].find('>').map_or(t.len(), |e| end + e + 1);
            continue;
        }
        w.open(&tag, &attrs(&b[n..]));
    }
    w.end_para();
    while let Some(t) = w.tables.pop() {
        w.out.push(Block::Table(t.t));
    }
    w.out
}
/// The end of a tag, past any quotes.
fn tag_end(t: &str, from: usize) -> Option<usize> {
    let mut q = 0u8;
    for (i, c) in t.bytes().enumerate().skip(from + 1) {
        match c {
            b'"' | b'\'' if q == 0 => q = c,
            c if c == q => q = 0,
            b'>' if q == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

impl Web<'_> {
    fn open(&mut self, tag: &str, a: &FxHashMap<String, String>) {
        let mut o = Open { tag: tag.into(), style: self.now(), before: 0., after: 0., count: None };
        // Backgrounds belong to one box and are not handed down in the same way.
        let s = &mut o.style;
        if let Some(d) = a.get("dir") {
            s.rtl = Some(d.eq_ignore_ascii_case("rtl"));
        }
        if let Some(id) = a.get("id").or(a.get("name").filter(|_| tag == "a")) {
            self.anchor = Some(id.clone());
        }
        match tag {
            "br" => {
                if !s.hidden {
                    let l = s.look.clone();
                    self.para().spans.push(Span::new("\n", &l));
                }
                return;
            }
            "hr" => {
                self.end_para();
                self.out.push(Block::Rule);
                return;
            }
            "img" => {
                let src = a.get("src").map_or("", String::as_str);
                let data = data_address(src).or_else(|| (self.find)(src));
                if let Some(d) = data.filter(|_| !s.hidden) {
                    let align = s.align;
                    self.end_para();
                    let n = |k: &str| a.get(k).and_then(|v| v.trim_end_matches("px").parse::<f64>().ok()).map(|v| v * 0.75);
                    self.out.push(Block::Picture { data: Arc::new(d), w: n("width"), h: n("height"), align });
                }
                return;
            }
            "meta" | "link" | "input" | "col" | "wbr" | "source" | "base" | "area" | "embed" | "param" | "track" => return,
            "p" => {
                self.close_if("p");
                (o.before, o.after) = (s.look.size * 0.75, s.look.size * 0.75);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let n = (tag.as_bytes()[1] - b'1') as usize;
                s.look.size = HEAD[n];
                s.look.bold = true;
                (o.before, o.after) = (14., 7.);
            }
            "b" | "strong" => s.look.bold = true,
            "i" | "em" | "cite" | "var" | "dfn" => s.look.italic = true,
            "u" | "ins" => s.look.under = true,
            "s" | "strike" | "del" => s.look.strike = true,
            "small" => s.look.size *= 0.83,
            "big" => s.look.size *= 1.2,
            "sub" => (s.look.rise, s.look.size) = (-0.25, s.look.size * 0.7),
            "sup" => (s.look.rise, s.look.size) = (0.5, s.look.size * 0.7),
            "mark" => s.look.back = Some([1., 0.95, 0.5]),
            "code" | "kbd" | "samp" | "tt" => {
                s.look.family = MONO.into();
                s.look.size *= 0.95;
                if !s.pre {
                    s.look.back = Some([0.94; 3]);
                }
            }
            "pre" => {
                s.pre = true;
                s.look.family = MONO.into();
                s.look.size = 9.;
                s.back = Some([0.95; 3]);
                (o.before, o.after) = (8., 8.);
            }
            "font" => {
                if let Some(c) = a.get("color").and_then(|c| css_color(c)) {
                    s.look.color = c;
                }
                if let Some(f) = a.get("face") {
                    family(&mut s.look, f);
                }
            }
            "a" => {
                if let Some(h) = a.get("href").filter(|h| h.starts_with('#') || h.contains(':')) {
                    s.look.link = Some(h.clone());
                    s.look.color = LINK;
                    s.look.under = true;
                }
            }
            "center" => s.align = Align::Center,
            "blockquote" => {
                s.left += 10.;
                s.bar = Some([0.75; 3]);
                s.look.color = [0.3; 3];
                (o.before, o.after) = (8., 8.);
            }
            "ul" | "ol" => {
                s.left += 20.;
                (o.before, o.after) = (4., 4.);
                if tag == "ol" {
                    o.count = Some(a.get("start").and_then(|v| v.parse().ok()).unwrap_or(1));
                }
            }
            "li" => {
                self.close_if("li");
                self.end_para();
                let look = o.style.look.clone();
                let m = match self.stack.iter_mut().rev().find(|o| o.tag == "ul" || o.tag == "ol") {
                    Some(l) => match &mut l.count {
                        Some(n) => {
                            *n += 1;
                            format!("{}.", *n - 1)
                        }
                        None => "•".into(),
                    },
                    None => "•".into(),
                };
                self.mark = Some(Span::new(m, &Look { link: None, under: false, ..look }));
                (o.before, o.after) = (2., 2.);
            }
            "dd" => s.left += 20.,
            "dt" => s.look.bold = true,
            "table" => {
                self.end_para();
                let line = a.get("border").is_none_or(|b| b != "0").then_some([0.75; 3]);
                let full = a.get("width").is_some_and(|w| w == "100%");
                self.tables.push(TableNow { t: Table { line, full, rtl: Some(s.rtl == Some(true)), ..Default::default() }, row: vec![], cell: None, head: false, back: None });
                s.look.size = s.look.size.min(10.);
                s.left = 0.;
            }
            "tr" => {
                self.end_row();
                if let Some(t) = self.tables.last_mut() {
                    t.back = a.get("bgcolor").and_then(|c| css_color(c));
                    t.head = true;
                }
            }
            "td" | "th" => {
                self.end_cell();
                let back = a.get("bgcolor").and_then(|c| css_color(c));
                if let Some(t) = self.tables.last_mut() {
                    let span = a.get("colspan").and_then(|v| v.parse().ok()).unwrap_or(1usize).clamp(1, 60);
                    t.head &= tag == "th";
                    t.cell = Some(Cell { paras: vec![], span, back: back.or(t.back).or((tag == "th").then_some([0.93; 3])) });
                }
                s.look.bold |= tag == "th";
                s.back = None;
                match a.get("align").map(|a| a.to_lowercase()).as_deref() {
                    Some("center") => s.align = Align::Center,
                    Some("right") => (s.align, s.sides) = (Align::Right, true),
                    Some("left") => (s.align, s.sides) = (Align::Left, true),
                    _ => {}
                }
            }
            _ => {}
        }
        let class = a.get("class").map_or("", String::as_str).to_lowercase();
        let mut css: Css = vec![];
        for (t, c, v) in &self.rules {
            if (t.is_empty() || t == tag) && (c.is_empty() || class.split_whitespace().any(|x| x == c)) && !(t.is_empty() && c.is_empty()) {
                css.extend(v.iter().cloned());
            }
        }
        if let Some(v) = a.get("style") {
            css.extend(css_pairs(v));
        }
        self.apply(&css, &mut o);
        if matches!(tag, "td" | "th") {
            if let Some(c) = self.tables.last_mut().and_then(|t| t.cell.as_mut()) {
                c.back = o.style.back.take().or(c.back);
            }
        } else if block(tag) {
            if tag != "li" {
                self.end_para();
            }
            self.gap(o.before);
        }
        self.stack.push(o);
    }
    fn close_if(&mut self, tag: &str) {
        // A new paragraph or list entry ends the one before, but not across a list or table.
        for o in self.stack.iter().rev() {
            if o.tag == tag {
                self.close(tag);
                return;
            }
            if matches!(o.tag.as_str(), "ul" | "ol" | "table" | "td" | "th" | "div" | "blockquote") {
                return;
            }
        }
    }
    fn close(&mut self, tag: &str) {
        let Some(k) = self.stack.iter().rposition(|o| o.tag == tag) else { return };
        while self.stack.len() > k {
            let last = &self.stack[self.stack.len() - 1];
            if block(&last.tag) || last.tag == "table" || last.tag == "tr" {
                self.end_para();
            }
            let Some(o) = self.stack.pop() else { break };
            match o.tag.as_str() {
                "td" | "th" => self.end_cell(),
                "tr" => self.end_row(),
                "table" => {
                    self.end_row();
                    if let Some(t) = self.tables.pop() {
                        // A table inside another one becomes lines of its cell.
                        match self.tables.last_mut().and_then(|t| t.cell.as_mut()) {
                            Some(c) => c.paras.extend(t.t.rows.into_iter().flatten().flat_map(|c| c.paras)),
                            None if !t.t.rows.is_empty() => self.out.push(Block::Table(t.t)),
                            None => {}
                        }
                    }
                }
                _ => {}
            }
            if block(&o.tag) && !matches!(o.tag.as_str(), "td" | "th") {
                self.gap(o.after);
            }
        }
    }
    fn end_cell(&mut self) {
        if self.tables.is_empty() {
            return;
        }
        self.end_para();
        if let Some(t) = self.tables.last_mut()
            && let Some(c) = t.cell.take()
        {
            t.row.push(c);
        }
    }
    fn end_row(&mut self) {
        self.end_cell();
        if let Some(t) = self.tables.last_mut()
            && !t.row.is_empty()
        {
            if t.head && t.t.head == t.t.rows.len() {
                t.t.head += 1;
            }
            t.t.rows.push(std::mem::take(&mut t.row));
        }
    }
}

// ---- Word files --------------------------------------------------------------------------

/// Read the main parts of a Word file: text, headings, lists, tables and pictures.
/// The text of a Word file with its headers and footers. `paper` is for files that do not name theirs.
pub fn word(data: &[u8], paper: &Paper) -> Result<Vec<Section>, String> {
    let bad = || "This Word file could not be read.".to_string();
    let files = crate::zipped::read(data).ok_or_else(bad)?;
    let part = |n: &str| files.iter().find(|f| f.0 == n).map(|f| String::from_utf8_lossy(&f.1).into_owned());
    let text = part("word/document.xml").ok_or_else(bad)?;
    let doc = roxmltree::Document::parse(&text).map_err(|_| bad())?;
    let mut w = Word {
        rels: rels_of(&files, "document.xml"), files: &files, styles: Default::default(), base: Look::default(), lists: Default::default(), counts: Default::default(),
        fields: vec![], strip: None, fixed: vec![], paper: paper.clone(),
    };
    if let Some(s) = part("word/styles.xml")
        && let Ok(x) = roxmltree::Document::parse(&s)
    {
        w.read_styles(&x);
    }
    if let Some(s) = part("word/numbering.xml")
        && let Ok(x) = roxmltree::Document::parse(&s)
    {
        w.read_lists(&x);
    }
    let both = part("word/settings.xml").is_some_and(|s| {
        roxmltree::Document::parse(&s).is_ok_and(|x| x.descendants().any(|n| n.tag_name().name() == "evenAndOddHeaders" && on(n)))
    });
    let body = doc.descendants().find(|n| n.tag_name().name() == "body").ok_or_else(bad)?;
    // Tabs at the margins need to know how wide the paper is, which is said at the end.
    if let Some(s) = doc.descendants().find(|n| n.tag_name().name() == "sectPr") {
        w.paper = paper_of(s, paper);
    }
    let mut out: Vec<Section> = vec![];
    let mut now = vec![];
    let mut names: FxHashMap<String, String> = FxHashMap::default();
    let mut end = |w: &mut Word, s: Option<Node>, now: &mut Vec<Block>| {
        let blocks = std::mem::take(now);
        let paper = s.map_or_else(|| w.paper.clone(), |s| paper_of(s, paper));
        w.paper = paper.clone();
        // What a section does not say about its headers is as in the one before.
        for n in s.into_iter().flat_map(|s| s.children()).filter(|n| matches!(n.tag_name().name(), "headerReference" | "footerReference")) {
            if let Some(t) = val(n, "id").and_then(|i| w.rels.get(i)) {
                names.insert(format!("{} {}", &n.tag_name().name()[..6], val(n, "type").unwrap_or("default")), t.clone());
            }
        }
        let same = s.and_then(|s| kid(s, "type")).and_then(|t| val(t, "val")) == Some("continuous");
        if same && let Some(o) = out.last_mut().filter(|o: &&mut Section| o.paper == paper) {
            o.blocks.extend(blocks);
            return;
        }
        let gap = |k: &str| s.and_then(|s| kid(s, "pgMar")).and_then(|m| val(m, k)).and_then(|v| v.parse::<f64>().ok()).map_or(36., |v| (v / 20.).clamp(0., 400.));
        let numbers = s.and_then(|s| kid(s, "pgNumType"));
        let kind = match numbers.and_then(|n| val(n, "fmt")) {
            Some("lowerRoman") => flow::ROMAN,
            Some("upperRoman") => flow::LARGE_ROMAN,
            _ => flow::PAGE,
        };
        let mut pair = |kind_of: &str| {
            ["header", "footer"].map(|k| names.get(&format!("{k} {kind_of}")).map(|t| w.read_strip(t, gap(k), k == "footer", kind)).unwrap_or_default())
        };
        let strips = Strips {
            all: pair("default"),
            even: both.then(|| pair("even")),
            first: s.and_then(|s| kid(s, "titlePg")).is_some_and(on).then(|| pair("first")),
            start: numbers.and_then(|n| val(n, "start")).and_then(|v| v.parse().ok()),
        };
        out.push(Section { paper, strips, blocks });
    };
    for c in body.children().filter(|c| c.is_element()) {
        if c.tag_name().name() == "sectPr" {
            end(&mut w, Some(c), &mut now);
            continue;
        }
        w.block(c, &mut now);
        if let Some(s) = kid(c, "pPr").and_then(|p| kid(p, "sectPr")) {
            end(&mut w, Some(s), &mut now);
        }
    }
    if !now.is_empty() || out.is_empty() {
        let mut o = Section { paper: w.paper.clone(), ..Default::default() };
        std::mem::swap(&mut o.blocks, &mut now);
        out.push(o);
    }
    Ok(out)
}
/// Whether a property that may be there without a value is on.
fn on(n: Node) -> bool {
    !matches!(val(n, "val"), Some("0" | "false" | "off"))
}
fn rels_of(files: &[(String, Vec<u8>)], part: &str) -> FxHashMap<String, String> {
    let name = format!("word/_rels/{part}.rels");
    let text = files.iter().find(|f| f.0 == name).map(|f| String::from_utf8_lossy(&f.1)).unwrap_or_default();
    let Ok(x) = roxmltree::Document::parse(&text) else { return Default::default() };
    x.descendants().filter(|n| n.tag_name().name() == "Relationship").filter_map(|n| Some((n.attribute("Id")?.into(), n.attribute("Target")?.into()))).collect()
}
/// The paper that a section names.
fn paper_of(s: Node, or: &Paper) -> Paper {
    let get = |k: &str, a: &str| kid(s, k).and_then(|n| val(n, a)).and_then(|v| v.parse::<f64>().ok()).map(|v| v / 20.);
    let size = |a: &str, or: f64| get("pgSz", a).filter(|v| (72. ..=14400.).contains(v)).unwrap_or(or);
    let (w, h) = (size("w", or.w), size("h", or.h));
    let side = |a: &str, k: usize, max: f64| get("pgMar", a).map_or(or.margin[k], |v| v.abs().min(max));
    Paper { w, h, margin: [side("left", 0, w * 0.4), side("top", 1, h * 0.4), side("right", 2, w * 0.4), side("bottom", 3, h * 0.4)] }
}

#[derive(Clone, Default)]
struct WordStyle {
    base: Option<String>,
    head: u8,
    run: Vec<(String, String)>,
    para: Vec<(String, String)>,
}
struct Word<'a> {
    rels: FxHashMap<String, String>,
    files: &'a [(String, Vec<u8>)],
    styles: FxHashMap<String, WordStyle>,
    base: Look,
    /// For list and level: the kind of number, its pattern, and the indent.
    lists: FxHashMap<(String, usize), (String, String, f64)>,
    counts: FxHashMap<(String, usize), usize>,
    /// Fields that are open, from the outermost: what they say, and whether their result has begun.
    fields: Vec<(String, bool)>,
    /// While a header or footer is read: its distance from the edge, whether it is a footer, and the
    /// sign for the number of a page.
    strip: Option<(f64, bool, char)>,
    fixed: Vec<(Arc<Vec<u8>>, Rect)>,
    paper: Paper,
}
type Node<'a, 'b> = roxmltree::Node<'a, 'b>;

fn kid<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.tag_name().name() == name)
}
fn val<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

impl Word<'_> {
    fn props(n: Node) -> Vec<(String, String)> {
        let mut v = vec![];
        for c in n.children().filter(|c| c.is_element()) {
            let t = c.tag_name().name().to_string();
            match t.as_str() {
                "rFonts" => {
                    if let Some(f) = val(c, "ascii").or(val(c, "hAnsi")) {
                        v.push((t, f.into()));
                    }
                }
                "spacing" | "ind" => {
                    for a in c.attributes() {
                        v.push((format!("{t}.{}", a.name()), a.value().into()));
                    }
                }
                "shd" => v.push((t, val(c, "fill").unwrap_or("auto").into())),
                "tabs" => {
                    let one = |n: Node| format!("{}:{}:{}", val(n, "val").unwrap_or("left"), val(n, "pos").unwrap_or("0"), val(n, "leader").unwrap_or("none"));
                    v.push((t, c.children().filter(|n| n.is_element()).map(one).collect::<Vec<_>>().join(";")));
                }
                "numPr" => {
                    let id = kid(c, "numId").and_then(|n| val(n, "val")).unwrap_or("0");
                    let l = kid(c, "ilvl").and_then(|n| val(n, "val")).unwrap_or("0");
                    v.push((t, format!("{id}/{l}")));
                }
                _ => v.push((t, val(c, "val").unwrap_or("1").into())),
            }
        }
        v
    }
    fn read_styles(&mut self, x: &roxmltree::Document) {
        if let Some(d) = x.descendants().find(|n| n.tag_name().name() == "rPrDefault").and_then(|n| kid(n, "rPr")) {
            let p = Self::props(d);
            Self::run_look(&mut self.base, &p);
        }
        for s in x.descendants().filter(|n| n.tag_name().name() == "style") {
            let Some(id) = val(s, "styleId") else { continue };
            let name = kid(s, "name").and_then(|n| val(n, "val")).unwrap_or("").to_lowercase();
            let mut w = WordStyle { base: kid(s, "basedOn").and_then(|n| val(n, "val")).map(Into::into), ..Default::default() };
            w.head = match name.strip_prefix("heading ") {
                Some(n) => n.trim().parse().unwrap_or(0).min(6),
                None if name == "title" => 1,
                None => 0,
            };
            if let Some(r) = kid(s, "rPr") {
                w.run = Self::props(r);
            }
            if let Some(p) = kid(s, "pPr") {
                w.para = Self::props(p);
            }
            self.styles.insert(id.into(), w);
        }
    }
    fn read_lists(&mut self, x: &roxmltree::Document) {
        let mut kinds: FxHashMap<(String, usize), (String, String, f64)> = FxHashMap::default();
        for a in x.descendants().filter(|n| n.tag_name().name() == "abstractNum") {
            let Some(id) = val(a, "abstractNumId") else { continue };
            for l in a.children().filter(|n| n.tag_name().name() == "lvl") {
                let k = val(l, "ilvl").and_then(|v| v.parse().ok()).unwrap_or(0);
                let f = kid(l, "numFmt").and_then(|n| val(n, "val")).unwrap_or("bullet").to_string();
                let t = kid(l, "lvlText").and_then(|n| val(n, "val")).unwrap_or("").to_string();
                let left = kid(l, "pPr").and_then(|p| kid(p, "ind")).and_then(|i| val(i, "left").or(val(i, "start"))).and_then(|v| v.parse::<f64>().ok());
                kinds.insert((id.into(), k), (f, t, left.map_or(18. * (k + 1) as f64, |l| l / 20.)));
            }
        }
        for n in x.descendants().filter(|n| n.tag_name().name() == "num") {
            let (Some(id), Some(a)) = (val(n, "numId"), kid(n, "abstractNumId").and_then(|n| val(n, "val"))) else { continue };
            for k in 0..9 {
                if let Some(v) = kinds.get(&(a.to_string(), k)) {
                    self.lists.insert((id.into(), k), v.clone());
                }
            }
        }
    }
    fn run_look(l: &mut Look, p: &[(String, String)]) {
        for (k, v) in p {
            let on = !matches!(v.as_str(), "0" | "false" | "none");
            match k.as_str() {
                "b" => l.bold = on,
                "i" => l.italic = on,
                "u" => l.under = on,
                "strike" | "dstrike" => l.strike = on,
                "sz" => l.size = v.parse::<f64>().map_or(l.size, |s| (s / 2.).clamp(3., 200.)),
                "color" => l.color = css_color(&format!("#{v}")).unwrap_or([0.; 3]),
                "rFonts" => l.family = v.clone(),
                "highlight" => l.back = css_color(v),
                "vertAlign" => match v.as_str() {
                    "superscript" => (l.rise, l.size) = (0.45, l.size * 0.65),
                    "subscript" => (l.rise, l.size) = (-0.2, l.size * 0.65),
                    _ => {}
                },
                _ => {}
            }
        }
    }
    /// The style and those it is based on, the most general first.
    fn chain(&self, id: Option<&str>) -> Vec<&WordStyle> {
        let mut v = vec![];
        let mut at = id.map(String::from);
        while let Some(s) = at.and_then(|i| self.styles.get(&i)) {
            v.push(s);
            if v.len() > 12 {
                break;
            }
            at = s.base.clone();
        }
        v.reverse();
        v
    }

    fn blocks(&mut self, n: Node, out: &mut Vec<Block>) {
        n.children().filter(|c| c.is_element()).for_each(|c| self.block(c, out));
    }
    fn block(&mut self, c: Node, out: &mut Vec<Block>) {
        match c.tag_name().name() {
            "p" => self.para(c, out),
            "tbl" => {
                let t = self.table(c);
                out.push(Block::Table(t));
            }
            "sdt" => {
                if let Some(k) = kid(c, "sdtContent") {
                    self.blocks(k, out);
                }
            }
            _ => {}
        }
    }

    /// Read a header or footer from its own file.
    fn read_strip(&mut self, target: &str, gap: f64, low: bool, number: char) -> Strip {
        let name = target.trim_start_matches("/word/").trim_start_matches("./");
        let Some(text) = self.files.iter().find(|f| f.0 == format!("word/{name}")).map(|f| String::from_utf8_lossy(&f.1).into_owned()) else { return Strip::default() };
        let Ok(x) = roxmltree::Document::parse(&text) else { return Strip::default() };
        let rels = std::mem::replace(&mut self.rels, rels_of(self.files, name));
        self.strip = Some((gap, low, number));
        let mut blocks = vec![];
        self.blocks(x.root_element(), &mut blocks);
        self.rels = rels;
        self.strip = None;
        self.fields.clear();
        // Most files have empty ones.
        let empty = blocks.iter().all(|b| match b {
            Block::Para(p) => p.text().trim().is_empty(),
            Block::Table(t) => t.rows.iter().flatten().flat_map(|c| &c.paras).all(|p| p.text().trim().is_empty()),
            _ => false,
        });
        if empty {
            blocks.clear();
        }
        Strip { blocks, gap, fixed: std::mem::take(&mut self.fixed) }
    }
    /// Where a picture stands that has a place of its own, seen from the corner of the paper.
    fn place(&self, a: Node, w: f64, h: f64) -> Rect {
        let (gap, low, _) = self.strip.unwrap_or((36., false, flow::PAGE));
        let p = &self.paper;
        let along = |k: &str, page: f64, a0: f64, a1: f64, here: f64, size: f64| {
            let Some(n) = kid(a, k) else { return here };
            let (from, room) = match val(n, "relativeFrom").unwrap_or("") {
                "page" => (0., page),
                "leftMargin" | "topMargin" | "insideMargin" => (0., a0),
                "rightMargin" | "bottomMargin" | "outsideMargin" => (page - a1, a1),
                "paragraph" | "line" => (here, size),
                _ => (a0, page - a0 - a1),
            };
            let text = |k: &str| kid(n, k).and_then(|x| x.text()).map(str::trim);
            match (text("posOffset").and_then(|v| v.parse::<f64>().ok()), text("align")) {
                (Some(v), _) => from + v / 12700.,
                (_, Some("center")) => from + (room - size) / 2.,
                (_, Some("right" | "bottom" | "outside")) => from + room - size,
                _ => from,
            }
        };
        let x = along("positionH", p.w, p.margin[0], p.margin[2], p.margin[0], w);
        let y = along("positionV", p.h, p.margin[1], p.margin[3], if low { p.h - gap - h } else { gap }, h);
        Rect::new(x, y, x + w, y + h)
    }

    fn table(&mut self, n: Node) -> Table {
        let widths = kid(n, "tblGrid").map(|g| g.children().filter_map(|c| val(c, "w")).filter_map(|w| w.parse::<f64>().ok()).map(|w| w / 20.).collect()).unwrap_or_default();
        let mut rows = vec![];
        for r in n.children().filter(|c| c.tag_name().name() == "tr") {
            let mut row = vec![];
            for c in r.children().filter(|c| c.tag_name().name() == "tc") {
                let mut b = vec![];
                self.blocks(c, &mut b);
                let p = kid(c, "tcPr").map(Self::props).unwrap_or_default();
                let get = |k: &str| p.iter().find(|x| x.0 == k).map(|x| x.1.as_str());
                let mut paras: Vec<Para> = b
                    .into_iter()
                    .flat_map(|b| match b {
                        Block::Para(p) => vec![Para { before: 0., after: 0., ..p }],
                        Block::Table(t) => t.rows.into_iter().flatten().flat_map(|c| c.paras).collect(),
                        _ => vec![],
                    })
                    .collect();
                if get("vMerge") == Some("1") {
                    paras.clear();
                }
                row.push(Cell {
                    paras,
                    span: get("gridSpan").and_then(|v| v.parse().ok()).unwrap_or(1),
                    back: get("shd").filter(|c| *c != "auto").and_then(|c| css_color(&format!("#{c}"))).filter(|c| *c != [1.; 3]),
                });
            }
            rows.push(row);
        }
        let back = kid(n, "tblPr").and_then(|p| kid(p, "bidiVisual")).is_some_and(|b| !matches!(val(b, "val"), Some("0" | "false" | "off")));
        Table { rows, widths, line: Some([0.6; 3]), rtl: Some(back), ..Default::default() }
    }

    fn para(&mut self, n: Node, out: &mut Vec<Block>) {
        let pr = kid(n, "pPr");
        let own = pr.map(Self::props).unwrap_or_default();
        let style = own.iter().find(|p| p.0 == "pStyle").map(|p| p.1.clone());
        let chain: Vec<WordStyle> = self.chain(style.as_deref()).into_iter().cloned().collect();
        let mut look = self.base.clone();
        let mut p = Para { after: 0., lead: 1.2, ..Default::default() };
        let mut list = None;
        for s in &chain {
            Self::run_look(&mut look, &s.run);
            p.head = p.head.max(s.head);
        }
        for (k, v) in chain.iter().flat_map(|s| &s.para).chain(&own) {
            let num = v.parse::<f64>().unwrap_or(0.) / 20.;
            match k.as_str() {
                "jc" => {
                    p.align = match v.as_str() {
                        "center" => Align::Center,
                        "right" | "end" => Align::Right,
                        "both" => Align::Justify,
                        _ => Align::Left,
                    }
                }
                "spacing.before" => p.before = num.min(200.),
                "spacing.after" => p.after = num.min(200.),
                "spacing.line" => p.lead = (num / 12. * 1.17).clamp(0.9, 4.),
                // Lines may begin a little outside of the margin.
                "ind.left" | "ind.start" => p.left = num.clamp(-72., 300.),
                "ind.right" | "ind.end" => p.right = num.clamp(0., 300.),
                "ind.firstLine" => p.first = num,
                "ind.hanging" => p.first = -num,
                "keepNext" => p.keep = v != "0",
                "bidi" => p.rtl = Some(v != "0"),
                "tabs" => {
                    for t in v.split(';') {
                        let mut t = t.split(':');
                        let (kind, at, fill) = (t.next().unwrap_or(""), t.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.) / 20., t.next().unwrap_or(""));
                        p.tabs.retain(|t| (t.at - at).abs() > 0.5);
                        let align = match kind {
                            "clear" | "bar" => continue,
                            "center" => Align::Center,
                            "right" | "end" | "decimal" => Align::Right,
                            _ => Align::Left,
                        };
                        p.tabs.push(Tab { at, align, fill: match fill { "dot" => Some('.'), "hyphen" => Some('-'), "underscore" | "heavy" => Some('_'), "middleDot" => Some('·'), _ => None } });
                    }
                }
                "numPr" => list = v.split_once('/').map(|(a, b)| (a.to_string(), b.parse::<usize>().unwrap_or(0))),
                "pageBreakBefore" if v != "0" => out.push(Block::Break),
                _ => {}
            }
        }
        if let Some((id, level)) = list.filter(|l| l.0 != "0")
            && let Some((kind, pattern, left)) = self.lists.get(&(id.clone(), level)).cloned()
        {
            for k in level + 1..9 {
                self.counts.remove(&(id.clone(), k));
            }
            let c = self.counts.entry((id.clone(), level)).or_insert(0);
            *c += 1;
            let m = if kind == "bullet" {
                "•".to_string()
            } else {
                let mut t = pattern;
                for k in 0..=level {
                    let c = self.counts.get(&(id.clone(), k)).copied().unwrap_or(1);
                    let kind = self.lists.get(&(id.clone(), k)).map_or("decimal", |l| l.0.as_str());
                    t = t.replace(&format!("%{}", k + 1), &flow::count_as(c, kind));
                }
                t
            };
            p.mark = Some(Span::new(m, &Look { link: None, under: false, ..look.clone() }));
            if p.left == 0. {
                p.left = left;
            }
            p.first = 0.;
        }
        // Hanging lines without a number are drawn as an indent of the rest.
        p.first = p.first.max(-p.left);
        let mut pics = vec![];
        self.runs(n, &look, &mut p, &mut pics, out);
        if p.spans.iter().all(|s| s.text.is_empty()) {
            p.spans = vec![Span::new("", &look)];
            if pics.is_empty() {
                p.after += look.size * p.lead;
                p.lead = 0.01;
            }
            p.head = 0;
        }
        if !(pics.len() == 1 && p.text().trim().is_empty()) {
            out.push(Block::Para(p));
        }
        out.extend(pics);
    }

    /// The sign that stands for a field, if it is one that differs from page to page. Elsewhere than
    /// in headers and footers the number is good that was right when the file was written.
    fn sign(&self, says: &str) -> Option<char> {
        let number = self.strip?.2;
        let mut w = says.split_whitespace();
        match w.next()?.to_uppercase().as_str() {
            "PAGE" => Some(match says {
                s if s.contains("\\* ROMAN") => flow::LARGE_ROMAN,
                s if s.contains("\\* roman") => flow::ROMAN,
                s if s.contains("\\* Arabic") => flow::PAGE,
                _ => number,
            }),
            "NUMPAGES" | "SECTIONPAGES" => Some(flow::PAGES),
            _ => None,
        }
    }

    fn runs(&mut self, n: Node, look: &Look, p: &mut Para, pics: &mut Vec<Block>, out: &mut Vec<Block>) {
        for c in n.children().filter(|c| c.is_element()) {
            match c.tag_name().name() {
                "r" => {
                    let mut l = look.clone();
                    if let Some(r) = kid(c, "rPr") {
                        let v = Self::props(r);
                        if let Some(s) = v.iter().find(|p| p.0 == "rStyle") {
                            for s in self.chain(Some(&s.1)) {
                                Self::run_look(&mut l, &s.run);
                            }
                        }
                        Self::run_look(&mut l, &v);
                    }
                    for t in c.children().filter(|c| c.is_element()) {
                        let name = t.tag_name().name();
                        // The old result of a number that is worked out anew.
                        if name != "fldChar" && self.fields.iter().any(|f| f.1 && self.sign(&f.0).is_some()) {
                            continue;
                        }
                        match name {
                            "fldChar" => match val(t, "fldCharType") {
                                Some("begin") => self.fields.push((String::new(), false)),
                                Some("separate") => {
                                    if let Some(f) = self.fields.last_mut() {
                                        f.1 = true;
                                    }
                                }
                                _ => {
                                    if let Some(c) = self.fields.pop().and_then(|f| self.sign(&f.0)) {
                                        p.spans.push(Span::new(c, &l));
                                    }
                                }
                            },
                            "instrText" => {
                                if let Some(f) = self.fields.last_mut() {
                                    f.0 += t.text().unwrap_or("");
                                }
                            }
                            "pgNum" if self.strip.is_some() => p.spans.push(Span::new(flow::PAGE, &l)),
                            "t" => p.spans.push(Span::new(t.text().unwrap_or(""), &l)),
                            "tab" => p.spans.push(Span::new("\t", &l)),
                            "ptab" => {
                                let wide = self.paper.w - self.paper.margin[0] - self.paper.margin[2];
                                let (at, align) = match val(t, "alignment") {
                                    Some("center") => (wide / 2., Align::Center),
                                    Some("right") => (wide, Align::Right),
                                    _ => (0., Align::Left),
                                };
                                p.tabs.push(Tab { at, align, fill: None });
                                p.spans.push(Span::new("\t", &l));
                            }
                            "br" if val(t, "type") == Some("page") => {
                                if p.spans.iter().all(|s| s.text.trim().is_empty()) {
                                    out.push(Block::Break);
                                }
                            }
                            "br" | "cr" => p.spans.push(Span::new("\n", &l)),
                            "noBreakHyphen" => p.spans.push(Span::new("\u{2011}", &l)),
                            "drawing" | "pict" => {
                                let id = t.descendants().find_map(|d| val(d, "embed").or(if d.tag_name().name() == "imagedata" { val(d, "id") } else { None }));
                                let size = t.descendants().find(|d| d.tag_name().name() == "extent").and_then(|e| Some((val(e, "cx")?.parse::<f64>().ok()? / 12700., val(e, "cy")?.parse::<f64>().ok()? / 12700.)));
                                if let Some(f) = id.and_then(|i| self.rels.get(i)) {
                                    let f = format!("word/{}", f.trim_start_matches("/word/").trim_start_matches("./"));
                                    if let Some(d) = self.files.iter().find(|x| x.0 == f) {
                                        if self.strip.is_some()
                                            && let Some(a) = t.descendants().find(|d| d.tag_name().name() == "anchor")
                                            && let Some((w, h)) = size
                                        {
                                            let at = self.place(a, w, h);
                                            self.fixed.push((Arc::new(d.1.clone()), at));
                                            continue;
                                        }
                                        pics.push(Block::Picture { data: Arc::new(d.1.clone()), w: size.map(|s| s.0), h: size.map(|s| s.1), align: p.align });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "hyperlink" => {
                    let to = val(c, "id").and_then(|i| self.rels.get(i)).cloned();
                    self.runs(c, &Look { link: to.clone().or(look.link.clone()), color: if to.is_some() { LINK } else { look.color }, under: to.is_some() || look.under, ..look.clone() }, p, pics, out);
                }
                "fldSimple" if let Some(s) = val(c, "instr").and_then(|s| self.sign(s)) => {
                    // The look is that of the number that stands there now.
                    let k = p.spans.len();
                    self.runs(c, look, p, pics, out);
                    let l = p.spans.get(k).map_or(look.clone(), |s| s.look.clone());
                    p.spans.truncate(k);
                    p.spans.push(Span::new(s, &l));
                }
                "ins" | "smartTag" | "fldSimple" | "sdtContent" => self.runs(c, look, p, pics, out),
                "sdt" => {
                    if let Some(k) = kid(c, "sdtContent") {
                        self.runs(k, look, p, pics, out);
                    }
                }
                _ => {}
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Painter;
    fn words(d: &Doc) -> String {
        let mut p = Painter::new();
        d.page_ids().iter().map(|i| p.text(d, *i, &Default::default()).0.plain()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn markdown_page() {
        let t = "# Main title\n\nSome **bold** and *slanted* words with `code_here` and a [link](https://example.com).\n\n- one\n- two\n  - deeper\n\n1. first\n2. second\n\n| A | B |\n|---|--:|\n| x | 12 |\n\n```\nfn main() {\n    let a = 1;\n}\n```\n\n> quoted words\n\nsnake_case_name stays";
        let d = from_file("note.md", t.as_bytes()).unwrap();
        let w = words(&d);
        for s in ["Main title", "Some bold and slanted words with code_here and a link.", "deeper", "2.", "let a = 1;", "quoted words", "snake_case_name stays", "12"] {
            assert!(w.contains(s), "{s} in {w}");
        }
        assert_eq!(crate::outline::read(&d).len(), 1);
    }

    /// Lines to write on stay lines, and signs that stand alone stay signs.
    #[test]
    fn lines_to_write_on() {
        let d = from_file("form.md", b"Name: ______________________\n\nSigned ____ on ____ by **Amal** and __Omar__\n\nIt is 5 * 3 * 2").unwrap();
        let w = words(&d);
        for s in ["Name: ______________________", "Signed ____ on ____ by Amal and Omar", "It is 5 * 3 * 2"] {
            assert!(w.contains(s), "{s} in {w}");
        }
    }

    #[test]
    fn web_page() {
        let t = "<html><head><title>No</title><style>p.x{color:#ff0000;font: bold 14.0px Times}</style></head><body><h1>Head &amp; more</h1><p class=\"x\">Red   words<br>next</p>\
                 <ul><li>one<li>two<ol><li>in</ol></ul><table><tr><th>K</th><th>V</th></tr><tr><td>a</td><td>b &euro;</td></tr></table><p>end</p></body></html>";
        let b = html(t, &|_| None);
        let red = b.iter().find_map(|b| match b {
            Block::Para(p) if p.text().starts_with("Red") => Some(p.clone()),
            _ => None,
        }).unwrap();
        assert_eq!(red.text(), "Red words\nnext");
        assert!(red.spans[0].look.bold && red.spans[0].look.color == [1., 0., 0.] && red.spans[0].look.family == "Times");
        let d = from_file("p.html", t.as_bytes()).unwrap();
        let w = words(&d);
        for s in ["Head & more", "Red words", "two", "b €", "end"] {
            assert!(w.contains(s), "{s} in {w}");
        }
        assert!(!w.contains("No"));
    }

    #[test]
    fn values_and_text() {
        assert_eq!(read_values("a,\"b, c\",\"d \"\"e\"\"\"\n1,2,3\n", ','), vec![vec!["a", "b, c", "d \"e\""], vec!["1", "2", "3"]]);
        let d = from_file("list.txt", b"one\n    two is set in\n\nlast \x96 line").unwrap();
        let w = words(&d);
        assert!(w.contains("two is set in") && w.contains("last – line"), "{w}");
        assert!(from_file("x.bin", &[0, 1, 2, 3, 4, 5, 0, 0]).is_err());
    }

    /// Fields in both ways of writing them, tab stops, a header for left pages and one for the first.
    #[test]
    fn word_headers() {
        let ns = r#"xmlns:w="w" xmlns:r="r""#;
        let text = |t: &str| format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#);
        let field = |t: &str| format!(r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> {t} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>77</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#);
        let break_ = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
        let doc = format!(
            r#"<w:document {ns}><w:body><w:p>{}</w:p>{break_}<w:p>{}</w:p>{break_}<w:p>{}</w:p><w:sectPr><w:headerReference w:type="default" r:id="h1"/><w:headerReference w:type="even" r:id="h2"/><w:headerReference w:type="first" r:id="h3"/><w:footerReference w:type="default" r:id="f1"/><w:pgSz w:w="10000" w:h="14000"/><w:pgMar w:top="1400" w:right="1000" w:bottom="1400" w:left="1000" w:header="500" w:footer="600"/><w:titlePg/></w:sectPr></w:body></w:document>"#,
            text("one"), text("two"), text("three")
        );
        let foot = format!(r#"<w:ftr {ns}><w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="8000"/></w:tabs></w:pPr>{}<w:r><w:tab/></w:r>{}{}<w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>88</w:t></w:r></w:fldSimple></w:p></w:ftr>"#, text("Rain Ltd"), field("PAGE"), text(" of "));
        let head = |t: &str| format!(r#"<w:hdr {ns}><w:p>{}</w:p></w:hdr>"#, text(t));
        let rels = ["h1", "h2", "h3", "f1"].map(|n| format!(r#"<Relationship Id="{n}" Target="{n}.xml"/>"#)).concat();
        let rels = format!("<Relationships>{rels}</Relationships>");
        let set = format!("<w:settings {ns}><w:evenAndOddHeaders/></w:settings>");
        let (h1, h2, h3) = (head("Right"), head("Left"), head("Cover"));
        let f = crate::zipped::write(&[
            ("word/document.xml", doc.as_bytes()), ("word/_rels/document.xml.rels", rels.as_bytes()), ("word/settings.xml", set.as_bytes()),
            ("word/h1.xml", h1.as_bytes()), ("word/h2.xml", h2.as_bytes()), ("word/h3.xml", h3.as_bytes()), ("word/f1.xml", foot.as_bytes()),
        ]);
        let s = word(&f, &Paper::default()).unwrap();
        assert_eq!((s.len(), s[0].paper.w, s[0].paper.h, s[0].paper.margin), (1, 500., 700., [50., 70., 50., 70.]));
        assert_eq!((s[0].strips.all[0].gap, s[0].strips.all[1].gap), (25., 30.));
        let d = from_file("x.docx", &f).unwrap();
        let mut p = Painter::new();
        let w: Vec<String> = d.page_ids().iter().map(|i| p.text(&d, *i, &Default::default()).0.plain()).collect();
        assert_eq!(w.len(), 3, "{w:?}");
        for (i, (h, t)) in [("Cover", "one"), ("Left", "two"), ("Right", "three")].iter().enumerate() {
            assert!(w[i].contains(h) && w[i].contains(t) && !w[i].contains("77") && !w[i].contains("88"), "{}", w[i]);
            // Word shows no footer on the first page when it has none of its own.
            assert_eq!(w[i].contains(&format!("{} of 3", i + 1)), i == 2, "{}", w[i]);
        }
    }

    #[test]
    fn word_file() {
        let doc = r#"<?xml version="1.0"?><w:document xmlns:w="w" xmlns:r="r"><w:body><w:p><w:pPr><w:pStyle w:val="H1"/></w:pPr><w:r><w:t>Report</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">Plain and </w:t></w:r><w:r><w:rPr><w:b/><w:sz w:val="28"/></w:rPr><w:t>strong</w:t></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>left</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>right</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#;
        let styles = r#"<w:styles xmlns:w="w"><w:style w:styleId="H1"><w:name w:val="heading 1"/><w:rPr><w:sz w:val="36"/></w:rPr></w:style></w:styles>"#;
        let z = crate::zipped::write(&[("word/document.xml", doc.as_bytes()), ("word/styles.xml", styles.as_bytes())]);
        let d = from_file("r.docx", &z).unwrap();
        let w = words(&d);
        assert!(w.contains("Report") && w.contains("Plain and strong") && w.contains("right"), "{w}");
        assert_eq!(crate::outline::read(&d)[0].title, "Report");
    }
}
