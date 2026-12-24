use papermoth_core::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Doc::open(std::fs::read(&a[1]).unwrap(), "").unwrap();
    std::fs::write(&a[2], d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() })).unwrap();
}
