//! Opens every file in a list, saves it in several ways, and compares the pictures.
//! roundtrip <list.txt> [seconds] [threads]
use papermoth_core::crypt::{Allowed, NewLock};
use papermoth_core::render::{Paint, Painter};
use papermoth_core::*;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn shots(p: &mut Painter, d: &Doc) -> Vec<Vec<u8>> {
    let ids = d.page_ids();
    let n = ids.len();
    let mut at = vec![0, n / 2, n - 1];
    at.dedup();
    at.iter().map(|i| p.whole(d, ids[*i], 0.7, &Paint::default()).rgba).collect()
}
fn off(a: &[Vec<u8>], b: &[Vec<u8>]) -> usize {
    if a.len() != b.len() { return usize::MAX }
    a.iter().zip(b).map(|(a, b)| if a.len() != b.len() { 1 << 30 } else { a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 2).count() }).sum()
}
fn check(path: &str, p: &mut Painter) -> Result<(usize, usize), String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let size = data.len();
    let mut d = Doc::open(data, "").map_err(|e| format!("open: {e:?}"))?;
    let a = shots(p, &d);
    let info = d.add(dict! {"Title" => text("Renamed – é")});
    let had = d.trailer().get("Info").is_some();
    if !had { d.set_trailer("Info", info) } else { let i = d.trailer().id("Info").unwrap(); d.edit(i, |x| { x.set("Title", text("Renamed – é")); }); }
    let mut bad = vec![];
    let mut out = 0;
    for (n, o, pw) in [
        ("append", SaveOptions::default(), ""),
        ("anew", SaveOptions { rewrite: true, ..Default::default() }, ""),
        ("lock256", SaveOptions { security: Security::Lock(NewLock { open: "sésame".into(), owner: "boss".into(), allowed: Allowed::default(), strong: true }), ..Default::default() }, "sésame"),
        ("lock128", SaveOptions { security: Security::Lock(NewLock { open: "sesame".into(), owner: "boss".into(), allowed: Allowed::default(), strong: false }), ..Default::default() }, "boss"),
    ] {
        let b = d.to_bytes(&o);
        if n == "anew" { out = b.len() }
        if n.starts_with("lock") && Doc::open(b.clone(), "wrong").err() != Some(OpenError::Password) { bad.push(format!("{n}: opened with a wrong password")) }
        match Doc::open(b, pw) {
            Err(e) => bad.push(format!("{n}: {e:?}")),
            Ok(e) => {
                let t = e.trailer().get("Info").map(|i| e.text(e.res(i).as_dict().unwrap_or(&Dict::new()), "Title"));
                if t != Some(Some("Renamed – é".into())) { bad.push(format!("{n}: title {t:?}")) }
                if e.was_repaired() { bad.push(format!("{n}: needed repair")) }
                let k = off(&a, &shots(p, &e));
                if k > 0 { bad.push(format!("{n}: {k} pixels differ")) }
            }
        }
    }
    if bad.is_empty() { Ok((size, out)) } else { Err(bad.join("; ")) }
}
fn main() {
    let mut a = std::env::args().skip(1);
    let list = std::fs::read_to_string(a.next().unwrap()).unwrap();
    let secs: u64 = a.next().map_or(50, |s| s.parse().unwrap());
    let threads: usize = a.next().map_or(8, |s| s.parse().unwrap());
    let files: Vec<&str> = list.lines().collect();
    let (next, good) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let bad = Mutex::new(vec![]);
    let sizes = Mutex::new((0usize, 0usize));
    let t = Instant::now();
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|s| for _ in 0..threads { s.spawn(|| {
        let mut p = Painter::new();
        while t.elapsed() < Duration::from_secs(secs) {
            let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
            match catch_unwind(AssertUnwindSafe(|| check(f, &mut p))) {
                Ok(Ok((a, b))) => { good.fetch_add(1, Ordering::Relaxed); let mut s = sizes.lock().unwrap(); s.0 += a; s.1 += b; }
                Ok(Err(e)) => bad.lock().unwrap().push(format!("{f}\n      {e}")),
                Err(e) => { bad.lock().unwrap().push(format!("{f}\n      PANIC {}", e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())); p = Painter::new() }
            }
        }
    }); });
    let s = sizes.lock().unwrap();
    println!("{} good, {} bad, of {} listed, in {:?}; {} MB in, {} MB written anew", good.load(Ordering::Relaxed), bad.lock().unwrap().len(), files.len(), t.elapsed(), s.0 >> 20, s.1 >> 20);
    for b in bad.lock().unwrap().iter().take(12) { println!("  {b}") }
}
