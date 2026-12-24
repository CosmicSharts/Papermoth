//! Breaks real files in many small ways and uses them all the same. A file that is damaged, or made to do harm,
//! must never crash the program, hold it up or eat the memory.
//! broken <list.txt> [seconds] [threads] [first case]
//! broken <list.txt> case <file> <seed>      the same case again, as it was printed
use kurbo::Rect;
use papermoth_core::annots::{Annot, Kind};
use papermoth_core::blocks::Block;
use papermoth_core::render::{Paint, Painter};
use papermoth_core::*;
use papermoth_core::{access, layout, optimize, outline, redact, search, versions};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const MB: usize = 1 << 20;
/// More than this for one file is a fault in itself, and ends the test before the computer suffers.
const LIMIT: usize = 2500 * MB;

thread_local! {
    /// The case at hand: which file, which seed.
    static CASE: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static HELD: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
}
static OVER: AtomicBool = AtomicBool::new(false);

struct Meter;
impl Meter {
    fn count(n: isize) {
        let _ = HELD.try_with(|h| {
            let (now, most) = h.get();
            h.set((now + n, most.max(now + n)));
            if now + n > LIMIT as isize && !OVER.swap(true, Relaxed) {
                let c = CASE.get();
                eprintln!("TOO MUCH MEMORY in case {} {}: {} MB more\n{}", c.0, c.1, n >> 20, std::backtrace::Backtrace::force_capture());
                std::process::exit(77);
            }
        });
    }
}
// SAFETY: everything is passed on to the allocator of the system.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        Meter::count(l.size() as isize);
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        Meter::count(l.size() as isize);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        Meter::count(-(l.size() as isize));
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        Meter::count(n as isize - l.size() as isize);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static METER: Meter = Meter;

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
}

fn number_at(b: &[u8], at: usize) -> Option<std::ops::Range<usize>> {
    let i = at + b[at..].iter().position(u8::is_ascii_digit)?;
    Some(i..i + b[i..].iter().take_while(|c| c.is_ascii_digit()).count())
}
fn name_at(b: &[u8], at: usize) -> Option<std::ops::Range<usize>> {
    let i = at + b[at..].iter().position(|c| *c == b'/')? + 1;
    Some(i..i + b[i..].iter().take_while(|c| c.is_ascii_alphanumeric()).count())
}

/// A few faults, of the kind that damage, bad programs and bad people make.
fn bend(b: &mut Vec<u8>, r: &mut Rng, other: &[u8]) {
    for _ in 0..1 + r.below(8) {
        if b.len() < 64 {
            return;
        }
        let at = r.below(b.len());
        match r.below(16) {
            0 | 1 => b[at] ^= 1 << r.below(8),
            2 => b[at] = r.next() as u8,
            3 => {
                let k = (1 + r.below(80)).min(b.len() - at);
                b.drain(at..at + k);
            }
            4 => {
                let from = r.below(b.len());
                let v = b[from..(from + 1 + r.below(200)).min(b.len())].to_vec();
                b.splice(at..at, v);
            }
            5 => {
                let from = r.below(other.len());
                let v = &other[from..(from + 1 + r.below(200)).min(other.len())];
                b.splice(at..at, v.iter().copied());
            }
            6 if r.below(6) == 0 => b.truncate(at),
            // Numbers: too big, too small, below zero, or that of something else.
            7..=11 => {
                let Some(n) = number_at(b, at) else { continue };
                let odd: Vec<u8> = match r.below(9) {
                    0 => vec![b'9'; n.len()],
                    1 => vec![b'0'; n.len()],
                    2 => b"-1".to_vec(),
                    3 => b"99999999999999999999".to_vec(),
                    4 => b"2147483647".to_vec(),
                    5 => b"-2147483648".to_vec(),
                    6 => b"0.00000001".to_vec(),
                    7 => b"65536".to_vec(),
                    _ => {
                        let k = r.below(b.len());
                        number_at(b, k).map_or(vec![b'1'], |m| b[m].to_vec())
                    }
                };
                b.splice(n, odd);
            }
            // Words in the wrong place, among them references that lead in circles.
            12..=13 => {
                let from = r.below(b.len());
                if let (Some(a), Some(c)) = (name_at(b, at), name_at(b, from)) {
                    let v = b[c].to_vec();
                    b.splice(a, v);
                }
            }
            _ => {
                let Some(k) = b[at..].windows(4).position(|w| w == b" 0 R").map(|k| k + at) else { continue };
                let from = b[..k].iter().rposition(|c| !c.is_ascii_digit()).map_or(0, |i| i + 1);
                let x = r.below(b.len());
                if let Some(n) = number_at(b, x) {
                    let v = b[n].to_vec();
                    b.splice(from..k, v);
                }
            }
        }
    }
}

/// The same file with everything unpacked, so that faults reach into pages, fonts and tables.
fn unpacked(b: &[u8]) -> Option<Vec<u8>> {
    let mut d = Doc::open(b.to_vec(), "").ok()?;
    let n = d.reserve().num;
    for num in 1..n {
        let id = Id { num, gen_: 0 };
        let o = d.get(id);
        let Some(s) = o.as_stream() else { continue };
        if d.name_of(&s.dict, "Filter").as_deref() != Some("FlateDecode") {
            continue;
        }
        let Some(v) = d.data(id).filter(|v| v.len() < 300_000) else { continue };
        let mut k = s.dict.clone();
        k.remove("Filter");
        k.remove("DecodeParms");
        d.set(id, Stream::raw(k, v));
    }
    Some(d.to_bytes(&SaveOptions { rewrite: true, loose: true, ..Default::default() }))
}

/// What the program does with a file that is opened, looked at, changed and saved.
fn go(p: &mut Painter, b: Vec<u8>, r: &mut Rng) {
    let Ok(d) = Doc::open(b, "") else { return };
    let ids = d.page_ids();
    let some: Vec<Id> = ids.iter().take(2).copied().chain(ids.last().copied().filter(|_| ids.len() > 2)).collect();
    let off = d.layers_off(&Default::default());
    for page in &some {
        let (w, h) = d.page_size(*page);
        let k = (420. / w.max(h)).min(1.);
        p.tile(&d, *page, k, 0., 0., (w * k).clamp(1., 420.) as u16, (h * k).clamp(1., 420.) as u16, &Paint::default());
        // A corner from near by.
        p.tile(&d, *page, 4., w, h, 200, 200, &Paint { keep_photos: true, weight: 0.6, ..Default::default() });
        let (t, s) = p.text(&d, *page, &off);
        search::find(&t, &search::Query { words: "the".into(), ..Default::default() });
        t.flowing(0..t.len());
        d.annots(*page);
        if r.below(3) == 0 && !t.blocks.is_empty() {
            let which = r.below(t.blocks.len());
            let s = std::sync::Arc::new(s);
            if let Some(mut b) = Block::open(&d, p, *page, &t, &s, which) {
                let new = format!("{}, and more", b.text);
                b.retext(&new);
                b.apply(&mut d.clone());
            }
        }
    }
    let f = d.form();
    outline::read(&d);
    d.info();
    d.page_labels();
    d.layers();
    d.attachments();
    versions::count(&d);
    let mut e = d.clone();
    if let Some(page) = some.first() {
        let rect = Rect::new(40., 40., 160., 90.);
        e.add_annot(*page, &Annot { page: *page, kind: Kind::Text, rect, contents: "Hello".into(), ..Default::default() });
        if !f.fields.is_empty() {
            let mut f = e.form();
            let i = r.below(f.fields.len());
            e.fill(&mut f, i, vec!["Words".into()]);
        }
        match r.below(12) {
            0 => {
                optimize::optimize(&mut e, p, &optimize::Options::lossless(), &mut |_| true);
            }
            1 => {
                access::check(&e, p, &mut |_| true);
                redact::examine(&e, p, &mut |_| true);
            }
            2 => {
                export::Book::read(&e, p, &some, &layout::Taste::default(), true, r.below(2) == 0, &mut |_| true);
            }
            3 => {
                redact::clear(&mut e, p, *page, &[(Rect::new(0., 0., 300., 500.), Default::default())]);
            }
            4 => {
                e.flatten(*page, &|_| true);
            }
            5 => {
                e = e.extract(&some);
            }
            _ => {}
        }
    }
    let n = e.page_count();
    for rewrite in [false, true] {
        let b = e.to_bytes(&SaveOptions { rewrite, ..Default::default() });
        // What was opened must also come back.
        let m = Doc::open(b, "").map(|x| x.page_count());
        assert!(m.as_ref().is_ok_and(|m| *m == n), "saved {} with {n} pages, and got {m:?}", if rewrite { "anew" } else { "by adding" });
    }
}

#[cfg(unix)]
mod signals {
    extern "C" fn crashed(_: libc::c_int) {
        let c = super::CASE.get();
        eprintln!("CRASHED in case {} {}", c.0, c.1);
        // SAFETY: the end of the process.
        unsafe { libc::_exit(79) }
    }
    extern "C" fn hangs(_: libc::c_int) {
        let c = super::CASE.get();
        eprintln!("HANGS in case {} {}\n{}", c.0, c.1, std::backtrace::Backtrace::force_capture());
        // SAFETY: the end of the process.
        unsafe { libc::_exit(78) }
    }
    pub fn listen() {
        // SAFETY: both handlers only write and end the process.
        unsafe {
            libc::signal(libc::SIGABRT, crashed as extern "C" fn(libc::c_int) as libc::sighandler_t);
            libc::signal(libc::SIGUSR2, hangs as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
    pub fn me() -> u64 {
        // SAFETY: always possible.
        unsafe { libc::pthread_self() as u64 }
    }
    pub fn poke(t: u64) {
        // SAFETY: the threads live as long as the test.
        unsafe {
            libc::pthread_kill(t as libc::pthread_t, libc::SIGUSR2);
        }
    }
}
#[cfg(not(unix))]
mod signals {
    pub fn listen() {}
    pub fn me() -> u64 {
        0
    }
    pub fn poke(_: u64) {}
}

fn main() {
    signals::listen();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let list = std::fs::read_to_string(&a[0]).unwrap();
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    for f in list.lines() {
        if std::fs::metadata(f).is_ok_and(|m| m.len() < 250_000)
            && let Ok(b) = std::fs::read(f)
        {
            if let Ok(Some(u)) = catch_unwind(|| unpacked(&b)) {
                files.push((format!("{f} (unpacked)"), u));
            }
            files.push((f.into(), b));
        }
    }
    println!("{} files, most of them as they are and unpacked", files.len());
    let run = |p: &mut Painter, i: usize, seed: u64| -> (Option<String>, Duration, isize) {
        CASE.set((i as u64, seed));
        let mut r = Rng(seed ^ ((i as u64) << 40));
        let mut b = files[i].1.clone();
        let k = r.below(files.len());
        bend(&mut b, &mut r, &files[k].1);
        let h = HELD.get().0;
        HELD.set((h, h));
        let t = Instant::now();
        let x = catch_unwind(AssertUnwindSafe(|| go(p, b, &mut r)));
        let bad = x.err().map(|e| {
            *p = Painter::new();
            e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
        });
        (bad.map(|b| format!("{}: {b}", LAST.with(|l| l.borrow().clone()))), t.elapsed(), HELD.get().1 - h)
    };
    std::panic::set_hook(Box::new(|p| {
        LAST.with(|l| *l.borrow_mut() = p.location().map(|l| format!("{}:{}", l.file().rsplit("papermoth").next().unwrap_or(""), l.line())).unwrap_or_default());
        if std::env::var_os("RUST_BACKTRACE").is_some() {
            eprintln!("{p}\n{}", std::backtrace::Backtrace::force_capture());
        }
    }));
    if a.get(1).is_some_and(|x| x == "case") {
        let (i, seed): (usize, u64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
        println!("{}", files[i].0);
        if let Some(to) = a.get(4) {
            let mut r = Rng(seed ^ ((i as u64) << 40));
            let mut b = files[i].1.clone();
            let k = r.below(files.len());
            bend(&mut b, &mut r, &files[k].1);
            std::fs::write(to, b).unwrap();
        }
        let (bad, t, m) = run(&mut Painter::new(), i, seed);
        println!("{bad:?} in {t:?} with {} MB", m as usize / MB);
        return;
    }
    let secs: u64 = a.get(1).map_or(60, |s| s.parse().unwrap());
    let threads: usize = a.get(2).map_or(3, |s| s.parse().unwrap());
    let next = AtomicU64::new(a.get(3).map_or(1, |s| s.parse().unwrap()));
    let first = next.load(Relaxed);
    // What fell over where: how often, and one case of it.
    let bad: Mutex<BTreeMap<String, (usize, String)>> = Mutex::default();
    let slow: Mutex<Vec<(Duration, String)>> = Mutex::default();
    let big: Mutex<Vec<(isize, String)>> = Mutex::default();
    let began = Instant::now();
    let over = AtomicUsize::new(0);
    // Who works on something since when.
    let busy: Vec<(AtomicU64, AtomicU64)> = (0..threads).map(|_| Default::default()).collect();
    std::thread::scope(|s| {
        for w in &busy {
            let (next, bad, slow, big, over, run, files) = (&next, &bad, &slow, &big, &over, &run, &files);
            // With the stack of the thread that draws the window; the workers have twice as much.
            std::thread::Builder::new()
                .stack_size(8 << 20)
                .spawn_scoped(s, move || {
                    w.0.store(signals::me(), Relaxed);
                    let mut p = Painter::new();
                    while began.elapsed() < Duration::from_secs(secs) {
                        let seed = next.fetch_add(1, Relaxed);
                        let i = Rng(seed).below(files.len());
                        w.1.store(began.elapsed().as_millis() as u64 + 1, Relaxed);
                        let (b, t, m) = run(&mut p, i, seed);
                        w.1.store(0, Relaxed);
                        let what = format!("case {i} {seed}, {}", files[i].0.rsplit('/').next().unwrap_or(""));
                        if let Some(b) = b {
                            let mut v = bad.lock().unwrap();
                            let e = v.entry(b.chars().take(160).collect()).or_insert((0, what.clone()));
                            e.0 += 1;
                        }
                        if t > Duration::from_secs(2) {
                            slow.lock().unwrap().push((t, what.clone()));
                        }
                        if m > 700 * MB as isize {
                            big.lock().unwrap().push((m, what));
                        }
                    }
                    over.fetch_add(1, Relaxed);
                })
                .unwrap();
        }
        s.spawn(|| {
            while over.load(Relaxed) < threads {
                std::thread::sleep(Duration::from_millis(500));
                let now = began.elapsed().as_millis() as u64;
                for w in &busy {
                    let t = w.1.load(Relaxed);
                    if t > 0 && now.saturating_sub(t) > 25_000 {
                        signals::poke(w.0.load(Relaxed));
                    }
                }
            }
        });
    });
    println!("{} broken files in {:?}", next.load(Relaxed) - first, began.elapsed());
    let mut v: Vec<_> = bad.into_inner().unwrap().into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1.0));
    println!("== {} kinds of faults", v.len());
    v.iter().for_each(|(w, (n, c))| println!("{n:>5} x {w}\n        {c}"));
    let mut v = slow.into_inner().unwrap();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    println!("== {} took longer than two seconds", v.len());
    v.iter().take(20).for_each(|(t, c)| println!("  {t:?} {c}"));
    let mut v = big.into_inner().unwrap();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    println!("== {} took more than 700 MB", v.len());
    v.iter().take(20).for_each(|(m, c)| println!("  {} MB {c}", *m as usize / MB));
}
thread_local! { static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
