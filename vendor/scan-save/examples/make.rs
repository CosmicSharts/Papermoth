//! Makes PDFs from pretend scans, all the way: page, scanner, clean-up, reading, file.
//! `make <folder>`

use samples::scene::{Item, Lid, Scan};
use samples::{Sheet, pages};
use scan_engine::{Cancel, CleanUp, Look, ReadSettings, Reading, clean, read, warm_up};
use scan_save::{Date, Details, Page, Pdf, Ready, suggest, whole_file};
use std::time::Instant;

fn main() {
    let folder = std::path::PathBuf::from(std::env::args().nth(1).expect("a folder"));
    warm_up(&ReadSettings::default(), &Cancel::new());
    let list: [(&str, Vec<Sheet>, Look); 5] = [
        ("letter", vec![pages::letter(1, 300.), pages::letter(2, 300.)], Look::Auto),
        ("arabic", vec![pages::letter_ar(0, 300.)], Look::Auto),
        ("invoice", vec![pages::invoice(1, 300.)], Look::Auto),
        ("invoice two shades", vec![pages::invoice(1, 300.)], Look::BlackWhite),
        ("magazine", vec![pages::magazine(0, 300.)], Look::Auto),
    ];
    for (name, sheets, look) in list {
        let mut done = vec![];
        for (k, s) in sheets.iter().enumerate() {
            let scan = Scan { lid: Lid::White, seed: k as u64, specks: 60, ..Default::default() };
            let picture = scan.of(&[Item { sheet: s, x: 106., y: 147., tilt: 0.8 }]);
            let c = clean(&picture, &CleanUp { look, ..Default::default() }, &Cancel::new()).unwrap();
            let r = read(&c.picture, &ReadSettings::default(), &Cancel::new()).unwrap();
            done.push((Ready::new(&c.picture, 75), r));
        }
        let texts: Vec<&Reading> = done.iter().map(|d| &d.1).collect();
        let title = suggest(&texts, &Date::now());
        let t = Instant::now();
        let to = folder.join(format!("{name}.pdf"));
        whole_file(&to, |w| {
            let mut pdf = Pdf::new(w, Details { title: title.clone(), program: "Platen".into(), made: Date::now() })?;
            for (image, text) in &done {
                pdf.page(&Page { image, text: Some(text) })?;
            }
            pdf.finish()?;
            Ok(())
        })
        .unwrap();
        println!("{name}: \"{title}\", {} KB, {} ms", std::fs::metadata(&to).unwrap().len() / 1000, t.elapsed().as_millis());
    }
}
