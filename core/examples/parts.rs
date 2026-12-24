//! Draw a page whole and in parts, and tell whether both are the same.
//! parts <file> [page from 1] [scale]...
use papermoth_core::render::{Paint, Painter};
use papermoth_core::{Doc, create};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = std::fs::read(&a[0]).expect("a file");
    let doc = if data.starts_with(b"%PDF") { Doc::open(data, "").expect("a PDF") } else { create::from_file(&a[0], &data).expect("a document") };
    let n: usize = a.get(1).map_or(1, |v| v.parse().unwrap());
    let page = doc.page_ids()[n - 1];
    let (w, h) = doc.page_size(page);
    println!("{w} x {h} points");
    let scales: Vec<f64> = if a.len() > 2 { a[2..].iter().map(|v| v.parse().unwrap()).collect() } else { vec![0.5, 1., 1.5, 2., 3.] };
    let mut p = Painter::new();
    let dark = |v: &[u8]| v.chunks_exact(4).filter(|c| c[..3] != [255, 255, 255]).count();
    for s in scales {
        let t = std::time::Instant::now();
        let all = p.whole(&doc, page, s, &Paint::default());
        let whole = t.elapsed();
        println!("{s}: {} x {}, {} marked, {:.1} ms", all.w, all.h, dark(&all.rgba), whole.as_secs_f64() * 1000.);
        let (pw, ph) = (260usize, 150usize);
        let (mut bad, mut worst, mut parts, mut sum) = (0, 0, 0, 0);
        let t = std::time::Instant::now();
        for y in (0..all.h).step_by(ph) {
            for x in (0..all.w).step_by(pw) {
                let (tw, th) = (pw.min(all.w - x), ph.min(all.h - y));
                let q = p.tile(&doc, page, s, x as f64, y as f64, tw as u16, th as u16, &Paint::default());
                parts += 1;
                sum += dark(&q.rgba);
                for r in 0..th {
                    let i = ((y + r) * all.w + x) * 4;
                    for (a, b) in all.rgba[i..i + tw * 4].iter().zip(&q.rgba[r * tw * 4..(r + 1) * tw * 4]) {
                        let d = a.abs_diff(*b);
                        bad += (d > 24) as usize;
                        worst = worst.max(d);
                    }
                }
            }
        }
        println!("    {parts} parts, {sum} marked, {bad} values differ, at most by {worst}, {:.1} ms", t.elapsed().as_secs_f64() * 1000.);
    }
}
