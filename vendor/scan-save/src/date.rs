//! Dates: today's for the file, and the ones that are written on a page.

/// A day and a time on the clock of this computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    /// Minutes ahead of Greenwich.
    pub ahead: i16,
}

impl Date {
    /// A day, if there is such a day.
    pub fn on(year: i32, month: u32, day: u32) -> Option<Self> {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let long = match month {
            2 => 28 + u32::from(leap),
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        ((1900..2100).contains(&year) && (1..=long).contains(&day)).then_some(Self { year, month: month as u8, day: day as u8, ..Default::default() })
    }

    #[cfg(unix)]
    pub fn now() -> Self {
        // SAFETY: both only write into the two values that belong to us.
        unsafe {
            let t = libc::time(std::ptr::null_mut());
            let mut l: libc::tm = std::mem::zeroed();
            libc::localtime_r(&t, &mut l);
            Self {
                year: l.tm_year + 1900,
                month: l.tm_mon as u8 + 1,
                day: l.tm_mday as u8,
                hour: l.tm_hour as u8,
                minute: l.tm_min as u8,
                second: l.tm_sec.min(59) as u8,
                ahead: (l.tm_gmtoff / 60) as i16,
            }
        }
    }

    #[cfg(windows)]
    pub fn now() -> Self {
        use windows::Win32::System::{SystemInformation::GetLocalTime, Time};
        // SAFETY: both only write into values that belong to us.
        let (l, ahead) = unsafe {
            let mut z = Time::TIME_ZONE_INFORMATION::default();
            // 1: winter time. 2: summer time.
            let extra = match Time::GetTimeZoneInformation(&mut z) {
                1 => z.StandardBias,
                2 => z.DaylightBias,
                _ => 0,
            };
            (GetLocalTime(), -(z.Bias + extra))
        };
        Self {
            year: l.wYear as i32,
            month: l.wMonth as u8,
            day: l.wDay as u8,
            hour: l.wHour as u8,
            minute: l.wMinute as u8,
            second: l.wSecond as u8,
            ahead: ahead as i16,
        }
    }

    /// 2026-12-24, which also sorts by date.
    pub fn short(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
    /// The way a PDF writes it, without the "D:" in front.
    pub(crate) fn pdf(&self) -> String {
        let a = self.ahead.unsigned_abs();
        let sign = if self.ahead < 0 { '-' } else { '+' };
        format!("{:04}{:02}{:02}{:02}{:02}{:02}{sign}{:02}'{:02}'", self.year, self.month, self.day, self.hour, self.minute, self.second, a / 60, a % 60)
    }
    pub(crate) fn xml(&self) -> String {
        let a = self.ahead.unsigned_abs();
        let sign = if self.ahead < 0 { '-' } else { '+' };
        format!("{}T{:02}:{:02}:{:02}{sign}{:02}:{:02}", self.short(), self.hour, self.minute, self.second, a / 60, a % 60)
    }
}

/// Arabic is written with or without some small signs. Without them words can be compared.
pub(crate) fn folded(word: &str) -> String {
    word.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => Some('ا'),
            'ى' => Some('ي'),
            'ة' => Some('ه'),
            '\u{640}' | '\u{64B}'..='\u{65F}' | '\u{670}' | '\u{200C}'..='\u{200F}' => None,
            c => Some(c),
        })
        .collect()
}

fn digit(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        '٠'..='٩' => Some(c as u32 - '٠' as u32),
        '۰'..='۹' => Some(c as u32 - '۰' as u32),
        _ => None,
    }
}

#[derive(Debug, PartialEq)]
enum Token {
    /// Its value and how many digits it has.
    Number(u32, usize),
    Word(String),
    Mark(char),
}
use Token::{Mark, Number, Word};

fn tokens(text: &str) -> Vec<Token> {
    let mut v: Vec<Token> = vec![];
    // Whether the last token may still grow.
    let mut open = false;
    for c in text.chars() {
        if let Some(d) = digit(c) {
            match v.last_mut() {
                Some(Number(n, k)) if open && *k < 9 => {
                    *n = *n * 10 + d;
                    *k += 1;
                }
                _ => v.push(Number(d, 1)),
            }
            open = true;
        } else if c.is_alphabetic() || matches!(c, '\u{640}'..='\u{65F}') {
            match v.last_mut() {
                Some(Word(w)) if open => w.push(c),
                _ => v.push(Word(c.into())),
            }
            open = true;
        } else {
            open = false;
            if !c.is_whitespace() || c == '\n' {
                v.push(Mark(c));
            }
        }
    }
    v.iter_mut().for_each(|t| {
        if let Word(w) = t {
            *w = folded(w);
        }
    });
    v
}

/// The month that a word names. Some Arabic months have two words; the second number says how many.
fn month(t: &[Token]) -> Option<(u32, usize)> {
    let Some(Word(w)) = t.first() else { return None };
    const ENGLISH: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    // As in Egypt and the Gulf, then as in Lebanon, Syria, Jordan and Iraq.
    const ARABIC: [&[&str]; 12] = [
        &["يناير"],
        &["فبراير", "شباط"],
        &["مارس", "اذار"],
        &["ابريل", "نيسان"],
        &["مايو", "ايار"],
        &["يونيو", "يونيه", "حزيران"],
        &["يوليو", "يوليه", "تموز"],
        &["اغسطس", "اب"],
        &["سبتمبر", "ايلول"],
        &["اكتوبر"],
        &["نوفمبر"],
        &["ديسمبر"],
    ];
    if let Some(i) = ENGLISH.iter().position(|m| w == m || w.len() == 3 && m.starts_with(w.as_str()) || w == "sept" && *m == "september") {
        return Some((i as u32 + 1, 1));
    }
    if let Some(i) = ARABIC.iter().position(|m| m.contains(&w.as_str())) {
        return Some((i as u32 + 1, 1));
    }
    let Some(Word(second)) = t.get(1) else { return None };
    match (w.as_str(), second.as_str()) {
        ("كانون", "الثاني") => Some((1, 2)),
        ("تشرين", "الاول") => Some((10, 2)),
        ("تشرين", "الثاني") => Some((11, 2)),
        ("كانون", "الاول") => Some((12, 2)),
        _ => None,
    }
}

/// A year of two or four digits.
fn year(t: Option<&Token>) -> Option<i32> {
    match t {
        Some(Number(y, 4)) => Some(*y as i32),
        Some(Number(y, 2)) => Some(*y as i32 + if *y < 70 { 2000 } else { 1900 }),
        _ => None,
    }
}

/// One date at the start of the tokens, and how many of them it takes.
fn first(t: &[Token]) -> Option<(Date, usize)> {
    // 24/12/2026, 24.12.26, 2026-12-24
    if let [Number(a, an), Mark(m), Number(b, bn), Mark(n), Number(c, cn), ..] = t
        && m == n
        && matches!(m, '/' | '-' | '.' | '–' | '،')
        && *bn < 3
    {
        // More numbers in the same row: not a date.
        if let (Some(Mark(k)), Some(Number(..))) = (t.get(5), t.get(6))
            && k == m
        {
            return None;
        }
        if *an == 4 && *cn < 3 {
            return Some((Date::on(*a as i32, *b, *c)?, 5));
        }
        if *an < 3 && (*cn == 4 || *cn == 2) {
            let y = year(t.get(4))?;
            // The day comes first, except where that cannot be.
            return Some((Date::on(y, *b, *a).or_else(|| Date::on(y, *a, *b))?, 5));
        }
    }
    let skip = |mut i: usize, words: &[&str], marks: &str| {
        while match t.get(i) {
            Some(Word(w)) => words.contains(&w.as_str()),
            Some(Mark(m)) => marks.contains(*m),
            _ => false,
        } {
            i += 1;
        }
        i
    };
    const TH: [&str; 6] = ["st", "nd", "rd", "th", "of", "من"];
    // 24th of December, 2026
    if let Number(d, 1..=2) = t.first()? {
        let i = skip(1, &TH, ".-/");
        if let Some((m, n)) = month(t.get(i..)?) {
            let i = skip(i + n, &[], ".-/,،'’");
            // "24 December 15:30" has no year.
            if !matches!(t.get(i + 1), Some(Mark(':'))) {
                return Some((Date::on(year(t.get(i))?, m, *d)?, i + 1));
            }
        }
        return None;
    }
    // December 24th, 2026
    let (m, n) = month(t)?;
    let i = skip(n, &[], ".");
    let Some(Number(d, 1..=2)) = t.get(i) else { return None };
    let i = skip(i + 1, &TH, ".,،");
    let Some(Number(y, 4)) = t.get(i) else { return None };
    Some((Date::on(*y as i32, m, *d)?, i + 1))
}

/// The dates in a text, in the order they are written. English and Arabic, in words or in numbers. When
/// 3/4/2027 could mean two days, the first number is taken as the day.
pub fn dates(text: &str) -> Vec<Date> {
    let t = tokens(text);
    let mut v = vec![];
    let mut i = 0;
    while i < t.len() {
        // "1.24/12/2026" and the like: the middle of a longer row of numbers.
        let inside = i > 1 && matches!((&t[i - 2], &t[i - 1], &t[i]), (Number(..), Mark('/' | '-' | '.'), Number(..)));
        match first(&t[i..]).filter(|_| !inside) {
            Some((d, n)) => {
                v.push(d);
                i += n;
            }
            None => i += 1,
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(t: &str) -> Vec<String> {
        dates(t).iter().map(Date::short).collect()
    }

    #[test]
    fn many_ways_to_write_a_day() {
        for t in [
            "24 December 2026",
            "Date: 24 Dec 2026",
            "24th of December, 2026",
            "December 24, 2026",
            "Dec. 24th, 2026",
            "24-Dec-26",
            "24.12.2026",
            "24/12/26",
            "12/24/2026",
            "2026-12-24",
            "24 / 12 / 2026",
            "٢٤ ديسمبر ٢٠٢٦",
            "٢٤/١٢/٢٠٢٦",
            "24 كانون الأول 2026",
            "Dubai, 24 DECEMBER 2026 at 9:30",
        ] {
            assert_eq!(all(t), ["2026-12-24"], "{t}");
        }
        assert_eq!(all("3/4/2027 and 5 أغسطس 2027"), ["2027-04-03", "2027-08-05"]);
        assert_eq!(all("7 May 2026, 1 Sept 2026"), ["2026-05-07", "2026-09-01"]);
    }

    #[test]
    fn what_is_no_date() {
        for t in ["30 February 2026", "31/6/2026", "192.168.1.20", "1.2.26.4", "24 December 15:30", "Tel. 04 123 45 67", "order 4744", "24 December\n12 boxes", "may 24 people", "99999999999999999999/1/2", ""] {
            assert!(all(t).is_empty(), "{t}: {:?}", all(t));
        }
        assert_eq!(all("29.2.2024 29.2.2023"), ["2024-02-29"]);
    }

    #[test]
    fn written_for_files() {
        let d = Date { year: 2026, month: 12, day: 24, hour: 9, minute: 5, second: 7, ahead: 240 };
        assert_eq!((d.pdf().as_str(), d.xml().as_str()), ("20261224090507+04'00'", "2026-12-24T09:05:07+04:00"));
        assert_eq!(Date { ahead: -210, ..d }.xml(), "2026-12-24T09:05:07-03:30");
        let n = Date::now();
        assert!(Date::on(n.year, n.month as u32, n.day as u32).is_some() && n.year >= 2026 && n.hour < 24 && n.ahead.abs() <= 14 * 60);
    }
}
