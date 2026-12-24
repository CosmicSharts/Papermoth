//! Looks for scanners on a cable and asks each what it can do. `cable scan <folder>` also scans one
//! page from a scanner whose name holds the word in PLATEN_CABLE_NAME, and from no other.

use scan_engine::*;
use std::time::{Duration, Instant};

fn main() {
    std::thread::spawn(|| {
        work();
        std::process::exit(0);
    });
    // The Mac tells its news on the main thread.
    #[cfg(target_os = "macos")]
    {
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFRunLoopRun();
        }
        loop {
            // SAFETY: a plain call on the main thread. It comes back when there is nothing to wait for.
            unsafe { CFRunLoopRun() };
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[cfg(not(target_os = "macos"))]
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn work() {
    let start = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    let _finder = find(move |f| {
        let _ = tx.send((Instant::now(), f));
    });
    let word = std::env::var("PLATEN_CABLE_NAME").unwrap_or_default();
    let mut mine = vec![];
    while let Ok((at, f)) = rx.recv_timeout(Duration::from_secs(8).saturating_sub(start.elapsed())) {
        println!("{:?}: {f:?}", at - start);
        if let Found::Here(s) = f
            && matches!(s.link, Link::Cable { .. })
            && (word.is_empty() || s.name.contains(&word))
        {
            let t = Instant::now();
            println!("   can, after {:?}: {:?}", t.elapsed(), abilities(&s, &Cancel::new()));
            println!("   now, after {:?}: {:?}", t.elapsed(), state(&s, &Cancel::new()));
            mine.push(s);
        }
    }
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("scan") {
        return;
    }
    let folder = std::path::PathBuf::from(args.next().expect("a folder"));
    let rest: Vec<String> = args.collect();
    let has = |w: &str| rest.iter().any(|r| r == w);
    let source = if has("feeder") || has("both") { Source::Feeder } else { Source::Auto };
    let set = Settings { source, both_sides: has("both"), ..Default::default() };
    let cancel = Cancel::new();
    // Never a scanner that was not named.
    let Some(s) = mine.iter().find(|s| !word.is_empty() && s.name.contains(&word)) else { return println!("no scanner called {word:?}") };
    let t = Instant::now();
    let r = scan(s, &set, &cancel, &mut |e| match e {
        Event::Stage(x) => {
            println!("{:?}: {}", t.elapsed(), x.words());
            if has("stop") && x != Stage::Connecting {
                let (c, t) = (cancel.clone(), t);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(400));
                    println!("{:?}: stop", t.elapsed());
                    c.cancel();
                });
            }
        }
        Event::Partly(_, n) => println!("{:?}: {n} rows", t.elapsed()),
        Event::Page(p) => {
            println!("{:?}: page {} {}x{} at {} dpi, back {}, whole {}, file {} KB", t.elapsed(), p.number, p.picture.width, p.picture.height, p.picture.dpi, p.back, p.whole, p.jpeg.as_ref().map_or(0, |j| j.len()) / 1000);
            std::fs::write(folder.join(format!("cable-{}.jpg", p.number)), p.jpeg.unwrap_or_else(|| p.picture.to_jpeg(85))).unwrap();
        }
    });
    println!("{:?}: {r:?}", t.elapsed());
}
