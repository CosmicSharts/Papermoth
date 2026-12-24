//! The same work for many things, on several processors at once where there are some.

use crate::render::Painter;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

/// How many to use without making the computer slow for everything else.
pub fn threads() -> usize {
    if cfg!(target_arch = "wasm32") { 1 } else { std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 8)) }
}

/// Do `f` for each thing. `step` is called after each and stops everything by answering `false`.
pub fn each<T: Sync, R: Send>(v: &[T], step: &(dyn Fn() -> bool + Sync), f: impl Fn(&mut Painter, usize, &T) -> R + Sync) -> Option<Vec<R>> {
    let n = threads().min(v.len());
    if n <= 1 {
        let mut p = Painter::new();
        let mut out = Vec::with_capacity(v.len());
        for (i, x) in v.iter().enumerate() {
            out.push(f(&mut p, i, x));
            if !step() {
                return None;
            }
        }
        return Some(out);
    }
    let at = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let out: Mutex<Vec<Option<R>>> = Mutex::new(v.iter().map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..n {
            // Some pages nest deeply.
            let _ = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(s, || {
                let mut p = Painter::new();
                loop {
                    let i = at.fetch_add(1, Relaxed);
                    if i >= v.len() || stop.load(Relaxed) {
                        break;
                    }
                    let r = f(&mut p, i, &v[i]);
                    if let Ok(mut o) = out.lock() {
                        o[i] = Some(r);
                    }
                    if !step() {
                        stop.store(true, Relaxed);
                    }
                }
            });
        }
    });
    if stop.load(Relaxed) {
        return None;
    }
    out.into_inner().ok()?.into_iter().collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn in_order() {
        let v: Vec<usize> = (0..200).collect();
        assert_eq!(super::each(&v, &|| true, |_, _, x| x * 2), Some(v.iter().map(|x| x * 2).collect()));
        assert_eq!(super::each(&v, &|| false, |_, _, x| x * 2), None);
    }
}
