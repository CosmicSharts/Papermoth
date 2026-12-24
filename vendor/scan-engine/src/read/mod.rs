//! Reading the text on a page with what the computer brings along.

#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod system;
#[cfg(windows)]
#[path = "win.rs"]
mod system;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "tesseract.rs"]
mod system;
#[cfg(not(any(unix, windows)))]
#[path = "none.rs"]
mod system;

/// On a Mac for the tests only, to try the Linux way without a Linux computer.
#[cfg(all(test, target_os = "macos"))]
mod tesseract;

mod order;

use crate::{Cancel, Picture, Trouble};
use serde::{Deserialize, Serialize};

/// A box on the picture, in pixels from the top left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl Area {
    /// The box around both.
    pub fn with(&self, o: &Area) -> Area {
        Area { left: self.left.min(o.left), top: self.top.min(o.top), right: self.right.max(o.right), bottom: self.bottom.max(o.bottom) }
    }
    fn size(&self) -> f32 {
        (self.right - self.left).max(0.) * (self.bottom - self.top).max(0.)
    }
    /// The part of the smaller box that lies in the other one.
    fn shared(&self, o: &Area) -> f32 {
        let both = Area { left: self.left.max(o.left), top: self.top.max(o.top), right: self.right.min(o.right), bottom: self.bottom.min(o.bottom) };
        both.size() / self.size().min(o.size()).max(1e-6)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub area: Area,
    /// 0 to 1.
    pub certainty: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// In reading order, for Arabic too: the first word is the first one a reader reads.
    pub words: Vec<Word>,
    pub area: Area,
    /// 0 to 1.
    pub certainty: f32,
    /// The line runs from right to left.
    pub right_to_left: bool,
}
impl Line {
    pub fn text(&self) -> String {
        let mut s = String::new();
        for w in &self.words {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(&w.text);
        }
        s
    }
}

/// The text on a page, in reading order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub lines: Vec<Line>,
}
impl Reading {
    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.text()).collect::<Vec<_>>().join("\n")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadSettings {
    /// Two-letter codes, the most likely first. Those this computer cannot read are left out.
    pub languages: Vec<String>,
}
impl Default for ReadSettings {
    fn default() -> Self {
        Self { languages: vec!["en".into(), "ar".into()] }
    }
}

/// The languages this computer can read, as two-letter codes.
pub fn languages() -> Result<Vec<String>, Trouble> {
    system::languages()
}

/// Read the text on a page that is straight and the right way up, as [`crate::clean`] leaves it.
pub fn read(picture: &Picture, how: &ReadSettings, cancel: &Cancel) -> Result<Reading, Trouble> {
    cancel.check()?;
    if picture.width < 8 || picture.height < 8 {
        return Ok(Reading::default());
    }
    let lines = system::read(picture, &how.languages, cancel)?;
    cancel.check()?;
    // Apple's reader says nothing rather than nonsense.
    if !cfg!(target_os = "macos") && nonsense(&lines) {
        return Err(Trouble::CannotRead("the page is in a language it has no reader for, or not clear enough".into()));
    }
    Ok(Reading { lines: order::sorted(lines) })
}

/// Load the text reader ahead of time. The first page after a start takes a second longer; the very first
/// time a new program reads on a Mac, half a minute or more. So call this from a thread of its own when a
/// scan begins; the scanner takes long enough. It reads a few letters and forgets them.
pub fn warm_up(how: &ReadSettings, cancel: &Cancel) {
    let p = letters();
    for l in &how.languages {
        if cancel.is_cancelled() {
            return;
        }
        let _ = system::read(&p, std::slice::from_ref(l), cancel);
    }
}

/// "THE LITTLE HILL", drawn with nothing but bars.
fn letters() -> Picture {
    let mut p = Picture::filled(900, 200, false, 150., 255);
    let mut bar = |x: u32, y: u32, w: u32, h: u32| {
        for y in y..y + h {
            let at = (y * 900 + x) as usize;
            p.pixels[at..at + w as usize].fill(0);
        }
    };
    let mut x = 60;
    for c in "THE LITTLE HILL".chars() {
        let bars: &[(u32, u32, u32, u32)] = match c {
            'T' => &[(0, 0, 40, 8), (16, 0, 8, 60)],
            'H' => &[(0, 0, 8, 60), (32, 0, 8, 60), (0, 26, 40, 8)],
            'E' => &[(0, 0, 8, 60), (0, 0, 38, 8), (0, 26, 34, 8), (0, 52, 38, 8)],
            'L' => &[(0, 0, 8, 60), (0, 52, 34, 8)],
            'I' => &[(0, 0, 8, 60)],
            _ => &[],
        };
        bars.iter().for_each(|b| bar(x + b.0, 70 + b.1, b.2, b.3));
        x += if c == 'I' { 20 } else { 50 };
    }
    p
}

/// A reader that does not know the script of a page finds bits of letters and signs in it. Such text would only
/// spoil the search and the name of the file.
fn nonsense(lines: &[Line]) -> bool {
    let (mut all, mut good) = (0, 0);
    for w in lines.iter().flat_map(|l| &l.words) {
        let n = w.text.chars().filter(|c| !c.is_whitespace()).count();
        all += n;
        let core = w.text.trim_matches(|c: char| c.is_ascii_punctuation() || "“”‘’«»…–—".contains(c));
        let number = core.chars().any(|c| c.is_numeric()) && core.chars().all(|c| c.is_numeric() || ".,:/-%".contains(c));
        let letters = core.chars().filter(|c| c.is_alphanumeric()).count();
        let plain = letters > 1 && core.chars().count() - letters <= letters / 4;
        // English and its neighbours: a vowel in it, and no capitals after small letters.
        let latin = core.is_ascii();
        let small = core.chars().skip_while(|c| !c.is_ascii_lowercase()).any(|c| c.is_ascii_uppercase());
        let word = !latin || (core.to_ascii_lowercase().contains(['a', 'e', 'i', 'o', 'u', 'y']) && !small);
        if number || (plain && word) {
            good += n;
        }
    }
    all >= 24 && good * 2 < all
}

fn arabic(c: char) -> bool {
    // Hebrew, Arabic and their neighbours, and the joined forms of old files.
    matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Whether most of the letters are written from right to left.
fn right_to_left(text: &str) -> bool {
    let (r, l) = text.chars().filter(|c| c.is_alphabetic()).fold((0, 0), |n, c| if arabic(c) { (n.0 + 1, n.1) } else { (n.0, n.1 + 1) });
    r > l
}

/// The words of a line: where each starts and how long it is, counted as the Mac and Windows count
/// (in units of UTF-16), and the word.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn words(text: &str) -> Vec<(usize, usize, String)> {
    let mut v: Vec<(usize, usize, String)> = vec![];
    let (mut at, mut open) = (0, false);
    for c in text.chars() {
        let n = c.len_utf16();
        if c.is_whitespace() {
            open = false;
        } else if let (true, Some(w)) = (open, v.last_mut()) {
            w.1 += n;
            w.2.push(c);
        } else {
            v.push((at, n, c.to_string()));
            open = true;
        }
        at += n;
    }
    v
}

/// Several readers, one for each language, have read the same page. Keep the best line at each place.
#[cfg_attr(not(windows), allow(dead_code))]
fn best(mut lists: Vec<Vec<Line>>) -> Vec<Line> {
    if lists.len() < 2 {
        return lists.pop().unwrap_or_default();
    }
    // A reader for the wrong script sees single letters and signs where the right one sees words.
    let worth = |l: &Line| {
        let words = l.words.iter().map(|w| {
            let letters = w.text.chars().filter(|c| c.is_alphanumeric()).count() as f32;
            let rest = w.text.chars().count() as f32 - letters;
            let mixed = w.text.chars().any(arabic) && w.text.chars().any(|c| c.is_ascii_alphabetic());
            if mixed || letters < 1. { -1. } else { (letters - 1.).min(8.) - rest }
        });
        words.sum::<f32>()
    };
    let mut all: Vec<(f32, Line)> = lists.into_iter().flatten().map(|l| (worth(&l), l)).collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<Line> = vec![];
    for (_, l) in all {
        if !out.iter().any(|o| o.area.shared(&l.area) > 0.5) {
            out.push(l);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real reader of the computer the tests run on.
    #[cfg(target_os = "macos")]
    #[test]
    fn reads_the_warm_up() {
        assert!(languages().unwrap().iter().any(|l| l == "ar"));
        let one = ReadSettings { languages: vec!["en".into()] };
        assert_eq!(read(&letters(), &one, &Cancel::new()).unwrap().text(), "THE LITTLE HILL");
        let stopped = Cancel::new();
        stopped.cancel();
        assert_eq!(read(&letters(), &one, &stopped), Err(Trouble::Cancelled));
        let unknown = ReadSettings { languages: vec!["xx".into()] };
        assert!(matches!(read(&letters(), &unknown, &Cancel::new()), Err(Trouble::CannotRead(_))));
    }

    #[test]
    fn words_and_their_places() {
        let w = words(" Dear 𝒜nna,  hello");
        assert_eq!(w, [(1, 4, "Dear".to_string()), (6, 6, "𝒜nna,".to_string()), (14, 5, "hello".to_string())]);
        assert!(right_to_left("طلب رقم 4881 (A4)") && !right_to_left("Order 4881") && !right_to_left("12"));
    }

    #[test]
    fn nonsense_is_told_from_text() {
        let lines = |t: &str| {
            t.split(" | ").map(|l| Line { words: l.split(' ').map(|t| Word { text: t.into(), ..Default::default() }).collect(), ..Default::default() }).collect::<Vec<_>>()
        };
        // What Windows with an English reader made of an Arabic letter.
        assert!(nonsense(&lines("1.4) )'.l..uuiy Z.?\"D.C | c.Al....L.a...all | 1.1+1..] cJ-.i.A,..ij I ASA-.u | u..G..A,) c...o...u u..QDl?\".4 | U (_j.A,.3..3 | .4-.31S.4")));
        for good in [
            "Mrs Eleanor Whitfield | 15 February 2027 | 7 Orchard Close | Your garden wall, order 4881 | Dear Mrs Whitfield,",
            "2 Garden chair 49.90 99.80 | 12 Hinge M4x20 0.35 4.20 | TOTAL 104.00 | VAT 5% 5.20 | 24/12/2026",
            "تحية طيبة وبعد | تجدون المبالغ الكاملة في الصفحة التالية",
            "Größe Übergabe täglich | Señor Núñez, mañana | l'été dernier, aujourd'hui",
            "a . b",
        ] {
            assert!(!nonsense(&lines(good)), "{good}");
        }
    }

    #[test]
    fn the_better_reader_wins() {
        let line = |t: &str, top: f32| Line {
            words: t.split(' ').map(|t| Word { text: t.into(), ..Default::default() }).collect(),
            area: Area { left: 0., top, right: 100., bottom: top + 10. },
            ..Default::default()
        };
        let english = vec![line("Dear Mrs Whitfield", 0.), line("j . l; J|", 20.)];
        let other = vec![line("ا ل . ة", 1.), line("تحية طيبة وبعد", 21.)];
        let mut t: Vec<String> = best(vec![english, other]).iter().map(|l| l.text()).collect();
        t.sort();
        assert_eq!(t, ["Dear Mrs Whitfield", "تحية طيبة وبعد"]);
    }
}
