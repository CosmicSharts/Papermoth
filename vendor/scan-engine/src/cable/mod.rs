//! Scanners on a cable, through the computer's own scanner support: Image Capture on a Mac, WIA on
//! Windows, SANE's `scanimage` on Linux.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(any(windows, test))]
mod dib;
#[cfg(unix)]
mod sane;
#[cfg(windows)]
mod wia;

#[cfg(target_os = "macos")]
use crate::scan::Paper;
use crate::scan::{Abilities, Event, Settings, State};
use crate::{Cancel, Found, Link, Scanner, Trouble};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use mac as own;
#[cfg(all(unix, not(target_os = "macos")))]
use sane as own;
#[cfg(windows)]
use wia as own;

// Nothing is on a cable in a browser.
#[cfg(not(any(unix, windows)))]
mod own {
    use super::*;
    pub fn look(_: &Cancel, _: &mut dyn FnMut(Found)) {}
    pub fn abilities(_: &Scanner, _: &str, _: &Cancel) -> Result<(Abilities, State), Trouble> {
        Err(Trouble::OutOfReach)
    }
    pub fn here(_: &str) -> bool {
        false
    }
    pub fn scan(_: &Scanner, _: &str, _: &Settings, _: &Cancel, _: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
        Err(Trouble::OutOfReach)
    }
}

/// A pretend SANE scanner can be tried on a Mac too.
#[cfg(target_os = "macos")]
fn sane_instead() -> bool {
    std::env::var_os("PLATEN_SCANIMAGE").is_some()
}

macro_rules! ask {
    ($f:ident ( $($a:expr),* )) => {{
        #[cfg(target_os = "macos")]
        if sane_instead() {
            sane::$f($($a),*)
        } else {
            own::$f($($a),*)
        }
        #[cfg(not(target_os = "macos"))]
        own::$f($($a),*)
    }};
}

/// Look until told to stop.
pub(crate) fn look(stop: &Cancel, on: &mut dyn FnMut(Found)) {
    ask!(look(stop, on))
}

fn key(s: &Scanner) -> &str {
    match &s.link {
        Link::Cable { key } => key,
        _ => "",
    }
}

/// Opening a scanner on a cable takes seconds and keeps other programs from using it, so that is done
/// once, and what it said is kept.
struct Known {
    id: String,
    can: Abilities,
    state: State,
    when: Instant,
}
static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());
/// Two questions at the same time open it only once.
static ASKING: Mutex<()> = Mutex::new(());

fn known<T>(s: &Scanner, f: impl Fn(&Known) -> Option<T>) -> Option<T> {
    KNOWN.lock().ok()?.iter().find(|k| k.id == s.id).and_then(f)
}
fn fresh(s: &Scanner, cancel: &Cancel) -> Result<(), Trouble> {
    let (can, state) = ask!(abilities(s, key(s), cancel))?;
    if let Ok(mut k) = KNOWN.lock() {
        k.retain(|k| k.id != s.id);
        k.push(Known { id: s.id.clone(), can, state, when: Instant::now() });
    }
    Ok(())
}
pub(crate) fn abilities(s: &Scanner, cancel: &Cancel) -> Result<Abilities, Trouble> {
    let _one = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = known(s, |k| Some(k.can.clone())) {
        return Ok(a);
    }
    fresh(s, cancel)?;
    known(s, |k| Some(k.can.clone())).ok_or(Trouble::OutOfReach)
}
pub(crate) fn state(s: &Scanner, cancel: &Cancel) -> Result<State, Trouble> {
    let _one = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    if known(s, |_| Some(())).is_none() {
        fresh(s, cancel)?;
    }
    if let Some(now) = known(s, |k| (k.when.elapsed() < Duration::from_secs(10)).then(|| k.state.clone())) {
        return Ok(now);
    }
    // Later only whether it is still there. Scanning finds out the rest.
    if ask!(here(key(s))) { Ok(State { ready: true, ..Default::default() }) } else { Err(Trouble::OutOfReach) }
}
pub(crate) fn scan(s: &Scanner, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    ask!(scan(s, key(s), settings, cancel, on))
}

/// `key` is the system's name for it now, `id` stays the same.
fn scanner(key: &str, name: &str, id: &str) -> Scanner {
    let name = name.trim();
    Scanner {
        id: format!("cable:{id}"),
        name: if name.is_empty() { "Scanner".into() } else { name.into() },
        place: String::new(),
        link: Link::Cable { key: key.into() },
    }
}

/// The nearest sharpness on offer.
#[cfg(any(windows, target_os = "macos"))]
fn best_dpi(offer: &[u32], wanted: u32) -> u32 {
    crate::net::escl::nearest(offer, wanted).unwrap_or(wanted)
}

/// Which of the sheet sizes on offer suits what was asked for.
#[cfg(target_os = "macos")]
enum Want {
    /// The largest one, so that nothing is cut off. The clean-up finds the paper.
    Everything,
    Size(f32, f32),
}
#[cfg(target_os = "macos")]
impl Want {
    fn of(p: Paper) -> Want {
        match p {
            Paper::Whole => Want::Everything,
            Paper::Size(w, h) => Want::Size(w, h),
        }
    }
    /// Lower is better. In millimetres.
    fn score(&self, w: f32, h: f32) -> f32 {
        match *self {
            // Some feeders also take strips metres long; that is not what anybody means.
            Want::Everything if w < 20. || h > 440. || w > 330. => 1e9,
            Want::Everything => -w * h,
            Want::Size(a, b) => {
                let missing = (a - w - 3.).max(0.) + (b - h - 3.).max(0.);
                w * h + missing * 1e6
            }
        }
    }
}

/// What a driver means by its own words.
fn by_words(said: &str) -> Option<Trouble> {
    let s = said.to_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| s.contains(w));
    // Whole words: "invalid" has a lid in it, and "recover" a cover.
    let words: Vec<&str> = s.split(|c: char| !c.is_alphanumeric()).collect();
    let word = |l: &[&str]| l.iter().any(|w| words.contains(w));
    Some(if word(&["jam", "jammed", "jams", "misfeed", "stuck"]) {
        Trouble::PaperJam
    } else if has(&["double feed", "double-feed", "multi-feed", "multifeed", "multiple sheets"]) {
        Trouble::TwoSheets
    } else if has(&["out of documents", "no documents", "no document", "no paper", "out of paper", "feeder is empty", "feeder empty", "load paper", "paper empty"]) {
        Trouble::FeederEmpty
    } else if word(&["cover", "covers", "lid", "door"]) && word(&["open", "opened", "close", "closed"]) {
        Trouble::LidOpen
    } else if word(&["busy"]) || has(&["in use", "being used"]) {
        Trouble::Busy
    } else if has(&["denied", "not authorized", "not permitted"]) {
        Trouble::NotAllowed
    } else {
        return None;
    })
}

/// A folder for the pages a driver writes. It goes away with everything in it.
#[cfg(unix)]
struct Folder(std::path::PathBuf);
#[cfg(unix)]
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[cfg(unix)]
fn folder() -> Result<Folder, Trouble> {
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static N: AtomicU32 = AtomicU32::new(0);
    let mut last = String::new();
    for _ in 0..20 {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let p = std::env::temp_dir().join(format!("scan-{}-{}-{n}", std::process::id(), N.fetch_add(1, Relaxed)));
        // Pages are private: nobody else on this computer may look, and nobody may have put it there.
        match std::fs::DirBuilder::new().mode(0o700).create(&p) {
            Ok(()) => return Ok(Folder(p)),
            Err(e) => last = e.to_string(),
        }
    }
    Err(Trouble::Cable(last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drivers_words() {
        assert_eq!(by_words("scanimage: sane_read: Document feeder jammed"), Some(Trouble::PaperJam));
        assert_eq!(by_words("sane_start: Document feeder out of documents"), Some(Trouble::FeederEmpty));
        assert_eq!(by_words("Scanner cover is open"), Some(Trouble::LidOpen));
        assert_eq!(by_words("Device busy"), Some(Trouble::Busy));
        assert_eq!(by_words("Error during device I/O"), None);
        assert_eq!(by_words("open of device x failed: Invalid argument"), None);
        assert_eq!(by_words("Cannot recover. Close the program."), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sheets() {
        let offer = [(210., 297.), (215.9, 279.4), (215.9, 355.6), (148., 210.), (215.9, 3000.)];
        let best = |p| {
            let w = Want::of(p);
            offer.into_iter().min_by(|a, b| w.score(a.0, a.1).total_cmp(&w.score(b.0, b.1))).unwrap()
        };
        assert_eq!(best(Paper::Whole), (215.9, 355.6));
        assert_eq!(best(Paper::A4), (210., 297.));
        assert_eq!(best(Paper::LETTER), (215.9, 279.4));
        assert_eq!(best(Paper::A5), (148., 210.));
    }
}
