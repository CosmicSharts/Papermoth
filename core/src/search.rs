//! Finding words in a page.

use crate::script::fold;
use crate::text::PageText;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Query {
    pub words: String,
    pub whole: bool,
    pub case: bool,
    /// Accents and Arabic vowel signs count.
    pub exact: bool,
}

/// The text of a page made ready for searching, much smaller than the page itself.
#[derive(Clone, Debug, Default)]
pub struct Folded {
    pub text: String,
    /// The text with its capitals and accents, for exact searches and for showing results.
    pub plain: String,
}

/// Line ends become spaces, and words cut by a hyphen are joined again.
fn flow(t: &PageText) -> Vec<(char, usize)> {
    let mut v: Vec<(char, usize)> = Vec::with_capacity(t.chars.len());
    for (i, c) in t.chars.iter().enumerate() {
        if c.ch == '\n' {
            let small = t.chars.get(i + 1).is_some_and(|c| c.ch.is_lowercase());
            match v.last() {
                Some(('-', _)) if small => {
                    v.pop();
                }
                Some(('\u{ad}', _)) => {
                    v.pop();
                }
                Some((' ', _)) | None => {}
                Some((l, _)) if crate::script::is_cjk(*l) => {}
                _ => v.push((' ', i)),
            }
        } else if c.ch != ' ' || v.last().is_none_or(|l| l.0 != ' ') {
            v.push((c.ch, i));
        }
    }
    v
}

impl Folded {
    pub fn new(t: &PageText) -> Self {
        let mut text = String::with_capacity(t.chars.len());
        let mut plain = String::with_capacity(t.chars.len());
        for (c, _) in flow(t) {
            fold(c, &mut text);
            plain.push(c);
        }
        Self { text, plain }
    }
    /// How often the words occur, without finding where on the page.
    pub fn count(&self, q: &Query) -> usize {
        let (hay, needle) = self.pick(q);
        if needle.is_empty() { 0 } else { hits(hay, &needle, q.whole).len() }
    }
    fn pick(&self, q: &Query) -> (&str, String) {
        let w = q.words.trim();
        if q.case || q.exact {
            return (&self.plain, w.to_string());
        }
        let mut n = String::new();
        w.chars().for_each(|c| fold(c, &mut n));
        (&self.text, n)
    }
    /// A few words around each hit: before, the hit, after.
    pub fn snippets(&self, q: &Query, max: usize) -> Vec<(String, String, String)> {
        let (hay, needle) = self.pick(q);
        if needle.is_empty() {
            return vec![];
        }
        hits(hay, &needle, q.whole)
            .into_iter()
            .take(max)
            .map(|r| {
                // The folded text may be shorter; find the same letters in the plain one.
                let (src, r) = if std::ptr::eq(hay, self.plain.as_str()) { (hay, r) } else { (self.plain.as_str(), self.unfold(r)) };
                let from = src[..r.start].char_indices().rev().take(32).last().map_or(r.start, |c| c.0);
                let to = src[r.end..].char_indices().nth(60).map_or(src.len(), |c| r.end + c.0);
                let head = &src[from..r.start];
                let head = if from > 0 { head.find(' ').map_or(head, |i| &head[i + 1..]) } else { head };
                (head.to_string(), src[r.clone()].to_string(), src[r.end..to].to_string())
            })
            .collect()
    }
    fn unfold(&self, r: Range<usize>) -> Range<usize> {
        if self.plain.is_ascii() {
            return r;
        }
        let mut at = 0;
        let mut out = self.plain.len()..self.plain.len();
        let mut buf = String::new();
        for (i, c) in self.plain.char_indices() {
            if at >= r.start && out.start == self.plain.len() {
                out.start = i;
            }
            if at >= r.end {
                out.end = i;
                break;
            }
            buf.clear();
            fold(c, &mut buf);
            at += buf.len();
        }
        out.start = out.start.min(out.end);
        out
    }
}

fn hits(hay: &str, needle: &str, whole: bool) -> Vec<Range<usize>> {
    let edge = |i: usize, back: bool| {
        let c = if back { hay[..i].chars().next_back() } else { hay[i..].chars().next() };
        !c.is_some_and(char::is_alphanumeric)
    };
    let mut v = vec![];
    let mut at = 0;
    while let Some(i) = hay[at..].find(needle).map(|i| i + at) {
        let r = i..i + needle.len();
        if !whole || edge(r.start, true) && edge(r.end, false) {
            v.push(r.clone());
        }
        at = r.end.max(at + 1);
        while !hay.is_char_boundary(at) {
            at += 1;
        }
    }
    v
}

/// Where the words stand on the page, as ranges of its letters.
pub fn find(t: &PageText, q: &Query) -> Vec<Range<usize>> {
    let f = flow(t);
    let plain = q.case || q.exact;
    let mut hay = String::with_capacity(f.len());
    let mut from: Vec<(usize, usize)> = Vec::with_capacity(f.len()); // byte in `hay` → letter
    for (c, i) in &f {
        from.push((hay.len(), *i));
        if plain { hay.push(*c) } else { fold(*c, &mut hay) }
    }
    let w = q.words.trim();
    let needle = if plain {
        w.to_string()
    } else {
        let mut n = String::new();
        w.chars().for_each(|c| fold(c, &mut n));
        n
    };
    if needle.is_empty() {
        return vec![];
    }
    let letter = |b: usize| from[from.partition_point(|f| f.0 <= b).saturating_sub(1)].1;
    hits(&hay, &needle, q.whole).into_iter().map(|r| letter(r.start)..letter(r.end - 1) + 1).collect()
}

/// Kinds of private details that can be looked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Private {
    Email,
    Phone,
    Card,
    Iban,
    EmiratesId,
    Date,
    Web,
}

impl Private {
    pub const ALL: [(Private, &'static str); 7] = [
        (Private::Email, "Email addresses"),
        (Private::Phone, "Phone numbers"),
        (Private::Card, "Card numbers"),
        (Private::Iban, "Bank accounts (IBAN)"),
        (Private::EmiratesId, "Emirates ID numbers"),
        (Private::Date, "Dates"),
        (Private::Web, "Web addresses"),
    ];
}

/// Find private details on a page, as ranges of its letters.
pub fn find_private(t: &PageText, what: Private) -> Vec<Range<usize>> {
    let mut v = find_kind(t, what);
    if what == Private::Phone {
        // Parts of bank accounts, cards and identity numbers can look like phone numbers.
        for other in [Private::Iban, Private::Card, Private::EmiratesId] {
            let o = find_kind(t, other);
            v.retain(|r| !o.iter().any(|x| x.start < r.end && r.start < x.end));
        }
    }
    v
}

fn find_kind(t: &PageText, what: Private) -> Vec<Range<usize>> {
    let f = flow(t);
    let c: Vec<char> = f.iter().map(|x| x.0).collect();
    let mut out = vec![];
    let mut push = |a: usize, b: usize| {
        if b > a {
            out.push(f[a].1..f[b - 1].1 + 1);
        }
    };
    let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    let word = |i: usize| c.get(i).is_some_and(|c| c.is_alphanumeric());
    match what {
        Private::Email => {
            for i in 0..c.len() {
                if c[i] != '@' {
                    continue;
                }
                let ok = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '%');
                let mut a = i;
                while a > 0 && ok(c[a - 1]) {
                    a -= 1;
                }
                let mut b = i + 1;
                while b < c.len() && (c[b].is_alphanumeric() || matches!(c[b], '.' | '-')) {
                    b += 1;
                }
                while b > i && matches!(c[b - 1], '.' | '-') {
                    b -= 1;
                }
                if a < i && c[i + 1..b.max(i + 1)].contains(&'.') {
                    push(a, b);
                }
            }
        }
        Private::Web => {
            let s: String = c.iter().collect();
            for (k, _) in s.match_indices("http").chain(s.match_indices("www.")) {
                let a = s[..k].chars().count();
                if a > 0 && word(a - 1) {
                    continue;
                }
                let mut b = a;
                while b < c.len() && !c[b].is_whitespace() && !matches!(c[b], ')' | '>' | '"') {
                    b += 1;
                }
                while b > a && matches!(c[b - 1], '.' | ',' | ';') {
                    b -= 1;
                }
                push(a, b);
            }
        }
        Private::Iban => {
            let mut i = 0;
            while i + 14 < c.len() {
                let start = (i == 0 || !word(i - 1))
                    && c[i].is_ascii_uppercase()
                    && c[i + 1].is_ascii_uppercase()
                    && digit(i + 2)
                    && digit(i + 3);
                if start {
                    let (mut b, mut n) = (i, 0);
                    while b < c.len() && (c[b].is_ascii_digit() || c[b].is_ascii_uppercase() || c[b] == ' ' && word(b + 1)) && n < 34 {
                        n += usize::from(c[b] != ' ');
                        b += 1;
                    }
                    let t: String = c[i..b].iter().filter(|c| **c != ' ').collect();
                    if n >= 15 && iban_ok(&t) {
                        push(i, b);
                        i = b;
                    }
                }
                i += 1;
            }
        }
        _ => {
            // Stretches of digits with the usual marks between them.
            let mut i = 0;
            while i < c.len() {
                let lead = digit(i) || (matches!(c[i], '+' | '(') && (digit(i + 1) || c.get(i + 1) == Some(&'(')));
                if !lead || i > 0 && (word(i - 1) || c[i - 1] == '.' && i > 1 && digit(i - 2)) {
                    i += 1;
                    continue;
                }
                let mut b = i;
                let mut d = String::new();
                while b < c.len() {
                    let sep = matches!(c[b], ' ' | '-' | '.' | '/' | '(' | ')' | '\u{2011}' | '–')
                        && (digit(b + 1) || matches!(c.get(b + 1), Some('(' | ' ')) && digit(b + 2));
                    if digit(b) {
                        d.push(c[b]);
                    } else if !(sep || c[b] == '+' && b == i || c[b] == '(' && b == i) {
                        break;
                    }
                    b += 1;
                }
                if word(b) {
                    i = b + 1;
                    continue;
                }
                let raw: String = c[i..b].iter().collect();
                let ok = match what {
                    Private::Card => (13..=19).contains(&d.len()) && luhn(&d),
                    Private::EmiratesId => d.len() == 15 && d.starts_with("784"),
                    Private::Phone => {
                        let marks = raw.contains(['+', '-', ' ', '(']);
                        (7..=15).contains(&d.len()) && marks && !(raw.contains('/') || raw.contains('.') && !raw.starts_with('+'))
                            && !luhn_card(&d) && !looks_like_day(&raw) && (raw.starts_with(['+', '0', '(']) || d.len() >= 9)
                    }
                    Private::Date => looks_like_day(&raw),
                    _ => false,
                };
                if ok {
                    push(i, b);
                }
                i = b.max(i + 1);
            }
            if what == Private::Date {
                let s: String = c.iter().collect::<String>().to_lowercase();
                let months = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
                let lc: Vec<char> = s.chars().collect();
                for i in 0..lc.len().min(c.len()) {
                    if i > 0 && lc[i - 1].is_alphanumeric() || i + 3 > lc.len() {
                        continue;
                    }
                    let m: String = lc[i..i + 3].iter().collect();
                    if !months.contains(&m.as_str()) {
                        continue;
                    }
                    let mut b = i;
                    while b < lc.len() && lc[b].is_alphabetic() {
                        b += 1;
                    }
                    // `24 December 2026` or `December 24, 2026`
                    let mut a = i;
                    if a >= 2 && lc[a - 1] == ' ' && lc[a - 2].is_ascii_digit() {
                        a -= 2;
                        while a > 0 && lc[a - 1].is_ascii_digit() {
                            a -= 1;
                        }
                    }
                    let mut e = b;
                    while e < lc.len() && (lc[e].is_ascii_digit() || matches!(lc[e], ' ' | ',') && lc.get(e + 1).is_some_and(|c| c.is_ascii_digit() || *c == ' ')) {
                        e += 1;
                    }
                    if (a < i || e > b) && b - i <= 9 {
                        push(a, e);
                    }
                }
            }
        }
    }
    out
}

fn looks_like_day(s: &str) -> bool {
    let p: Vec<&str> = s.split(['/', '-', '.']).collect();
    let n = |i: usize| p.get(i).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    p.len() == 3
        && p.iter().all(|x| x.chars().all(|c| c.is_ascii_digit()))
        && (p[0].len() <= 2 && p[1].len() <= 2 && matches!(p[2].len(), 2 | 4) && (1..=31).contains(&n(0)) && (1..=31).contains(&n(1))
            || p[0].len() == 4 && (1..=12).contains(&n(1)) && (1..=31).contains(&n(2)))
}
fn luhn_card(d: &str) -> bool {
    d.len() >= 15 && luhn(d)
}
fn luhn(d: &str) -> bool {
    let s: u32 = d
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let v = (b - b'0') as u32;
            if i % 2 == 0 { v } else { v * 2 / 10 + v * 2 % 10 }
        })
        .sum();
    s.is_multiple_of(10) && d.bytes().any(|b| b != b'0')
}
fn iban_ok(s: &str) -> bool {
    let r = format!("{}{}", &s[4..], &s[..4]);
    let mut m = 0u64;
    for c in r.chars() {
        let v = c.to_digit(36).unwrap_or(0) as u64;
        m = if v > 9 { (m * 100 + v) % 97 } else { (m * 10 + v) % 97 };
    }
    m == 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Letter;
    fn page(s: &str) -> PageText {
        PageText { chars: s.chars().map(|ch| Letter { ch, glyph: 0, a: 0., b: 1., rtl: false }).collect(), ..Default::default() }
    }
    #[test]
    fn words() {
        let t = page("The Café in Du-\nbai opens\nat nine. قَهْوَة");
        let find_s = |w: &str, whole: bool| -> Vec<String> {
            let q = Query { words: w.into(), whole, ..Default::default() };
            find(&t, &q).into_iter().map(|r| t.chars[r].iter().map(|c| c.ch).collect()).collect()
        };
        assert_eq!(find_s("cafe", false), ["Café"]);
        assert_eq!(find_s("dubai opens at", false), ["Du-\nbai opens\nat"]);
        assert_eq!(find_s("open", true), Vec::<String>::new());
        assert_eq!(find_s("قهوه", false).len(), 1);
        let f = Folded::new(&t);
        let q = Query { words: "cafe".into(), ..Default::default() };
        assert_eq!(f.count(&q), 1);
        assert_eq!(f.snippets(&q, 5)[0], ("The ".into(), "Café".into(), " in Dubai opens at nine. قَهْوَة".into()));
    }
    #[test]
    fn private_details() {
        let t = page("Write to jo.b@example.org or call +971 4 123 4567 by 24/12/2026. Card 4111 1111 1111 1111, IBAN GB82 WEST 1234 5698 7654 32, ID 784-1980-1234567-1. Total 1,250.00 on 3 March 2027.");
        let s = |p| -> Vec<String> { find_private(&t, p).into_iter().map(|r| t.chars[r].iter().map(|c| c.ch).collect()).collect() };
        assert_eq!(s(Private::Email), ["jo.b@example.org"]);
        assert_eq!(s(Private::Phone), ["+971 4 123 4567"]);
        assert_eq!(s(Private::Card), ["4111 1111 1111 1111"]);
        assert_eq!(s(Private::Iban), ["GB82 WEST 1234 5698 7654 32"]);
        assert_eq!(s(Private::EmiratesId), ["784-1980-1234567-1"]);
        assert_eq!(s(Private::Date), ["24/12/2026", "3 March 2027"]);
    }
}
