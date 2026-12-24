//! Papermoth: pictures that were unpacked and scaled once, shared by all threads that draw the same file.
//!
//! A scanned page is one large picture. Without this every tile of the page, on every thread, would
//! unpack and scale the whole of it again.

use crate::image::Drawn;
use kurbo::Affine;
use rustc_hash::FxHashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// The picture at one scale, with what brings its own size back to that of the image. `None`: broken.
type Cell = Arc<OnceLock<Option<Arc<(Affine, Drawn)>>>>;

struct Slot {
    cell: Cell,
    file: u64,
    bytes: usize,
    used: u64,
}

#[derive(Default)]
struct Store {
    slots: FxHashMap<u128, Slot>,
    bytes: usize,
    clock: u64,
}

/// A memory of pictures ready to be drawn, up to a number of bytes.
pub struct Pictures {
    store: Mutex<Store>,
    most: usize,
}

impl Pictures {
    /// A memory that holds about this many bytes.
    pub fn new(most: usize) -> Self {
        Self {
            store: Mutex::default(),
            most,
        }
    }

    /// Forget all pictures of a file.
    pub fn forget(&self, file: u64) {
        let mut s = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        let mut gone = 0;
        s.slots.retain(|_, x| {
            if x.file == file {
                gone += x.bytes;
            }
            x.file != file
        });
        s.bytes -= gone;
    }

    /// How many bytes are held for one file.
    pub fn held(&self, file: u64) -> usize {
        let s = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        s.slots
            .values()
            .filter(|x| x.file == file)
            .map(|x| x.bytes)
            .sum()
    }

    /// How many bytes are held.
    pub fn bytes(&self) -> usize {
        self.store
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes
    }

    /// The picture with this key. The first thread to ask makes it, the others wait for it.
    pub(crate) fn get(
        &self,
        file: u64,
        key: u128,
        make: impl FnOnce() -> Option<(Affine, Drawn)>,
    ) -> Option<Arc<(Affine, Drawn)>> {
        let cell = {
            let mut s = self.store.lock().unwrap_or_else(PoisonError::into_inner);
            s.clock += 1;
            let now = s.clock;
            let slot = s.slots.entry(key).or_insert_with(|| Slot {
                cell: Cell::default(),
                file,
                bytes: 0,
                used: now,
            });
            slot.used = now;
            slot.cell.clone()
        };
        let mut mine = false;
        let ready = cell
            .get_or_init(|| {
                mine = true;
                make().map(Arc::new)
            })
            .clone();
        if mine && let Some(r) = &ready {
            let bytes = r.1.bytes();
            let mut s = self.store.lock().unwrap_or_else(PoisonError::into_inner);
            // It may have been forgotten while it was being made.
            if let Some(slot) = s.slots.get_mut(&key).filter(|x| Arc::ptr_eq(&x.cell, &cell)) {
                slot.bytes = bytes;
                s.bytes += bytes;
            }
            while s.bytes > self.most {
                let oldest = s
                    .slots
                    .iter()
                    .filter(|(k, x)| **k != key && x.bytes > 0)
                    .min_by_key(|(_, x)| x.used)
                    .map(|(k, _)| *k);
                let Some(k) = oldest else {
                    // This one alone is too large to be kept.
                    if bytes > self.most * 2 {
                        s.slots.remove(&key);
                        s.bytes -= bytes;
                    }
                    break;
                };
                if let Some(x) = s.slots.remove(&k) {
                    s.bytes -= x.bytes;
                }
            }
        }
        ready
    }
}
