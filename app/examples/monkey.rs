//! Works the window at random, as nobody would on purpose: commands, clicks, drags, keys, words, dropped files.
//! Nothing may crash or hang, every control has a name, and every document must open again afterwards.
//! monkey [seconds] [first round] [threads] [list of files]
//! monkey round <number> [list of files]       one round again, telling what it does

use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::kittest::NodeT;
use papermoth_app::command::Cmd;
use papermoth_app::platform::{Picked, pretend};
use papermoth_core::{Doc, SaveOptions};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
#[path = "../tests/drive/mod.rs"]
mod drive;
use drive::{Drive, guide, temp};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn of<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
    fn unit(&mut self) -> f32 {
        self.below(100_000) as f32 / 100_000.
    }
}

const WORDS: [&str; 22] = [
    "Hello", "1,234.50", "حصاد المطر 12", "漢字とかな", "e\u{301}a\u{308}", "🙂", "Name", " ", "999999999999", "-1", "0", "2-4, 9", "x", "The tank stands on firm ground",
    "%&/()=?", "“quoted”", "\u{202e}abc", "24/12/2026", "https://example.com/a?b=c", "a\tb", "Größe", "1e400",
];
const KEYS: [&str; 34] = [
    "Enter", "Enter", "Escape", "Escape", "Escape", "Tab", "shift+Tab", "Left", "Right", "Up", "Down", "shift+Left", "shift+Right", "alt+Right", "shift+Down", "Home", "End", "PageDown", "PageUp",
    "Delete", "Backspace", "Space", "cmd+a", "cmd+z", "cmd+shift+z", "cmd+c", "cmd+v", "cmd+d", "cmd+f", "cmd+g", "cmd+b", "cmd+i", "F3", "H",
];
const FORM: &str = "# Order\n\nName: ____________________\n\nStreet: ____________________\n\n[ ] By post   [ ] By hand\n\n| Item | Count | Price |\n|---|---|---|\n|   |   |   |\n|   |   |   |\n\nSum: __________\n";

/// Commands that end the program, or start another one.
fn harmless(c: &Cmd) -> bool {
    !matches!(c, Cmd::Quit | Cmd::NewWindow)
}

struct Round {
    d: Drive,
    r: Rng,
    log: Vec<String>,
    tell: bool,
    size: egui::Vec2,
    files: Vec<PathBuf>,
}
impl Round {
    fn said(&mut self, t: String) {
        if self.tell {
            println!("{t}");
        }
        self.log.push(t);
    }
    fn place(&mut self) -> Pos2 {
        // Most of what matters is on the pages.
        if self.r.below(4) > 0 { pos2(self.size.x * (0.2 + 0.6 * self.r.unit()), self.size.y * (0.2 + 0.7 * self.r.unit())) } else { pos2(self.size.x * self.r.unit(), self.size.y * self.r.unit()) }
    }
    fn modifiers(&mut self) -> Modifiers {
        *self.r.of(&[Modifiers::NONE, Modifiers::NONE, Modifiers::NONE, Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT, Modifiers::COMMAND | Modifiers::MAC_CMD])
    }
    /// Questions for files are answered with something, fitting or not.
    fn answers(&mut self) {
        let n = self.log.len();
        let v: Vec<PathBuf> = (0..2)
            .map(|k| match self.r.below(5) {
                0 => temp(""),
                1 | 2 => temp(&format!("Out {n} {k}.pdf")),
                _ => self.r.of(&self.files).clone(),
            })
            .collect();
        pretend::desk(|d| {
            d.answers = v.into();
            d.done.clear();
        });
    }
    fn act(&mut self) {
        self.answers();
        match self.r.below(100) {
            0..=33 => {
                let v: Vec<Cmd> = Cmd::all().filter(harmless).collect();
                let c = *self.r.of(&v);
                self.said(format!("cmd={}", c.name()));
                self.d.run(c);
            }
            34..=58 => {
                let v: Vec<(Pos2, String)> = self
                    .d
                    .h
                    .root()
                    .children_recursive()
                    .filter_map(|n| {
                        let a = n.accesskit_node();
                        // Some parts have no place in the window; they cannot be pressed.
                        if a.is_disabled() || a.bounding_box().is_none() {
                            return None;
                        }
                        Some((n.rect().center(), a.label()?))
                    })
                    .filter(|x| x.0.is_finite() && !["Quit", "Quit Papermoth", "Exit", "New Window"].contains(&x.1.as_str()))
                    .collect();
                if v.is_empty() {
                    return;
                }
                // What came last lies on top: a dialog, a menu.
                let k = if self.r.below(3) > 0 { v.len() - 1 - self.r.below(v.len().min(24)) } else { self.r.below(v.len()) };
                let (p, name) = v[k].clone();
                self.said(format!("press “{}” at {:.0},{:.0}", name.chars().take(60).collect::<String>(), p.x, p.y));
                self.d.click(p);
            }
            59..=68 => {
                let (p, m, n) = (self.place(), self.modifiers(), *self.r.of(&[1, 1, 1, 2, 3]));
                let b = *self.r.of(&[PointerButton::Primary, PointerButton::Primary, PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle]);
                self.said(format!("click {b:?} ×{n} at {:.0},{:.0} {m:?}", p.x, p.y));
                self.d.click_with(p, b, n, m);
            }
            69..=77 => {
                let n = 2 + self.r.below(3);
                let v: Vec<Pos2> = (0..n).map(|_| self.place()).collect();
                self.said(format!("drag {v:?}"));
                self.d.drag(&v);
            }
            78..=84 => {
                let t = *self.r.of(&WORDS);
                self.said(format!("type “{t}”"));
                self.d.text(t);
            }
            85..=93 => {
                let k = *self.r.of(&KEYS);
                self.said(format!("key={k}"));
                self.d.key(k);
            }
            94 | 95 => {
                let (p, m) = (self.place(), self.modifiers());
                let by = vec2(0., (self.r.unit() - 0.6) * 900.);
                self.said(format!("wheel {by:?} at {p:?} {m:?}"));
                self.d.wheel(p, by, m);
            }
            96 | 97 => {
                if self.d.app().tabs.len() < 5 {
                    let f = self.r.of(&self.files).clone();
                    self.said(format!("open {}", f.display()));
                    self.d.app().open_all(vec![Picked::file(f)]);
                    self.d.steps(20);
                }
            }
            98 => {
                self.size = vec2(420. + 1100. * self.r.unit(), 320. + 700. * self.r.unit());
                self.said(format!("size {:?}", self.size));
                let z = self.size;
                self.d.h.set_size(z);
                self.d.steps(3);
            }
            _ => {
                let n = 1 + self.r.below(8);
                let k = *self.r.of(&["cmd+z", "cmd+shift+z"]);
                self.said(format!("{n} × {k}"));
                (0..n).for_each(|_| self.d.key(k));
            }
        }
    }
    fn go(&mut self) {
        let n = 60 + self.r.below(140);
        for i in 0..n {
            self.act();
            if i % 8 == 0 {
                self.d.named("in the middle");
            }
        }
        self.said("the end: every document must open again".into());
        self.d.app().shut_dialogs();
        self.d.app().finish_work();
        self.d.steps(5);
        for t in &self.d.app().tabs {
            let n = t.doc.page_count();
            for rewrite in [false, true] {
                let b = t.doc.to_bytes(&SaveOptions { rewrite, ..Default::default() });
                let e = Doc::open(b, &t.password).map(|e| (e.page_count(), e.was_repaired()));
                let fine = e.as_ref().is_ok_and(|e| e.0 == n && (!e.1 || t.doc.was_repaired()));
                assert!(fine, "“{}” with {n} pages, saved {}, comes back as {e:?}", t.name, if rewrite { "anew" } else { "by adding" });
            }
        }
    }
}

thread_local! { static WHERE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }

/// One round. What went wrong in it, and the last things that were done.
fn round(seed: u64, real: &[PathBuf], own: &[PathBuf], tell: bool) -> Option<(String, Vec<String>)> {
    let mut r = Rng(seed);
    let mut files = own.to_vec();
    for _ in 0..3.min(real.len()) {
        files.push(r.of(real).clone());
    }
    let mut x = Round { d: Drive::test(), r, log: vec![], tell, size: vec2(1280., 860.), files };
    let failed = papermoth_app::service::FAILED.load(Relaxed);
    let bad = catch_unwind(AssertUnwindSafe(|| {
        let f = if seed % 3 == 0 && !real.is_empty() { x.files[x.files.len() - 1].clone() } else { x.files[(seed % 2) as usize].clone() };
        x.said(format!("open {}", f.display()));
        x.d.app().open_all(vec![Picked::file(f)]);
        x.d.steps(40);
        x.go();
    }));
    let log = std::mem::take(&mut x.log);
    let end = catch_unwind(AssertUnwindSafe(move || drop(x)));
    let words = |e: Box<dyn std::any::Any + Send>| e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
    let at = WHERE.with(|w| w.borrow().clone());
    let bad = match (bad, end) {
        (Err(e), _) | (_, Err(e)) => Some(format!("{at}: {}", words(e))),
        _ if papermoth_app::service::FAILED.load(Relaxed) > failed => Some("a job in the background failed".into()),
        _ => None,
    };
    bad.map(|b| (b, log))
}

fn main() {
    // SAFETY: nothing else runs yet. No scanner is asked, nothing is said aloud.
    unsafe {
        std::env::set_var("PLATEN_MDNS", "127.0.0.1:9");
        std::env::set_var("PAPERMOTH_QUIET", "1");
    }
    let a: Vec<String> = std::env::args().skip(1).collect();
    let again = a.first().is_some_and(|x| x == "round");
    let list = a.get(if again { 2 } else { 3 });
    let real: Vec<PathBuf> = list
        .map(|f| std::fs::read_to_string(f).unwrap().lines().map(PathBuf::from).filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() < 1_500_000)).collect())
        .unwrap_or_default();
    let mut own = vec![];
    for (n, t) in [("Guide.md", guide()), ("Order.md", FORM.into()), ("Numbers.csv", "Month,Rain\nJanuary,61\nFebruary,48\n".into()), ("Broken.pdf", "%PDF-1.7\nnot much".into())] {
        std::fs::write(temp(n), t).unwrap();
        own.push(temp(n));
    }
    let mut d = Doc::blank();
    d.insert_blank(0, 300., 200.);
    std::fs::write(temp("Small.pdf"), d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() })).unwrap();
    own.push(temp("Small.pdf"));
    std::panic::set_hook(Box::new(move |p| {
        WHERE.with(|w| *w.borrow_mut() = p.location().map(|l| format!("{}:{}", l.file().rsplit("papermoth").next().unwrap_or(""), l.line())).unwrap_or_default());
        if again || !std::thread::current().name().unwrap_or("").starts_with("monkey") {
            eprintln!("{p}\n{}", std::backtrace::Backtrace::force_capture());
        }
    }));
    if again {
        let n = a[1].parse().unwrap();
        println!("{:?}", round(n, &real, &own, true).map(|b| b.0));
        return;
    }
    let secs = a.first().map_or(60, |s| s.parse().unwrap());
    let next = AtomicU64::new(a.get(1).map_or(1, |s| s.parse().unwrap()));
    let threads: usize = a.get(2).map_or(3, |s| s.parse().unwrap());
    let first = next.load(Relaxed);
    let bad: Mutex<BTreeMap<String, (usize, u64, Vec<String>)>> = Mutex::default();
    let began = Instant::now();
    std::thread::scope(|s| {
        for i in 0..threads {
            std::thread::Builder::new()
                .name(format!("monkey {i}"))
                .stack_size(16 << 20)
                .spawn_scoped(s, || {
                    while began.elapsed() < Duration::from_secs(secs) {
                        let n = next.fetch_add(1, Relaxed);
                        if let Some((b, log)) = round(n, &real, &own, false) {
                            let mut m = bad.lock().unwrap();
                            m.entry(b.chars().take(300).collect()).or_insert((0, n, log)).0 += 1;
                        }
                    }
                })
                .unwrap();
        }
    });
    println!("{} rounds in {:?}", next.load(Relaxed) - first, began.elapsed());
    let mut v: Vec<_> = bad.into_inner().unwrap().into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1.0));
    println!("== {} kinds of faults", v.len());
    for (w, (n, seed, log)) in v {
        println!("{n} × {w}\n    round {seed}, the last steps:");
        log.iter().rev().take(12).rev().for_each(|l| println!("      {l}"));
    }
}
