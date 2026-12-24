//! Files that other programs change while they are open here.

use crate::app::App;
use crate::platform;
use crate::service::After;
use papermoth_core::Doc;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// How a file looks from outside: its length, and when it was written, in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    pub len: u64,
    at: i64,
}
impl Stamp {
    /// Shared drives round the time, and not always the same way.
    pub fn same(self, o: Self) -> bool {
        self.len == o.len && self.at.abs_diff(o.at) <= 2
    }
}

pub fn stamp(p: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(p).ok()?;
    let at = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    Some(Stamp { len: m.len(), at })
}

/// What to look at: the file of the document in front.
#[derive(Clone, PartialEq)]
struct Look {
    tab: u64,
    path: PathBuf,
    /// As it was the last time. Before the first look only the length is known.
    known: Option<Stamp>,
    bytes: u64,
}

/// Looks once a second, on a thread of its own, as a drive that has gone away can take long to
/// answer. The window is only woken when there is something to tell.
pub struct Watch(Arc<Mutex<Option<Look>>>);

impl Watch {
    pub fn new(send: impl Fn(After) + Send + 'static) -> Self {
        let at: Arc<Mutex<Option<Look>>> = Arc::default();
        if cfg!(not(target_arch = "wasm32")) {
            let theirs = Arc::downgrade(&at);
            let _ = std::thread::Builder::new().name("watch".into()).spawn(move || {
                let mut once: Option<(Look, Stamp)> = None;
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let Some(at) = theirs.upgrade() else { return };
                    let look = at.lock().ok().and_then(|l| l.clone());
                    drop(at);
                    let Some((l, s)) = look.and_then(|l| stamp(&l.path).map(|s| (l, s))) else {
                        once = None;
                        continue;
                    };
                    if l.known.map_or(l.bytes == s.len, |k| k.same(s)) {
                        once = None;
                        if l.known.is_none() {
                            send(Box::new(move |app: &mut App| {
                                if let Some(t) = app.tabs.iter_mut().find(|t| t.id == l.tab && t.disk.is_none() && !t.saving) {
                                    t.disk = Some(s);
                                }
                            }));
                        }
                    } else if once.as_ref().is_some_and(|o| *o == (l.clone(), s)) {
                        once = None;
                        send(Box::new(move |app: &mut App| app.changed_outside(l, s)));
                    } else {
                        // Whoever is writing may not be done yet, so only what looks the same twice counts.
                        once = Some((l, s));
                    }
                }
            });
        }
        Self(at)
    }
}

pub fn frame(app: &App) {
    let look = app.tabs.get(app.now).filter(|t| !t.saving).and_then(|t| Some(Look { tab: t.id, path: t.path.clone()?, known: t.disk, bytes: t.bytes as u64 }));
    if let Ok(mut l) = app.s.watch.0.lock()
        && *l != look
    {
        *l = look;
    }
}

impl App {
    fn changed_outside(&mut self, l: Look, now: Stamp) {
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == l.tab) else { return };
        if t.saving || t.path.as_ref() != Some(&l.path) || t.disk != l.known {
            return;
        }
        t.disk = Some(now);
        let (doc, password, bytes) = (t.doc.clone(), t.password.clone(), t.bytes);
        let send = self.s.service.sender();
        self.opening += 1;
        platform::spawn(move || {
            let data = platform::load(&l.path).ok();
            // Only touched, or written again just as it was.
            let same = data.as_ref().is_none_or(|d| d.as_ref().len() == bytes && d.as_ref().starts_with(doc.file().as_ref()));
            let new = data.filter(|_| !same).and_then(|d| Doc::open(d, &password).ok());
            send(Box::new(move |app: &mut App| {
                app.opening -= 1;
                if !same {
                    app.new_version(l.tab, new);
                }
            }));
        });
    }

    /// Show the new version of a file at once if nothing of one's own is in the way; otherwise say so.
    fn new_version(&mut self, tab: u64, new: Option<Doc>) {
        let busy = self.dialog.is_some();
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) else { return };
        let calm = !busy && !t.is_dirty() && !t.saving && t.act.is_idle() && t.popup.is_none() && t.reading.is_none();
        match new.filter(|_| calm) {
            Some(d) => {
                t.renew("New Version of the File", d);
                let text = format!("Another program has changed “{}”. This is the new version.", t.name);
                self.say(&text, false);
            }
            None => {
                t.outside = true;
                t.hushed.remove("outside");
            }
        }
    }
}
