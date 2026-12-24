//! Scanning from beginning to end: a scanner that does not exist is found on the network, asked for
//! a pile printed on both sides, and its pages become a document whose words can be found.
//! In a program of its own, as the place where scanners are looked for is a setting of the whole program.
//! So is the folder with unsaved work, which is tested here too.

mod drive;

use drive::Drive;
use kurbo::{Affine, Point};
use pretend_scanner::{Build, Habits, Order, Pretend, announce};
use papermoth_app::command::Cmd;
use papermoth_app::platform::Picked;
use papermoth_core::create;
use papermoth_core::render::{Paint, Painter};
use scan_engine::Picture;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

/// One test after the other.
static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Sheets that went into the feeder a little crooked.
fn paper(o: &Order) -> Vec<u8> {
    let n = o.page + 1;
    let t = format!("# Meeting notes, side {n}\n\nThe roof of the workshop was measured on Monday. It catches enough water for the garden in most months.\n\nThe tank arrives on the ninth, and the pipe is fitted the day after.\n");
    let doc = create::from_file("paper.md", t.as_bytes()).unwrap();
    let (w, h) = (o.width * o.dpi / 300, o.height * o.dpi / 300);
    let mid = Point::new(w as f64 / 2., h as f64 / 2.);
    let m = Affine::rotate_about(1.3f64.to_radians(), mid) * Affine::scale(o.dpi as f64 / 72.);
    let q = Painter::new().draw(&doc, doc.page_ids()[0], m, w as u16, h as u16, &Paint::default());
    let mut p = Picture::filled(w, h, o.colour, o.dpi as f32, 255);
    let c = p.channels();
    // Paper is never quite white.
    for (a, b) in p.pixels.chunks_exact_mut(c).zip(q.rgba.chunks_exact(4)) {
        for i in 0..c {
            a[i] = (b[i] as u32 * 232 / 255 + 6) as u8;
        }
    }
    p.to_jpeg(88)
}

#[test]
fn a_pile_becomes_a_document() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let p = Pretend::start(Habits { build: Build::BothSides, ..Default::default() }, 2, Arc::new(paper)).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let at = announce("Pretend 100 [A1B2C3]", p.port, false, stop.clone()).unwrap();
    // SAFETY: no other thread of this program reads settings yet.
    unsafe { std::env::set_var("PLATEN_MDNS", at.to_string()) };

    let mut d = Drive::test();
    d.run(Cmd::Scan);
    d.until("Finding the scanner", 20, |d| d.control("Pretend 100, Study").is_some());
    d.until("Asking what it can do", 20, |d| d.control("One side").is_some());
    assert!(d.press("One side"));
    assert!(d.press("Both sides"), "{}", d.state());
    assert!(d.press("Scan"));
    d.until("Scanning four sides", 90, |d| d.control("Make PDF of 4 Pages").is_some());
    let o = p.orders();
    assert!(o.iter().all(|o| o.feeder), "{o:?}");
    // The button works once the scanner is done and all pages are clean.
    d.until("Making the document", 60, |d| {
        d.press("Make PDF of 4 Pages");
        d.app().dialog.is_none()
    });
    d.ready();
    assert_eq!(d.tab().doc.page_count(), 4, "{}", d.state());
    if cfg!(target_os = "macos") {
        for i in 0..4 {
            let w = d.words(i);
            assert!(w.contains(&format!("side {}", i + 1)), "page {}: {w}", i + 1);
            assert!(w.contains("workshop"), "page {}: {w}", i + 1);
        }
        let name = d.tab().name.clone();
        println!("named “{name}”");
    }

    // Two more sheets, one side each, go behind the second page of the same document.
    p.load(2);
    d.run(Cmd::Scan);
    d.until("Finding the scanner again", 20, |d| d.control("Pretend 100, Study").is_some());
    d.until("Asking what it can do", 20, |d| d.control("Both sides").is_some());
    d.must("Both sides");
    d.steps(3);
    d.must("One side");
    let name = d.tab().name.clone();
    d.must(&name);
    d.must("after page");
    d.key("cmd+a");
    d.text("2");
    d.key("Tab");
    d.must("Scan");
    d.until("Scanning two sides", 90, |d| d.control("Add the Pages").is_some() && p.orders().len() == 2);
    d.until("Adding the pages", 60, |d| {
        d.press("Add the Pages");
        d.app().dialog.is_none()
    });
    d.ready();
    let (n, tabs) = (d.tab().doc.page_count(), d.app().tabs.len());
    assert_eq!((n, tabs), (6, 1), "{}", d.state());
    if cfg!(target_os = "macos") {
        // Old pages one and two, then the new ones, then the rest.
        let sides: Vec<String> = (0..6).map(|i| d.words(i).split("side ").nth(1).unwrap_or("?").chars().take(1).collect()).collect();
        assert_eq!((&sides[0][..], &sides[1][..], &sides[4][..], &sides[5][..]), ("1", "2", "3", "4"), "{sides:?}");
    }
    stop.store(true, SeqCst);
}

/// Photos of pages dropped on the window become pages too; without a scanner.
#[test]
fn photos_of_pages_become_a_document() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the tests of this program run one after the other. Nothing answers at this address.
    unsafe { std::env::set_var("PLATEN_MDNS", "127.0.0.1:9") };
    let mut d = Drive::test();
    d.run(Cmd::Scan);
    let photo = |page| {
        let o = Order { feeder: false, back: false, page, dpi: 150, colour: true, width: 2480, height: 3508 };
        Picked { name: format!("photo {page}.jpg"), path: None, bytes: Some(Arc::new(paper(&o))) }
    };
    d.app().let_fall(vec![photo(0), photo(1)]);
    d.until("Cleaning two photos", 60, |d| d.control("Make PDF of 2 Pages").is_some());
    assert_eq!((d.app().tabs.len(), d.title()), (0, "Scan".to_string()), "{}", d.state());
    d.until("Making the document", 60, |d| {
        d.press("Make PDF of 2 Pages");
        d.app().dialog.is_none()
    });
    d.ready();
    assert_eq!(d.tab().doc.page_count(), 2, "{}", d.state());
    if cfg!(target_os = "macos") {
        assert!(d.words(1).contains("side 2") && d.words(1).contains("workshop"), "{}", d.words(1));
    }
}

/// A computer that lost its power: what was not saved is offered at the next start.
#[test]
fn unsaved_work_comes_back() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    // First the window: with it comes a folder for tests, so that nobody's own files are touched.
    let mut d = Drive::test();
    let dir = papermoth_app::platform::home().join("Recovery");
    assert!(dir.starts_with(std::env::temp_dir()), "{}", dir.display());
    let files = || std::fs::read_dir(&dir).map(|v| v.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".json") || n.ends_with(".data")).collect::<Vec<_>>()).unwrap_or_default();
    // The other test leaves some behind.
    for f in files() {
        std::fs::remove_file(dir.join(f)).unwrap();
    }
    let p = drive::temp("Tank.pdf");
    d.write("Tank", "# The tank\n\nIt holds two hundred litres.\n");
    d.answer(&p);
    d.run(Cmd::SaveAs);
    d.ready();
    d.run(Cmd::RotateRight);
    d.write("Never saved", "# The pump\n\nIt stands beside the tank.\n");
    // One that needs its password, and one so big that only the changes are kept.
    let lock = papermoth_core::crypt::NewLock { open: "water".into(), owner: String::new(), allowed: Default::default(), strong: true };
    let locked = drive::temp("Locked.pdf");
    let doc = papermoth_core::create::from_file("x.md", b"# The key\n\nIt hangs beside the door.\n").unwrap();
    std::fs::write(&locked, doc.to_bytes(&papermoth_core::SaveOptions { security: papermoth_core::Security::Lock(lock), ..Default::default() })).unwrap();
    d.open(vec![Picked::file(locked)]);
    d.fill("Password", "water");
    d.must("Open");
    d.ready();
    d.run(Cmd::RotateRight);
    let big = drive::temp("Big.pdf");
    let mut doc = papermoth_core::create::from_file("x.md", b"# The well\n\nIt is deep.\n").unwrap();
    let mut x = 7u64;
    let noise: Vec<u8> = (0..21 << 20).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect();
    doc.attach("noise.bin", &noise, "");
    std::fs::write(&big, doc.to_bytes(&Default::default())).unwrap();
    d.open(vec![Picked::file(big)]);
    d.run(Cmd::RotateRight);
    d.app().keep_recovery();
    d.until("Keeping the unsaved work", 60, |_| files().len() == 8);
    let kept: u64 = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.metadata().unwrap().len()).sum();
    assert!(kept < 5 << 20, "{kept}");
    drop(d);
    // A window of the same run belongs to those who are still at work.
    let mut d = Drive::test();
    d.app().recover();
    assert!(d.app().dialog.is_none(), "{}", d.state());
    // As if another run of the program had left them, one that is over.
    for f in files() {
        let (_, tab) = f.split_once('-').unwrap();
        std::fs::rename(dir.join(&f), dir.join(format!("cut-{tab}"))).unwrap();
    }
    std::fs::write(dir.join("cut.run"), "").unwrap();
    d.app().recover();
    d.steps(2);
    assert_eq!(d.title(), "Unsaved Work", "{}", d.state());
    // Escape throws nothing away.
    d.key("Escape");
    assert!(d.app().dialog.is_none() && files().len() == 8, "{}", d.state());
    std::fs::write(dir.join("cut.run"), "").unwrap();
    d.app().recover();
    d.steps(2);
    d.must("Open Them");
    d.ready();
    assert_eq!(d.title(), "Password", "{}", d.state());
    d.fill("Password", "water");
    d.must("Open");
    d.ready();
    let mut names: Vec<String> = d.app().tabs.iter().map(|t| t.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["Big (recovered).pdf", "Locked (recovered).pdf", "Never saved (recovered).pdf", "Tank (recovered).pdf"]);
    for t in &d.app().tabs {
        let turned = t.doc.rotation(t.doc.page_ids()[0]);
        assert_eq!(turned, if t.name.starts_with("Never") { 0 } else { 90 }, "{}", t.name);
    }
    let i = d.app().tabs.iter().position(|t| t.name.starts_with("Tank")).unwrap();
    d.run(Cmd::Tab(i as u8));
    let id = d.tab().page_id(0);
    assert_eq!(d.tab().doc.rotation(id), 90);
    assert!(d.words(0).contains("two hundred litres"));
    // The file itself is as it was, and nothing is offered twice.
    let doc = papermoth_core::Doc::open(std::fs::read(&p).unwrap(), "").unwrap_or_else(|_| panic!("the file"));
    assert_eq!(doc.rotation(doc.page_ids()[0]), 0);
    d.until("The rescued work is kept again", 60, |_| files().len() == 8 && files().iter().all(|f| !f.starts_with("cut")));
    assert!(!dir.join("cut.run").exists(), "{:?}", files());
}
