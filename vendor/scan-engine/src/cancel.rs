use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Stops a scan or a long piece of work from another thread. Copies share the same switch.
#[derive(Clone, Default, Debug)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Relaxed)
    }
    /// An error when cancelled, for use with `?`.
    pub fn check(&self) -> Result<(), crate::Trouble> {
        if self.is_cancelled() { Err(crate::Trouble::Cancelled) } else { Ok(()) }
    }
    /// Sleep, but wake up at once when cancelled.
    pub fn sleep(&self, d: Duration) -> Result<(), crate::Trouble> {
        let end = Instant::now() + d;
        loop {
            self.check()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(Duration::from_millis(25)));
        }
    }
}
