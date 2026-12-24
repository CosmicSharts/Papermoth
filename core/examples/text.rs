//! text <file> [pages]: print the text of pages; or time all pages of a file.
use papermoth_core::render::Painter;
use papermoth_core::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Doc::open(std::fs::read(&a[1]).unwrap(), "").unwrap();
    let mut p = Painter::new();
    let ids = d.page_ids();
    if let Some(n) = a.get(2) {
        for i in n.split(',').map(|s| s.parse::<usize>().unwrap()) {
            let (t, s) = p.text(&d, ids[i], &Default::default());
            println!("== page {} · {} letters, {} runs, {} blocks\n{}", i + 1, s.glyphs.len(), s.runs.len(), t.blocks.len(), t.string(0..t.len(), true));
        }
    } else {
        let t = std::time::Instant::now();
        let mut n = 0;
        for i in ids.iter() { n += p.text(&d, *i, &Default::default()).0.len(); }
        println!("{} pages, {n} letters in {:?}", ids.len(), t.elapsed());
    }
}
