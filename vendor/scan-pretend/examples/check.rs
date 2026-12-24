//! Tries on another computer what cannot be tried here.
//!
//! `check make <folder>` on the Mac draws pages, with their true text beside them, and one picture of
//! every other kind. `check <folder> [address]` on the other computer opens, cleans, reads and saves
//! them, scans from a pretend scanner of its own and from the one at the address, and looks for scanners
//! on a cable. It asks those only what they can do and never scans from them.

use pretend_scanner::{Build, Habits, Pretend};
use samples::scene::{Item, Lid, Scan};
use samples::{apart, pages, plain};
use scan_engine::*;
use scan_save::{Date, Details, Page as Leaf, Pdf, Ready, suggest, whole_file};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn make(to: &Path) {
    let (p, k) = (to.join("pages"), to.join("kinds"));
    std::fs::create_dir_all(&p).unwrap();
    std::fs::create_dir_all(&k).unwrap();
    for (name, s) in [("1 letter", pages::letter(1, 300.)), ("2 letter", pages::letter(2, 300.)), ("3 invoice", pages::invoice(1, 300.)), ("4 arabic", pages::letter_ar(0, 300.))] {
        let scan = Scan { lid: Lid::White, seed: 1, specks: 60, ..Default::default() };
        let picture = scan.of(&[Item { sheet: &s, x: 106., y: 147., tilt: 0.8 }]);
        std::fs::write(p.join(format!("{name}.jpg")), picture.to_jpeg(85)).unwrap();
        std::fs::write(p.join(format!("{name}.txt")), s.lines.join("\n")).unwrap();
    }
    for kind in ["heic", "tiff", "gif", "bmp", "png"] {
        let to = k.join(format!("letter.{kind}"));
        let ok = std::process::Command::new("sips").args(["-s", "format", kind, "-Z", "1200"]).arg(p.join("1 letter.jpg")).arg("--out").arg(&to).output().is_ok_and(|o| o.status.success());
        println!("{}: {ok}", to.display());
    }
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "make" {
        return make(Path::new(&a[1]));
    }
    let folder = PathBuf::from(&a[0]);
    let mut bad = 0;
    let mut say = |ok: bool, what: String| {
        println!("{} {what}", if ok { "ok  " } else { "BAD " });
        bad += u32::from(!ok);
    };
    let go = Cancel::new;

    let l = languages();
    say(l.is_ok(), format!("languages it can read: {l:?}"));
    let t = Instant::now();
    warm_up(&ReadSettings::default(), &go());
    println!("     reader ready after {:?}", t.elapsed());

    let mut done = vec![];
    for f in files(&folder.join("pages")).iter().filter(|f| f.extension().is_some_and(|e| e == "jpg")) {
        let name = f.file_stem().unwrap().to_string_lossy().into_owned();
        let truth: Vec<String> = std::fs::read_to_string(f.with_extension("txt")).unwrap().lines().map(String::from).collect();
        let t = Instant::now();
        let p = Picture::open(&std::fs::read(f).unwrap()).unwrap();
        let opened = t.elapsed();
        let c = clean(&p, &CleanUp::default(), &go()).unwrap();
        let cleaned = t.elapsed();
        match read(&c.picture, &ReadSettings::default(), &go()) {
            Ok(r) => {
                let text = plain(&r.text());
                let letters: usize = truth.iter().map(|l| plain(l).len()).sum();
                let wrong: usize = truth.iter().map(|l| apart(&plain(l), &text)).sum();
                say(wrong * 100 < letters * 5, format!("{name}: {wrong} of {letters} letters wrong; opened {opened:?}, cleaned {:?}, read {:?}", cleaned - opened, t.elapsed() - cleaned));
                if wrong * 100 >= letters {
                    println!("     {}", r.text().replace('\n', " | "));
                }
                done.push((Ready::new(&c.picture, 75), r));
            }
            Err(e) => say(false, format!("{name}: {e:?}")),
        }
    }
    let texts: Vec<&Reading> = done.iter().map(|d| &d.1).collect();
    let title = suggest(&texts, &Date::now());
    let to = folder.join("out").join(format!("{title}.pdf"));
    let t = Instant::now();
    let r = whole_file(&to, |w| {
        let mut pdf = Pdf::new(w, Details { title: title.clone(), program: "Platen".into(), made: Date::now() })?;
        for (image, text) in &done {
            pdf.page(&Leaf { image, text: Some(text) })?;
        }
        pdf.finish().map(|_| ())
    });
    say(r.is_ok(), format!("saved {} in {:?}: {r:?}, {} KB", to.display(), t.elapsed(), std::fs::metadata(&to).map_or(0, |m| m.len() / 1000)));

    for f in files(&folder.join("kinds")) {
        let t = Instant::now();
        let r = Picture::open(&std::fs::read(&f).unwrap()).map(|p| (p.width, p.height, p.colour, p.dpi));
        say(r.is_ok(), format!("{}: {r:?} in {:?}", f.file_name().unwrap().to_string_lossy(), t.elapsed()));
    }

    let page = |o: &pretend_scanner::Order| Picture::filled(o.width * o.dpi / 300, o.height * o.dpi / 300, true, o.dpi as f32, 200).to_jpeg(80);
    let p = Pretend::start(Habits { build: Build::BothSides, ..Default::default() }, 2, Arc::new(page)).unwrap();
    for address in [Some(p.address()), a.get(1).cloned()].into_iter().flatten() {
        let t = Instant::now();
        let s = match at_address(&address, &go()) {
            Ok(s) => s,
            Err(e) => {
                say(false, format!("{address}: {e:?}"));
                continue;
            }
        };
        let can = abilities(&s, &go());
        let mut n = 0;
        let source = if can.as_ref().is_ok_and(|c| c.feeder.is_some()) { Source::Feeder } else { Source::Glass };
        let r = scan(&s, &Settings { source, both_sides: source == Source::Feeder, ..Default::default() }, &go(), &mut |e| {
            if let Event::Page(p) = e {
                n += u32::from(p.whole);
            }
        });
        say(r.as_ref() == Ok(&n) && n > 0, format!("{address}: {} gave {n} pages in {:?}: {r:?}", s.name, t.elapsed()));
    }

    println!("     looking for scanners, on a cable too");
    let (tx, rx) = std::sync::mpsc::channel();
    let _finder = find(move |f| drop(tx.send(f)));
    let start = Instant::now();
    while let Ok(f) = rx.recv_timeout(Duration::from_secs(8).saturating_sub(start.elapsed())) {
        println!("     {:?}: {f:?}", start.elapsed());
        if let Found::Here(s) = f
            && matches!(s.link, Link::Cable { .. })
        {
            println!("     can: {:?}", abilities(&s, &go()));
        }
    }
    println!("{bad} bad");
    std::process::exit(bad.min(1) as i32);
}
