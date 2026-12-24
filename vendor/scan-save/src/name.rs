//! A sensible name for a file, from the words on the page: "2027-01-29 Greenfield Office Supplies
//! Invoice 29360". It only suggests; people can change it.

use crate::Date;
use crate::date::{dates, folded};
use scan_engine::{Line, Reading};

/// Longer names are cut between two words.
const LONGEST: usize = 90;

/// Kinds of papers that people look for by that word. The longer ones first.
const KINDS: [&str; 46] = [
    "tax invoice", "invoice", "delivery note", "purchase order", "bank statement", "account statement", "statement of account", "statement", "credit note", "payslip", "receipt", "quotation", "estimate",
    "tenancy contract", "contract", "lease agreement", "agreement", "certificate of birth", "birth certificate", "certificate", "prescription", "insurance policy", "warranty", "guarantee", "boarding pass",
    "application form", "medical report", "report", "minutes of meeting", "minutes", "timetable", "menu", "recipe", "curriculum vitae",
    "فاتورة ضريبية", "فاتورة", "إيصال", "سند قبض", "كشف حساب", "عقد إيجار", "عقد", "شهادة ميلاد", "شهادة", "عرض سعر", "وصفة طبية", "تقرير",
];

fn letters(t: &str) -> usize {
    t.chars().filter(|c| c.is_alphabetic()).count()
}
fn digits(t: &str) -> usize {
    t.chars().filter(|c| c.is_numeric()).count()
}

/// A line of the page with what matters for choosing.
struct Row<'a> {
    line: &'a Line,
    text: String,
    /// Without the signs that differ from writer to writer, in small letters.
    plain: String,
    tall: f32,
}

/// The rest of a line after one of these words and a colon or a dot.
fn after<'a>(text: &'a str, words: &[&str]) -> Option<&'a str> {
    let (first, rest) = text.split_once(':').or_else(|| text.split_once('.').filter(|(f, _)| f.chars().count() < 4))?;
    let first = folded(first.trim());
    (words.iter().any(|w| folded(w) == first) && letters(rest) > 2).then(|| rest.trim())
}

/// Addresses, telephone numbers, dates and the like, which say little in a file name.
fn dull(r: &Row) -> bool {
    let t = &r.plain;
    letters(t) < 3
        || digits(t) * 2 > letters(t)
        || t.contains('@')
        || t.contains("www.")
        || t.contains("http")
        || !dates(&r.text).is_empty()
        || ["tel", "phone", "fax", "mobile", "email", "e-mail", "page", "dear", "to whom", "date", "p.o. box", "po box", "vat", "trn", "هاتف", "فاكس", "صفحه", "تاريخ", "التاريخ", "ص.ب", "السيد", "السيده"].iter().any(|w| starts(t, w))
}

/// Whether a text starts with these words, and not only with letters that look like them.
fn starts(t: &str, words: &str) -> bool {
    t.strip_prefix(words).is_some_and(|r| !r.starts_with(char::is_alphabetic))
}

/// "CORNER BAKERY LLC" becomes "Corner Bakery LLC".
fn calm(t: &str) -> String {
    if letters(t) < 5 || t.chars().any(char::is_lowercase) || !t.chars().any(char::is_uppercase) {
        return t.to_string();
    }
    const STAY: [&str; 16] = ["LLC", "FZE", "FZCO", "FZ", "UAE", "USA", "UK", "EU", "PLC", "PJSC", "DMCC", "DIFC", "NHS", "AG", "II", "III"];
    const SMALL: [&str; 9] = ["OF", "AND", "THE", "FOR", "IN", "ON", "AT", "TO", "BY"];
    let word = |(i, w): (usize, &str)| {
        let bare: String = w.chars().filter(|c| c.is_alphabetic()).collect();
        // No vowel: a name made of first letters.
        if STAY.contains(&bare.as_str()) || w.contains('.') && w.len() > 2 && !w.ends_with('.') || !bare.contains(['A', 'E', 'I', 'O', 'U', 'Y', 'Ä', 'Ö', 'Ü', 'É']) && bare != "LTD" && bare != "MR" && bare != "MRS" && bare != "ST" {
            return w.to_string();
        }
        if i > 0 && SMALL.contains(&bare.as_str()) {
            return w.to_lowercase();
        }
        let mut up = true;
        w.chars()
            .flat_map(|c| {
                let c: Vec<char> = if up || !c.is_alphabetic() { vec![c] } else { c.to_lowercase().collect() };
                up = !c[0].is_alphabetic() && c[0] != '\'' && c[0] != '’';
                c
            })
            .collect()
    };
    t.split_whitespace().enumerate().map(word).collect::<Vec<_>>().join(" ")
}

/// Only what every computer accepts in the name of a file. Never empty.
pub fn safe(name: &str) -> String {
    let mut s = String::new();
    let mut gap = false;
    for c in name.chars() {
        let c = match c {
            '/' | '\\' | '|' => '-',
            ':' | '*' | '?' | '"' | '<' | '>' | '“' | '”' | '•' | '·' | '_' => ' ',
            // Signs that nobody sees and that turn a name around.
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' => continue,
            c if c.is_control() || c.is_whitespace() => ' ',
            c => c,
        };
        gap |= c == ' ';
        if c != ' ' {
            if gap && !s.is_empty() {
                s.push(' ');
            }
            gap = false;
            s.push(c);
        }
    }
    // Cut between words.
    if s.chars().count() > LONGEST {
        let cut: String = s.chars().take(LONGEST + 1).collect();
        s = match cut.rfind(' ').filter(|i| *i > LONGEST / 2) {
            Some(i) => cut[..i].to_string(),
            None => cut.chars().take(LONGEST).collect(),
        };
    }
    // Windows drops dots and gaps at the end, and hides files that start with a dot elsewhere.
    let s = s.trim_end_matches(['.', ' ', ',', '-', ';', '،', '&']).trim_start_matches(['.', ' ', ',', '-', ';', '،', '~']);
    let stem = s.split('.').next().unwrap_or("").trim().to_uppercase();
    let taken = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    match s {
        "" => "Scan".into(),
        s if taken => format!("Scan {s}"),
        s => s.into(),
    }
}

/// The day a paper was written: next to the word "date", or standing alone. Days in the middle of a
/// sentence are about something else.
fn written(rows: &[Row], now: &Date) -> Option<Date> {
    let last = Date { year: now.year + 1, ..*now };
    let mut best: Option<(i32, Date)> = None;
    for (i, r) in rows.iter().enumerate() {
        let all = dates(&r.text);
        let Some(d) = all.first().filter(|d| d.year >= 1970 && **d <= last) else { continue };
        let others = r.plain.split_whitespace().filter(|w| letters(w) > 2).count() as i32;
        let has = |list: &[&str]| list.iter().any(|w| r.plain.contains(w));
        let before = i.checked_sub(1).map(|i| rows[i].plain.as_str()).unwrap_or("");
        let mut worth = 4 - others - i as i32 / 12;
        if has(&["date", "dated", "تاريخ"]) || starts(before, "date") || starts(before, "التاريخ") {
            worth += 4;
        }
        if has(&["due", "birth", "expir", "valid", "until", "deliver", "period", "from", "استحقاق", "ميلاد", "انتهاء", "صالح"]) {
            worth -= 7;
        }
        if worth > 0 && best.is_none_or(|b| worth > b.0) {
            best = Some((worth, *d));
        }
    }
    best.map(|b| b.1)
}

/// The kind of paper, and its number if one stands beside it.
fn kind(rows: &[Row]) -> Option<(usize, String)> {
    for (i, r) in rows.iter().enumerate().take(24) {
        let words = r.plain.split_whitespace().count();
        let Some(k) = KINDS.iter().find(|k| starts(&r.plain, &folded(k)) || (words < 7 && r.plain.ends_with(&format!(" {}", folded(k))))) else { continue };
        let k_words = k.split(' ').count();
        // As a heading, or with its number: "Invoice No. 29360".
        let number = |t: &str| {
            let t = t.trim_start_matches([':', '#', '.', '-', ' ']);
            let t = ["number", "no", "nr", "رقم", "num"].iter().find_map(|w| starts(&t.to_lowercase(), w).then(|| &t[w.len()..])).unwrap_or(t);
            let t = t.trim_start_matches([':', '#', '.', '-', ' ', 'o']);
            let n: String = t.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '-' | '/')).collect();
            (digits(&n) >= 2 && n.chars().count() < 20 && dates(&n).is_empty()).then_some(n)
        };
        let rest: String = r.text.split_whitespace().skip(k_words).collect::<Vec<_>>().join(" ");
        let own = number(&rest);
        if own.is_none() && words > k_words + 3 {
            continue;
        }
        let near = rows.iter().skip(i + 1).take(6).find_map(|n| {
            let named = ["number", "no.", "no:", "invoice no", "invoice number", "رقم"].iter().any(|w| n.plain.starts_with(w));
            named.then(|| number(n.text.split_once([':', ' ']).map(|t| t.1).unwrap_or(""))).flatten()
        });
        let mut name = if k.is_ascii() { format!("{}{}", k[..1].to_uppercase(), &k[1..]) } else { k.to_string() };
        if let Some(n) = own.or(near) {
            name = format!("{name} {n}");
        }
        return Some((i, name));
    }
    let any = |list: &[&str]| rows.iter().any(|r| list.iter().any(|w| starts(&r.plain, w)));
    let till = any(&["total", "الاجمالي", "المجموع"]) && any(&["cash", "card", "change", "visa", "mastercard", "نقدا", "بطاقه"]);
    till.then(|| (usize::MAX, "Receipt".into()))
}

/// What a letter is about: a line that says so, or one that stands alone next to "Dear ...".
fn subject<'a>(rows: &'a [Row], usual: f32) -> Option<&'a str> {
    let said = rows.iter().take(40).find_map(|r| after(&r.text, &["subject", "re", "ref", "regarding", "الموضوع", "موضوع", "بخصوص"]));
    if said.is_some() {
        return said;
    }
    let dear = rows.iter().position(|r| ["dear", "to whom it may concern", "تحيه طيبه", "السلام عليكم"].iter().any(|w| starts(&r.plain, w)))?;
    let gap = |a: usize, b: usize| rows[b].line.area.top - rows[a].line.area.bottom;
    let alone = |i: usize| {
        let r = &rows[i];
        let far = |a: usize, b: usize| gap(a, b) > usual * 0.9;
        (i == 0 || far(i - 1, i)) && (i + 1 >= rows.len() || far(i, i + 1) || i + 1 == dear) && !dull(r) && (6..80).contains(&r.text.chars().count()) && !r.text.ends_with('.') && !r.text.ends_with(',')
    };
    [dear.checked_sub(1), Some(dear + 1).filter(|i| *i < rows.len())].into_iter().flatten().find(|i| alone(*i)).map(|i| rows[i].text.as_str())
}

/// A name without an ending. `pages` are the readings of the pages in order; `now` is used when the page
/// says no day.
pub fn suggest(pages: &[&Reading], now: &Date) -> String {
    let nothing = || format!("Scan {} {:02}.{:02}", now.short(), now.hour, now.minute);
    let Some(page) = pages.iter().find(|p| p.lines.iter().map(|l| letters(&l.text())).sum::<usize>() > 3) else { return nothing() };
    let rows: Vec<Row> = page
        .lines
        .iter()
        .map(|line| {
            let text = line.text();
            Row { line, plain: folded(&text), tall: line.area.bottom - line.area.top, text }
        })
        .filter(|r| r.line.certainty > 0.2 && !r.text.trim().is_empty())
        .collect();
    let mut tall: Vec<f32> = rows.iter().filter(|r| letters(&r.text) > 3).map(|r| r.tall).collect();
    tall.sort_by(f32::total_cmp);
    let usual = tall.get(tall.len() / 2).copied().unwrap_or(1.);
    let end = rows.iter().map(|r| r.line.area.bottom).fold(0., f32::max);
    let start = rows.iter().map(|r| r.line.area.top).fold(end, f32::min);
    let upper = |r: &Row| r.line.area.top < start + (end - start) * 0.4;

    let kind = kind(&rows);
    let kind_row = kind.as_ref().map(|k| k.0);
    let about = subject(&rows, usual);
    let good = |i: usize| Some(i) != kind_row && !dull(&rows[i]) && upper(&rows[i]) && rows[i].text.chars().count() < 70 && after(&rows[i].text, &["subject", "re", "ref", "regarding", "الموضوع", "موضوع", "بخصوص"]).is_none();
    // The largest writing near the top, or else the first line that is more than one word.
    let large = (0..rows.len()).filter(|i| good(*i) && rows[*i].tall > usual * 1.25).max_by(|a, b| {
        let t = |i: usize| (rows[i].tall / usual * 5.).round();
        t(*a).total_cmp(&t(*b)).then(b.cmp(a))
    });
    let first = || {
        (0..rows.len()).find(|i| {
            let r = &rows[*i];
            good(*i) && r.text.split_whitespace().count() > 1 && digits(&r.text) == 0 && !r.text.contains(':') && !r.text.ends_with('.') && Some(r.text.as_str()) != about
        })
    };
    let head = large.or_else(first).map(|i| calm(rows[i].text.trim().trim_end_matches([',', ';', ':'])));

    let mut name = written(&rows, now).unwrap_or(*now).short();
    match (&head, &kind, about) {
        (Some(h), Some((_, k)), _) => name += &format!(" {h} {k}"),
        (Some(h), None, Some(a)) if folded(h) != folded(a) => name += &format!(" {h} - {}", calm(a)),
        (Some(h), None, _) => name += &format!(" {h}"),
        (None, Some((_, k)), _) => name += &format!(" {k}"),
        (None, None, Some(a)) => name += &format!(" {}", calm(a)),
        (None, None, None) => return nothing(),
    }
    safe(&name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scan_engine::{Area, Word};

    const NOW: Date = Date { year: 2026, month: 12, day: 24, hour: 15, minute: 30, second: 0, ahead: 240 };

    /// Lines as (text, top, height).
    fn page(lines: &[(&str, f32, f32)]) -> Reading {
        let lines = lines
            .iter()
            .map(|(t, top, tall)| {
                let area = Area { left: 100., top: *top, right: 100. + t.len() as f32 * tall * 0.5, bottom: top + tall };
                let words = t.split(' ').map(|w| Word { text: w.into(), area, certainty: 1. }).collect();
                Line { words, area, certainty: 1., right_to_left: false }
            })
            .collect();
        Reading { lines }
    }
    fn name(lines: &[(&str, f32, f32)]) -> String {
        suggest(&[&Reading::default(), &page(lines)], &NOW)
    }

    #[test]
    fn a_letter() {
        let n = name(&[
            ("Harwood & Lane Builders", 200., 60.),
            ("12 Mill Road, Easton, EA4 7TR", 270., 30.),
            ("4 February 2027", 500., 40.),
            ("Mrs Eleanor Whitfield", 500., 40.),
            ("7 Orchard Close", 560., 40.),
            ("Easton", 620., 40.),
            ("Your garden wall, order 4744", 820., 44.),
            ("Dear Mrs Whitfield,", 960., 40.),
            ("The boiler was serviced on 14 October 2026 and works as it should.", 1080., 40.),
            ("Yours sincerely,", 1900., 40.),
        ]);
        assert_eq!(n, "2027-02-04 Harwood & Lane Builders - Your garden wall, order 4744");
    }

    #[test]
    fn an_invoice() {
        let n = name(&[
            ("Invoice", 180., 80.),
            ("Number 29360", 200., 36.),
            ("Greenfield Office Supplies", 560., 40.),
            ("Date: 29 January 2027", 560., 36.),
            ("48 Station Street, Marlow", 620., 36.),
            ("Item", 830., 36.),
            ("Paper, white, A4", 930., 36.),
            ("Due date: 28 February 2027", 1200., 36.),
            ("Please pay within thirty days and give the number of the invoice.", 1900., 36.),
        ]);
        assert_eq!(n, "2027-01-29 Greenfield Office Supplies Invoice 29360");
        assert_eq!(name(&[("ACME TRADING LLC", 100., 40.), ("TAX INVOICE No. INV-2093", 200., 40.), ("03/11/2026", 300., 40.)]), "2026-11-03 Acme Trading LLC Tax invoice INV-2093");
    }

    #[test]
    fn a_receipt_and_a_page_from_a_magazine() {
        let n = name(&[("CORNER BAKERY", 60., 50.), ("3 Market Square", 140., 30.), ("Rolls 4.84", 240., 30.), ("TOTAL 12.10", 500., 30.), ("CASH 20.00", 560., 30.), ("05/12/2026 09:41", 620., 30.)]);
        assert_eq!(n, "2026-12-05 Corner Bakery Receipt");
        assert_eq!(name(&[("A Walk in the Hills", 200., 90.), ("If you have any questions, please call the office", 1000., 36.), ("between nine and five.", 1050., 36.)]), "2026-12-24 A Walk in the Hills");
    }

    #[test]
    fn arabic() {
        let n = name(&[("شركة النخيل للبناء", 200., 70.), ("السيدة ليلى حسن المحترمة", 500., 44.), ("الموضوع: سور الحديقة", 700., 46.), ("تحية طيبة وبعد،", 860., 44.), ("نشكركم على رسالتكم في الأسبوع الماضي.", 980., 44.), ("٣ مارس ٢٠٢٦", 1500., 44.)]);
        assert_eq!(n, "2026-03-03 شركة النخيل للبناء - سور الحديقة");
    }

    #[test]
    fn nothing_to_go_by() {
        assert_eq!(suggest(&[], &NOW), "Scan 2026-12-24 15.30");
        assert_eq!(name(&[("12 45", 100., 30.), ("7", 200., 30.)]), "Scan 2026-12-24 15.30");
    }

    #[test]
    fn names_that_every_computer_takes() {
        assert_eq!(safe("a/b: \"c\" <d>|e?.. "), "a-b c d -e");
        assert_eq!(safe("con"), "Scan con");
        assert_eq!(safe("COM1.x"), "Scan COM1.x");
        assert_eq!(safe(" ..//"), "Scan");
        let long = safe(&"word ".repeat(60));
        assert!(long.chars().count() <= LONGEST && long.ends_with("word"));
        assert_eq!(safe(&"ß".repeat(200)).chars().count(), LONGEST);
        assert_eq!(calm("THE ROYAL BANK OF HSBC LTD"), "The Royal Bank of HSBC Ltd");
        assert_eq!(calm("O'NEIL-SMITH & SONS"), "O'neil-Smith & Sons");
        assert_eq!(calm("iPhone"), "iPhone");
    }
}
