//! The small programs that forms use to format, check and add up. Not a general script engine:
//! it knows the functions Acrobat offers in its own dialogs, and plain sums.

use crate::forms::Form;

/// The name and arguments of the first call to a function whose name starts with `AF`.
fn call(s: &str) -> Option<(String, Vec<String>)> {
    let i = s.find("AF")?;
    let r = &s[i..];
    let p = r.find('(')?;
    let name = r[..p].trim().to_string();
    let mut args = vec![];
    let mut cur = String::new();
    let mut depth = 1;
    let mut quote = None;
    let mut was_text = false;
    let mut it = r[p + 1..].chars();
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                if let Some(n) = it.next() {
                    if n == 'u' {
                        let h: String = it.by_ref().take(4).collect();
                        cur.extend(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32));
                    } else {
                        cur.push(n);
                    }
                }
            }
            (Some(q), c) if c == q => {
                quote = None;
                if depth > 1 {
                    cur.push('\u{1}');
                }
            }
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                was_text = true;
            }
            (None, '(' | '[') => {
                depth += 1;
                cur.clear();
            }
            (None, ')' | ']') => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            (None, ',') if depth == 1 => {
                args.push(if was_text { std::mem::take(&mut cur) } else { std::mem::take(&mut cur).trim().to_string() });
                was_text = false;
            }
            (None, ',') => {}
            (None, c) if c.is_whitespace() => {}
            (None, c) => cur.push(c),
        }
    }
    if !cur.is_empty() || was_text {
        args.push(cur);
    }
    Some((name, args))
}

/// A number typed by a person: `1,234.50`, `1.234,5`, `(12)`, `AED 5`, `5%`.
pub fn number(s: &str) -> Option<f64> {
    let t = s.trim();
    let neg = t.starts_with('-') || t.starts_with('(') && t.ends_with(')') || t.ends_with('-');
    let mut d: String = t.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).collect();
    if !d.contains(|c: char| c.is_ascii_digit()) {
        // Arabic digits.
        d = t
            .chars()
            .filter_map(|c| match c {
                '٠'..='٩' => char::from_digit(c as u32 - '٠' as u32, 10),
                '٫' => Some('.'),
                _ => None,
            })
            .collect();
        if d.is_empty() {
            return None;
        }
    }
    let (dot, comma) = (d.rfind('.'), d.rfind(','));
    let clean: String = match (dot, comma) {
        (Some(a), Some(b)) if a > b => d.replace(',', ""),
        (Some(_), Some(_)) => d.replace('.', "").replace(',', "."),
        (None, Some(b)) if d.matches(',').count() == 1 && d.len() - b - 1 != 3 => d.replace(',', "."),
        (None, Some(_)) => d.replace(',', ""),
        _ if d.matches('.').count() > 1 => d.replace('.', ""),
        _ => d,
    };
    let v: f64 = clean.parse().ok()?;
    Some(if neg { -v } else { v })
}

/// The value as it should be stored, or None when it is not allowed.
pub fn accept(key: &str, check: &str, v: &str) -> Result<String, String> {
    if v.trim().is_empty() {
        return Ok(String::new());
    }
    if let Some((n, a)) = call(key) {
        match n.as_str() {
            "AFNumber_Keystroke" | "AFPercent_Keystroke" => {
                let Some(x) = number(v) else { return Err("This field takes a number.".into()) };
                let out = if n == "AFPercent_Keystroke" && v.contains('%') { x / 100. } else { x };
                range(check, out)?;
                return Ok(plain(out));
            }
            "AFDate_KeystrokeEx" | "AFDate_Keystroke" => {
                let f = date_format(&a);
                let Some(d) = read_day(v, &f) else { return Err(format!("This field takes a date, like {f}.")) };
                return Ok(show_day(d, &f));
            }
            "AFSpecial_Keystroke" => {
                let digits: String = v.chars().filter(char::is_ascii_digit).collect();
                let want: &[usize] = match a.first().map(String::as_str) {
                    Some("0") => &[5],
                    Some("1") => &[9],
                    Some("2") => &[7, 10],
                    _ => &[9],
                };
                return if want.contains(&digits.len()) { Ok(digits) } else { Err(format!("This field takes {} digits.", want[want.len() - 1])) };
            }
            _ => {}
        }
    }
    if let Some(x) = number(v) {
        range(check, x)?;
    }
    Ok(v.to_string())
}

fn range(check: &str, x: f64) -> Result<(), String> {
    let Some((n, a)) = call(check).filter(|c| c.0 == "AFRange_Validate") else { return Ok(()) };
    let _ = n;
    let on = |i: usize| a.get(i).is_some_and(|s| s == "true");
    let val = |i: usize| a.get(i).and_then(|s| number(s)).unwrap_or(0.);
    let (lo, hi) = (val(1), val(3));
    if on(0) && x < lo || on(2) && x > hi {
        return Err(match (on(0), on(2)) {
            (true, true) => format!("This must be between {} and {}.", plain(lo), plain(hi)),
            (true, false) => format!("This must be {} or more.", plain(lo)),
            _ => format!("This must be {} or less.", plain(hi)),
        });
    }
    Ok(())
}

pub fn plain(v: f64) -> String {
    let r = (v * 1e9).round() / 1e9;
    format!("{r}")
}

/// Group and round a number. `style`: 0 `1,234.56`, 1 `1234.56`, 2 `1.234,56`, 3 `1234,56`, 4 `1'234.56`.
pub fn group(v: f64, dec: usize, style: i64) -> String {
    let s = format!("{:.dec$}", v.abs());
    let (int, frac) = s.split_once('.').map_or((s.as_str(), ""), |p| p);
    let sep = match style {
        0 => ",",
        2 => ".",
        4 => "'",
        _ => "",
    };
    let mut o = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            o += sep;
        }
        o.push(c);
    }
    if dec > 0 {
        o.push(if matches!(style, 2 | 3) { ',' } else { '.' });
        o += frac;
    }
    o
}

/// Show a stored value the way the field asks. True when it should be red.
pub fn format(script: &str, v: &str) -> (String, bool) {
    if script.is_empty() || v.trim().is_empty() {
        return (v.to_string(), false);
    }
    let Some((n, a)) = call(script) else { return (v.to_string(), false) };
    let int = |i: usize| a.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.) as i64;
    let word = |i: usize| a.get(i).cloned().unwrap_or_default();
    match n.as_str() {
        "AFNumber_Format" => {
            let Some(x) = number(v) else { return (v.to_string(), false) };
            let dec = int(0).clamp(0, 12) as usize;
            let mut s = group(x, dec, int(1));
            let minus = x < 0. && s.contains(|c: char| ('1'..='9').contains(&c));
            let cur = word(4);
            s = if word(5) == "true" { format!("{cur}{s}") } else { format!("{s}{cur}") };
            let neg = int(2);
            if minus {
                s = match neg {
                    0 => format!("-{s}"),
                    1 => s,
                    _ => format!("({s})"),
                };
            }
            (s, minus && matches!(neg, 1 | 3))
        }
        "AFPercent_Format" => {
            let Some(x) = number(v) else { return (v.to_string(), false) };
            (format!("{}{}%", if x < 0. { "-" } else { "" }, group(x * 100., int(0).clamp(0, 12) as usize, int(1))), false)
        }
        "AFDate_FormatEx" | "AFDate_Format" => {
            let f = date_format(&a);
            (read_day(v, &f).map_or_else(|| v.to_string(), |d| show_day(d, &f)), false)
        }
        "AFSpecial_Format" => {
            let d: String = v.chars().filter(char::is_ascii_digit).collect();
            let s = match (int(0), d.len()) {
                (1, 9) => format!("{}-{}", &d[..5], &d[5..]),
                (2, 10) => format!("({}) {}-{}", &d[..3], &d[3..6], &d[6..]),
                (2, 7) => format!("{}-{}", &d[..3], &d[3..]),
                (3, 9) => format!("{}-{}-{}", &d[..3], &d[3..5], &d[5..]),
                _ => v.to_string(),
            };
            (s, false)
        }
        _ => (v.to_string(), false),
    }
}

const FORMATS: [&str; 14] = [
    "m/d", "m/d/yy", "mm/dd/yy", "mm/yy", "d-mmm", "d-mmm-yy", "dd-mmm-yy", "yy-mm-dd", "mmm-yy", "mmmm-yy", "mmm d, yyyy",
    "mmmm d, yyyy", "m/d/yy h:MM tt", "m/d/yy HH:MM",
];
fn date_format(a: &[String]) -> String {
    match a.first() {
        Some(s) => s.parse::<usize>().ok().and_then(|i| FORMATS.get(i)).map_or_else(|| s.clone(), |f| (*f).to_string()),
        None => "dd/mm/yyyy".into(),
    }
}

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];

/// Read a day as typed, going by the order of the format: day, month, year.
pub fn read_day(s: &str, f: &str) -> Option<(i64, u32, u32)> {
    let mut nums = vec![];
    let mut month = None;
    for w in s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if let Ok(n) = w.parse::<i64>() {
            nums.push((n, w.len()));
        } else if w.len() >= 3 {
            let w = w.to_lowercase();
            month = month.or(MONTHS.iter().position(|m| m.to_lowercase().starts_with(&w)).map(|m| m as u32 + 1));
        }
    }
    // Eight digits without separators.
    if nums.len() == 1 && nums[0].1 == 8 {
        let n = nums[0].0;
        nums = if f.starts_with('y') { vec![(n / 10000, 4), (n / 100 % 100, 2), (n % 100, 2)] } else { vec![(n / 1_000_000, 2), (n / 10000 % 100, 2), (n % 10000, 4)] };
    }
    let mut order: Vec<char> = vec![];
    for c in f.chars().take_while(|c| *c != 'h' && *c != 'H') {
        if matches!(c, 'd' | 'm' | 'y') && order.last() != Some(&c) {
            order.push(c);
        }
    }
    if month.is_some() {
        order.retain(|c| *c != 'm');
    }
    if nums.first().is_some_and(|n| n.1 == 4) {
        order = if month.is_some() { vec!['y', 'd'] } else { vec!['y', 'm', 'd'] };
    }
    let (mut y, mut m, mut d) = (None, month, None);
    for (c, (n, _)) in order.iter().zip(&nums) {
        match c {
            'y' => y = Some(*n),
            'm' => m = Some(*n as u32),
            _ => d = Some(*n as u32),
        }
    }
    let now = crate::civil(crate::unix_time());
    let mut y = y.unwrap_or(now.0);
    if y < 100 {
        y += if y < 50 { 2000 } else { 1900 };
    }
    let (m, d) = (m?, d.unwrap_or(1));
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let last = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    ((1..=12).contains(&m) && d >= 1 && d <= last[m as usize - 1]).then_some((y, m, d))
}

pub fn show_day((y, m, d): (i64, u32, u32), f: &str) -> String {
    let mut o = String::new();
    let c: Vec<char> = f.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let n = c[i..].iter().take_while(|x| **x == c[i]).count();
        let mon = MONTHS[(m as usize - 1).min(11)];
        match (c[i], n) {
            ('d', 1) => o += &d.to_string(),
            ('d', _) => o += &format!("{d:02}"),
            ('m', 1) => o += &m.to_string(),
            ('m', 2) => o += &format!("{m:02}"),
            ('m', 3) => o += &mon[..3],
            ('m', _) => o += mon,
            ('y', 1 | 2) => o += &format!("{:02}", y % 100),
            ('y', _) => o += &format!("{y:04}"),
            ('h' | 'H' | 'M' | 's' | 't', _) => {}
            (x, n) => (0..n).for_each(|_| o.push(x)),
        }
        i += n;
    }
    o.trim_end_matches([' ', ':']).to_string()
}

/// Work out a field from others. None when there is nothing to do, or it is beyond us.
pub fn run(script: &str, form: &Form) -> Option<String> {
    if script.trim().is_empty() {
        return None;
    }
    if let Some((n, a)) = call(script).filter(|c| c.0 == "AFSimple_Calculate") {
        let _ = n;
        let kind = a.first()?.clone();
        let names: Vec<String> = a
            .iter()
            .skip(1)
            .flat_map(|s| s.split(['\u{1}', ',']).map(|s| s.trim().to_string()).collect::<Vec<_>>())
            .filter(|s| !s.is_empty())
            .collect();
        // A name can stand for a whole group.
        let mut v = vec![];
        for i in names.iter().flat_map(|n| form.under(n)) {
            if let Some(x) = number(form.fields[i].text()) {
                v.push(x);
            } else if kind == "PRD" {
                v.push(0.);
            }
        }
        if v.is_empty() {
            return Some(String::new());
        }
        let r = match kind.as_str() {
            "SUM" => v.iter().sum(),
            "PRD" => v.iter().product(),
            "AVG" => v.iter().sum::<f64>() / v.len() as f64,
            "MIN" => v.iter().copied().fold(f64::MAX, f64::min),
            "MAX" => v.iter().copied().fold(f64::MIN, f64::max),
            _ => return None,
        };
        return Some(plain(r));
    }
    let look = |n: &str| form.find(n).map(|i| number(form.fields[i].text()).unwrap_or(0.));
    if let (Some(a), Some(b)) = (script.find("BVCALC"), script.find("EVCALC")) {
        return Sum::new(script.get(a + 6..b)?, true, &look).whole().map(shown);
    }
    let t = script.trim().trim_end_matches(';');
    let t = t.strip_prefix("event.value")?.trim_start().strip_prefix('=')?;
    if t.contains([';', '{']) {
        return None;
    }
    Sum::new(t, false, &look).whole().map(shown)
}

fn shown(v: f64) -> String {
    if v.is_finite() { plain(v) } else { String::new() }
}

/// Works out sums such as `net * 0.05 + (fee - 10)`.
struct Sum<'a> {
    c: Vec<char>,
    at: usize,
    /// Field names stand by themselves; otherwise as `getField("name").value`.
    bare: bool,
    look: &'a dyn Fn(&str) -> Option<f64>,
}

impl<'a> Sum<'a> {
    fn new(s: &str, bare: bool, look: &'a dyn Fn(&str) -> Option<f64>) -> Self {
        Self { c: s.chars().collect(), at: 0, bare, look }
    }
    fn skip(&mut self) {
        while self.c.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }
    fn eat(&mut self, c: char) -> bool {
        self.skip();
        let y = self.c.get(self.at) == Some(&c);
        self.at += y as usize;
        y
    }
    fn whole(mut self) -> Option<f64> {
        let v = self.sum()?;
        self.skip();
        (self.at == self.c.len()).then_some(v)
    }
    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat('+') {
                v += self.product()?;
            } else if self.eat('-') {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }
    fn product(&mut self) -> Option<f64> {
        let mut v = self.one()?;
        loop {
            if self.eat('*') {
                v *= self.one()?;
            } else if self.eat('/') {
                v /= self.one()?;
            } else {
                return Some(v);
            }
        }
    }
    fn one(&mut self) -> Option<f64> {
        if self.eat('-') {
            return self.one().map(|v| -v);
        }
        if self.eat('+') {
            return self.one();
        }
        if self.eat('(') {
            let v = self.sum()?;
            return self.eat(')').then_some(v);
        }
        self.skip();
        let first = *self.c.get(self.at)?;
        if first.is_ascii_digit() || first == '.' {
            let s: String = self.c[self.at..].iter().take_while(|c| c.is_ascii_digit() || **c == '.').collect();
            self.at += s.len();
            return s.parse().ok();
        }
        let mut n = String::new();
        while let Some(&c) = self.c.get(self.at) {
            if c == '\\' && self.bare {
                n.extend(self.c.get(self.at + 1));
                self.at += 2;
            } else if c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '$') {
                n.push(c);
                self.at += 1;
            } else {
                break;
            }
        }
        if self.bare {
            return (self.look)(&n);
        }
        match n.as_str() {
            "AFMakeNumber" | "Number" | "parseFloat" | "Math.abs" | "Math.round" | "Math.floor" | "Math.ceil" => {
                if !self.eat('(') {
                    return None;
                }
                let v = self.sum()?;
                self.eat(')').then(|| match n.as_str() {
                    "Math.abs" => v.abs(),
                    "Math.round" => (v + 0.5).floor(),
                    "Math.floor" => v.floor(),
                    "Math.ceil" => v.ceil(),
                    _ => v,
                })
            }
            "getField" | "this.getField" => {
                if !self.eat('(') {
                    return None;
                }
                self.skip();
                let q = *self.c.get(self.at).filter(|c| matches!(c, '"' | '\''))?;
                self.at += 1;
                let s: String = self.c[self.at..].iter().take_while(|c| **c != q).collect();
                self.at += s.chars().count() + 1;
                if !self.eat(')') {
                    return None;
                }
                let tail: String = self.c[self.at..].iter().take_while(|c| c.is_alphabetic() || **c == '.').collect();
                self.at += tail.len();
                matches!(tail.as_str(), ".value" | ".valueAsString").then(|| (self.look)(&s)).flatten()
            }
            _ => None,
        }
    }
}

// ---- The same as choices for a dialog, and back to small programs that Acrobat runs too --

/// How a value is written.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Shape {
    #[default]
    Plain,
    /// Decimals; which marks (as for `group`); how less than nothing looks (0 a minus, 1 red, 2 brackets, 3 both);
    /// a unit, and whether it stands in front.
    Number { dec: u8, style: u8, minus: u8, unit: String, before: bool },
    Percent { dec: u8, style: u8 },
    Date(String),
    /// American: 0 zip code, 1 long zip code, 2 telephone, 3 social security number.
    Special(u8),
    /// Something written by hand, which is left alone.
    Own,
}

/// A text as it stands in a program.
fn quoted(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            c if (' '..='~').contains(&c) => o.push(c),
            c => {
                let mut b = [0; 2];
                for u in c.encode_utf16(&mut b) {
                    o += &format!("\\u{u:04x}");
                }
            }
        }
    }
    o.push('"');
    o
}

impl Shape {
    pub fn read(format: &str) -> Self {
        if format.trim().is_empty() {
            return Self::Plain;
        }
        let Some((n, a)) = call(format) else { return Self::Own };
        let int = |i: usize| a.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.).clamp(0., 12.) as u8;
        match n.as_str() {
            "AFNumber_Format" => Self::Number { dec: int(0), style: int(1), minus: int(2), unit: a.get(4).cloned().unwrap_or_default(), before: a.get(5).is_some_and(|s| s == "true") },
            "AFPercent_Format" => Self::Percent { dec: int(0), style: int(1) },
            "AFDate_FormatEx" | "AFDate_Format" => Self::Date(date_format(&a)),
            "AFSpecial_Format" => Self::Special(int(0).min(3)),
            _ => Self::Own,
        }
    }
    pub fn write(&self, s: &mut crate::forms::Scripts) {
        let (name, args) = match self {
            Self::Own => return,
            Self::Plain => {
                s.format.clear();
                s.key.clear();
                return;
            }
            Self::Number { dec, style, minus, unit, before } => ("AFNumber", format!("{dec}, {style}, {minus}, 0, {}, {before}", quoted(unit))),
            Self::Percent { dec, style } => ("AFPercent", format!("{dec}, {style}")),
            Self::Date(f) => {
                s.format = format!("AFDate_FormatEx({});", quoted(f));
                s.key = format!("AFDate_KeystrokeEx({});", quoted(f));
                return;
            }
            Self::Special(k) => ("AFSpecial", k.to_string()),
        };
        s.format = format!("{name}_Format({args});");
        s.key = format!("{name}_Keystroke({args});");
    }
}

/// What a field works out by itself.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Adds {
    #[default]
    Nothing,
    /// `SUM`, `PRD`, `AVG`, `MIN` or `MAX` of these fields.
    Of(String, Vec<String>),
    /// A sum such as `net * 0.05`, with field names as they are and `\\` before spaces in them.
    Sum(String),
    Own,
}

impl Adds {
    pub fn read(script: &str) -> Self {
        if script.trim().is_empty() {
            return Self::Nothing;
        }
        if let (Some(a), Some(b)) = (script.find("BVCALC"), script.find("EVCALC")) {
            return Self::Sum(script.get(a + 6..b).unwrap_or("").trim().to_string());
        }
        match call(script) {
            Some((n, a)) if n == "AFSimple_Calculate" && !a.is_empty() => {
                let v = a.iter().skip(1).flat_map(|s| s.split(['\u{1}', ',']).map(|s| s.trim().to_string()).collect::<Vec<_>>()).filter(|s| !s.is_empty());
                Self::Of(a[0].clone(), v.collect())
            }
            _ => Self::Own,
        }
    }
    pub fn write(&self, s: &mut crate::forms::Scripts) {
        s.calc = match self {
            Self::Own => return,
            Self::Nothing => String::new(),
            Self::Of(k, v) => format!("AFSimple_Calculate({}, new Array({}));", quoted(k), v.iter().map(|n| quoted(n)).collect::<Vec<_>>().join(", ")),
            Self::Sum(t) if t.trim().is_empty() => String::new(),
            Self::Sum(t) => format!("/** BVCALC {} EVCALC **/ event.value={};", t.trim(), as_program(t)),
        };
    }
}

/// `net * 0.05` as the program Acrobat runs.
fn as_program(t: &str) -> String {
    let c: Vec<char> = t.trim().chars().collect();
    let mut o = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i].is_ascii_digit() || !(c[i].is_alphabetic() || matches!(c[i], '_' | '\\' | '#' | '$')) {
            // A whole number, so that `2e` is not read as a name.
            let from = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            i = i.max(from + 1);
            o.extend(&c[from..i]);
            continue;
        }
        let mut n = String::new();
        while i < c.len() {
            if c[i] == '\\' {
                n.extend(c.get(i + 1));
                i += 2;
            } else if c[i].is_alphanumeric() || matches!(c[i], '_' | '.' | '#' | '$') {
                n.push(c[i]);
                i += 1;
            } else {
                break;
            }
        }
        o += &format!("AFMakeNumber(getField({}).value)", quoted(&n));
    }
    o
}

/// A field name as it stands in a sum.
pub fn in_sum(name: &str) -> String {
    name.chars().flat_map(|c| (!(c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '$'))).then_some('\\').into_iter().chain([c])).collect()
}

/// What such a sum gives now; an error says what is wrong with it.
pub fn try_sum(t: &str, form: &Form) -> Result<String, String> {
    let missing = std::cell::RefCell::new(None);
    let look = |n: &str| match form.find(n) {
        Some(i) => Some(number(form.fields[i].text()).unwrap_or(0.)),
        None => {
            missing.borrow_mut().get_or_insert_with(|| n.to_string());
            None
        }
    };
    match Sum::new(t, true, &look).whole() {
        Some(v) => Ok(shown(v)),
        None => Err(match missing.into_inner() {
            Some(n) if !n.is_empty() => format!("There is no field called “{n}”."),
            _ => "This is not a sum that can be worked out. Use field names, numbers, + - * / and brackets.".into(),
        }),
    }
}

/// The least and the most a number may be.
pub fn limits(check: &str) -> (Option<f64>, Option<f64>) {
    let Some((_, a)) = call(check).filter(|c| c.0 == "AFRange_Validate") else { return (None, None) };
    let v = |i: usize| a.get(i).filter(|s| *s == "true").and_then(|_| a.get(i + 1)).and_then(|s| number(s));
    (v(0), v(2))
}
pub fn write_limits(l: (Option<f64>, Option<f64>)) -> String {
    if l == (None, None) {
        return String::new();
    }
    let p = |v: Option<f64>| format!("{}, {}", v.is_some(), v.map_or("0".into(), plain));
    format!("AFRange_Validate({}, {});", p(l.0), p(l.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choices_there_and_back() {
        use crate::forms::Scripts;
        let mut s = Scripts::default();
        for shape in [
            Shape::Plain,
            Shape::Number { dec: 2, style: 0, minus: 2, unit: " د.إ".into(), before: false },
            Shape::Percent { dec: 1, style: 3 },
            Shape::Date("dd/mm/yyyy".into()),
            Shape::Special(2),
        ] {
            shape.write(&mut s);
            assert_eq!(Shape::read(&s.format), shape, "{}", s.format);
        }
        Shape::Number { dec: 2, style: 0, minus: 0, unit: "\"AED\" ".into(), before: true }.write(&mut s);
        assert_eq!(format(&s.format, "1500").0, "\"AED\" 1,500.00");
        for a in [Adds::Nothing, Adds::Of("SUM".into(), vec!["a".into(), "my fee".into()]), Adds::Sum("net * 0.05 + my\\ fee".into())] {
            a.write(&mut s);
            assert_eq!(Adds::read(&s.calc), a, "{}", s.calc);
        }
        assert!(s.calc.contains("event.value=AFMakeNumber(getField(\"net\").value) * 0.05 + AFMakeNumber(getField(\"my fee\").value);"), "{}", s.calc);
        assert_eq!(limits(&write_limits((Some(-1.5), None))), (Some(-1.5), None));
        assert_eq!(limits(&write_limits((None, Some(100.)))), (None, Some(100.)));
        assert_eq!(in_sum("my fee"), "my\\ fee");
        assert!(try_sum("nothing * 2", &Form::default()).unwrap_err().contains("“nothing”"));
        assert_eq!(try_sum("(2 + 3) * 4", &Form::default()), Ok("20".into()));
    }
    #[test]
    fn numbers_and_dates() {
        for (s, v) in [("1,234.50", 1234.5), ("1.234,5", 1234.5), ("(12)", -12.), ("AED 5", 5.), ("1,5", 1.5), ("1,500", 1500.), ("١٢٫٥", 12.5)] {
            assert_eq!(number(s), Some(v), "{s}");
        }
        assert_eq!(format("AFNumber_Format(2, 0, 2, 0, \"$\", true);", "-1234.5"), ("($1,234.50)".into(), false));
        assert_eq!(format("AFNumber_Format(0, 2, 0, 0, \" \\u20ac\", false);", "1234567").0, "1.234.567 €");
        assert_eq!(format("AFPercent_Format(1, 0);", "0.052").0, "5.2%");
        assert_eq!(format("AFDate_FormatEx(\"dd mmm yyyy\");", "24/12/26").0, "24 Dec 2026");
        assert_eq!(accept("AFDate_KeystrokeEx(\"dd/mm/yyyy\");", "", "3 feb 2027"), Ok("03/02/2027".into()));
        assert!(accept("AFDate_KeystrokeEx(\"dd/mm/yyyy\");", "", "31/02/2027").is_err());
        assert!(accept("AFNumber_Keystroke(2, 0, 0, 0, \"\", true);", "AFRange_Validate(true, 0, true, 100);", "101").is_err());
    }
    #[test]
    fn sums() {
        let look = |n: &str| match n {
            "net" => Some(200.),
            "my fee" => Some(10.),
            _ => None,
        };
        assert_eq!(Sum::new(" net * 0.05 + (my\\ fee - 4) / 2 ", true, &look).whole(), Some(13.));
        assert_eq!(Sum::new("this.getField(\"net\").value * 2 - Math.round(1.4)", false, &look).whole(), Some(399.));
        assert_eq!(Sum::new("app.alert(1)", false, &look).whole(), None);
    }
}
