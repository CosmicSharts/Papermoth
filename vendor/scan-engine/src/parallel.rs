//! Spreading work over the processor's cores.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// How many threads to use for one page.
pub(crate) fn threads() -> usize {
    if cfg!(target_arch = "wasm32") {
        return 1;
    }
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.load(Relaxed);
    if n > 0 {
        return n;
    }
    let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    N.store(n, Relaxed);
    n
}

/// Do `f` for each number below `n`, on several threads, and collect the results in order.
pub(crate) fn map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = threads().min(n);
    if threads <= 1 {
        return (0..n).map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let mut all: Vec<Option<T>> = (0..n).map(|_| None).collect();
    let parts = std::thread::scope(|s| {
        let work = || {
            let mut mine = vec![];
            loop {
                let i = next.fetch_add(1, Relaxed);
                if i >= n {
                    return mine;
                }
                mine.push((i, f(i)));
            }
        };
        let others: Vec<_> = (1..threads).map(|_| s.spawn(work)).collect();
        let mut parts = vec![work()];
        for o in others {
            match o.join() {
                Ok(p) => parts.push(p),
                Err(e) => std::panic::resume_unwind(e),
            }
        }
        parts
    });
    for (i, t) in parts.into_iter().flatten() {
        all[i] = Some(t);
    }
    all.into_iter().flatten().collect()
}

/// Cut a buffer of rows into bands and work on them at the same time. `f` gets the number of the first
/// row of its band, and the band.
pub(crate) fn bands<T: Send>(data: &mut [T], stride: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    if stride == 0 || data.is_empty() {
        return;
    }
    let rows = data.len() / stride;
    let threads = threads();
    if threads <= 1 || rows < 64 {
        f(0, data);
        return;
    }
    let each = rows.div_ceil(threads * 3).max(16);
    let list = std::sync::Mutex::new(data.chunks_mut(each * stride).enumerate());
    let work = || {
        loop {
            let Some((i, band)) = list.lock().ok().and_then(|mut l| l.next()) else { return };
            f(i * each, band);
        }
    };
    std::thread::scope(|s| {
        for _ in 1..threads {
            s.spawn(work);
        }
        work();
    });
}
