//! Which fonts of this computer stand in for those a document only names, and how long reading them takes.
//! fonts [NAME]...
use papermoth_core::fonts::{East, library};

fn main() {
    let t = std::time::Instant::now();
    let lib = library();
    println!("{} families in {:.0} ms", lib.families().len(), t.elapsed().as_secs_f64() * 1000.);
    for land in [East::Japan, East::China, East::Taiwan, East::Korea] {
        for (serif, bold) in [(false, false), (false, true), (true, false), (true, true)] {
            let t = std::time::Instant::now();
            let f = lib.east(land, serif, bold);
            let kind = if serif { "serif" } else { "plain" };
            let heavy = if bold { "bold" } else { "normal" };
            println!("{land:?} {kind} {heavy}: {f:?}, {:.1} ms", t.elapsed().as_secs_f64() * 1000.);
        }
    }
    for n in std::env::args().skip(1) {
        println!("{n}: {:?}", lib.named(&n, n.to_lowercase().contains("bold"), n.to_lowercase().contains("italic")));
    }
}
