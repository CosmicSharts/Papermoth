//! Looks for scanners and asks each what it can do and how it is. It never starts a scan.
//! `look` searches, `look <address>` asks one.

use scan_engine::*;
use std::time::{Duration, Instant};

fn ask(s: &Scanner) {
    let c = Cancel::new();
    let t = Instant::now();
    let can = abilities(s, &c);
    println!("   can, after {:?}: {can:?}", t.elapsed());
    let t = Instant::now();
    let now = state(s, &c);
    println!("   now, after {:?}: {now:?}", t.elapsed());
}

fn main() {
    if let Some(a) = std::env::args().nth(1) {
        let t = Instant::now();
        match at_address(&a, &Cancel::new()) {
            Ok(s) => {
                println!("{s:?} after {:?}", t.elapsed());
                ask(&s);
            }
            Err(e) => println!("{e} {} ({})", e.advice(), e.details()),
        }
        return;
    }
    let start = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    let _finder = find(move |f| {
        let _ = tx.send((Instant::now(), f));
    });
    while let Ok((at, f)) = rx.recv_timeout(Duration::from_secs(5).saturating_sub(start.elapsed())) {
        println!("{:?}: {f:?}", at - start);
        if let Found::Here(s) = f {
            ask(&s);
        }
    }
}
