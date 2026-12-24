//! Opening and saving, with a way back whatever happens.

use crate::app::App;
use crate::dialogs::{self, Say};
use crate::platform::{self, Ask, Picked};
use crate::prefs::Recent;
use crate::tab::Tab;
use crate::view::{Spot, View};
use papermoth_core::write::Security;
use papermoth_core::{Doc, OpenError, PdfData, SaveOptions};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What opening a file gave.
pub enum Opened {
    Doc(Box<Doc>, String),
    /// Made just now from something that is not a PDF.
    Made(Box<Doc>),
    Password(PdfData),
    Bad(String),
}

/// Read a file of any kind that can become a document.
pub fn read(f: &Picked, password: &str) -> Opened {
    let ext = f.ext();
    let data: PdfData = match (&f.bytes, &f.path) {
        (Some(b), _) => (**b).clone().into(),
        (None, Some(p)) => match platform::load(p) {
            Ok(d) => d,
            Err(e) => return Opened::Bad(plain_error(&e, &f.name)),
        },
        _ => return Opened::Bad("There is nothing to open.".into()),
    };
    let head = &data.as_ref()[..data.as_ref().len().min(1024)];
    let pdf = head.windows(5).any(|w| w == b"%PDF-") || ext == "pdf";
    if !pdf {
        // What a web page or a note refers to stands beside it.
        let dir = f.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
        let find = |n: &str| -> Option<Vec<u8>> {
            let n = n.trim_start_matches("./");
            if n.contains("..") || n.contains(':') || n.starts_with(['/', '\\']) {
                return None;
            }
            std::fs::read(dir.as_ref()?.join(n.replace("%20", " "))).ok()
        };
        let g = crate::create::known(f.clone());
        let bytes = g.bytes.clone();
        let b: &[u8] = bytes.as_ref().map_or(data.as_ref(), |b| b.as_slice());
        return match papermoth_core::create::from_file_with(&g.name, b, &Default::default(), &find) {
            Ok(d) => Opened::Made(Box::new(d)),
            Err(e) => Opened::Bad(e),
        };
    }
    match Doc::open(data.clone(), password) {
        Ok(d) => Opened::Doc(Box::new(d), password.into()),
        Err(OpenError::Password) => Opened::Password(data),
        Err(e) => Opened::Bad(e.to_string()),
    }
}

/// What went wrong with a file, in plain words.
pub fn plain_error(e: &std::io::Error, name: &str) -> String {
    use std::io::ErrorKind::*;
    if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) {
        return format!("Another program has “{name}” open and lets nobody else write to it. Close it there, or save yours under another name.");
    }
    match e.kind() {
        NotFound => format!("“{name}” is no longer there."),
        PermissionDenied => format!("The system does not allow access to “{name}”."),
        StorageFull => "The disk is full.".into(),
        ReadOnlyFilesystem => "That disk can only be read, not written to.".into(),
        TimedOut | NotConnected | HostUnreachable | NetworkUnreachable | NetworkDown => "The network drive does not answer.".into(),
        _ => format!("“{name}”: {e}"),
    }
}

impl App {
    pub fn ask_open(&mut self) {
        let a = Ask::new("Open", &[platform::READABLE]).within(&self.s.prefs.last_folder.clone());
        platform::ask_open(self, a, true, |app, v| app.open_all(v));
    }

    pub fn open_all(&mut self, v: Vec<Picked>) {
        for f in v {
            self.open(f);
        }
    }
    pub fn open_path(&mut self, p: &Path) {
        self.open(Picked::file(p.to_path_buf()));
    }

    /// Open a file in a tab of its own, or go to the tab where it is open already.
    pub fn open(&mut self, f: Picked) {
        if self.dialog.is_some() {
            self.wait_for_dialog(f, None);
            return;
        }
        if let Some(p) = &f.path {
            if let Some(d) = p.parent() {
                self.s.prefs.last_folder = d.into();
            }
            if let Some(i) = self.tabs.iter().position(|t| t.path.as_deref() == Some(p)) {
                self.go_tab(i);
                return;
            }
        }
        self.opening += 1;
        let send = self.s.service.sender();
        platform::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&f, "")))
                .unwrap_or_else(|_| Opened::Bad("This file is too damaged to read.".into()));
            send(Box::new(move |app: &mut App| {
                app.opening -= 1;
                app.opened(f, r);
            }));
        });
    }

    /// A dialog is about the document in front, so no other one may take its place meanwhile.
    fn wait_for_dialog(&mut self, f: Picked, r: Option<Opened>) {
        self.say(&format!("“{}” opens when you are done here.", f.name), false);
        self.later.push_back((f, r));
    }
    /// Open what came while a dialog was there.
    pub fn open_waiting(&mut self) {
        while self.dialog.is_none()
            && let Some((f, r)) = self.later.pop_front()
        {
            match r {
                Some(r) => self.opened(f, r),
                None => self.open(f),
            }
        }
    }

    pub fn opened(&mut self, f: Picked, r: Opened) {
        if self.dialog.is_some() {
            self.wait_for_dialog(f, Some(r));
            return;
        }
        match r {
            Opened::Made(d) => {
                self.add_tab(*d, &(stem(&f.name) + ".pdf"), None, "");
                // It is nowhere on the disk yet.
                if let Some(t) = self.tab() {
                    t.mark_new();
                }
            }
            Opened::Doc(d, password) => {
                let fixed = d.was_repaired();
                self.add_tab(*d, &f.name, f.path.clone(), &password);
                if fixed {
                    self.say("This file was damaged. Papermoth repaired it; save it to keep the repair.", false);
                }
            }
            Opened::Password(data) => {
                let n = f.name.clone();
                self.show_dialog(dialogs::Password::new(&n, move |app, pw| match Doc::open(data.clone(), pw) {
                    Ok(d) => {
                        app.opened(f.clone(), Opened::Doc(Box::new(d), pw.to_string()));
                        true
                    }
                    Err(_) => false,
                }));
            }
            Opened::Bad(why) => {
                if let Some(p) = &f.path
                    && !p.exists()
                {
                    self.s.prefs.recent.retain(|r| r.path != *p);
                }
                self.show_dialog(Say::new("Cannot Open", &format!("{}\n\n{}", f.name, why)));
            }
        }
    }

    pub fn new_view(&self) -> View {
        let p = &self.s.prefs;
        View::new(p.mode, p.zoom, p.cover, p.ppi)
    }

    /// Put a document into a new tab and show it.
    pub fn add_tab(&mut self, d: Doc, name: &str, path: Option<PathBuf>, password: &str) -> usize {
        let mut v = self.new_view();
        let known = path.as_ref().and_then(|p| self.s.prefs.known(p)).cloned();
        if let Some(k) = &known {
            v.zoom = k.zoom;
            v.mode = k.mode;
        }
        let mut t = Tab::new(d, name, path, v);
        t.password = password.into();
        if let Some(k) = &known {
            t.panel = k.panel;
            let n = t.doc.page_count();
            if k.page < n {
                t.view().go(Spot { page: k.page, off: k.off, zoom: k.zoom }, false);
            }
        }
        // An untouched blank page makes room for a real document.
        if let Some(old) = self.tabs.get(self.now)
            && old.path.is_none()
            && !old.is_dirty()
            && old.undo.is_empty()
            && self.tabs.len() == 1
            && old.name.starts_with("Blank")
        {
            self.drop_tab(self.now);
        }
        let new = known.is_none() && t.path.is_some();
        self.tabs.push(t);
        self.go_tab(self.tabs.len() - 1);
        if new && self.s.prefs.follow {
            crate::props::start_view(self);
        }
        self.remember(self.now);
        self.now
    }

    pub fn go_tab(&mut self, i: usize) {
        if i < self.tabs.len() && i != self.now {
            self.finish_work();
            self.s.before = self.tabs.get(self.now).map(|t| t.id);
            self.now = i;
        }
        self.s.place = Default::default();
        self.s.last_ink = None;
        self.s.ctx.request_repaint();
        self.title();
    }

    pub fn title(&self) {
        let t = self.tabs.get(self.now).map_or("Papermoth".to_string(), |t| format!("{} - Papermoth", t.name));
        #[cfg(target_arch = "wasm32")]
        crate::web::title(&t);
        self.s.ctx.send_viewport_cmd(egui::ViewportCommand::Title(t));
    }

    /// Finish writing and drawing before something else happens to the document.
    pub fn finish_work(&mut self) {
        if let Some((t, s)) = self.both() {
            crate::act::finish(t, s);
            crate::popup::store(t, s);
        }
    }

    /// Note where the reader is in a file, for the next time.
    pub fn remember(&mut self, i: usize) {
        let Some(t) = self.tabs.get_mut(i) else { return };
        let Some(path) = t.path.clone() else { return };
        let page = t.page();
        let before = t.in_window;
        let v = t.view();
        let sp = v.spot();
        let (mode, zoom) = before.unwrap_or((v.mode, v.zoom));
        #[cfg(target_os = "macos")]
        if self.native_menu {
            crate::mac::remember(&path);
        }
        let r = Recent {
            path,
            page,
            off: sp.off,
            zoom,
            mode,
            panel: t.panel,
            pages: t.doc.page_count(),
            when: papermoth_core::unix_time(),
            pin: false,
        };
        self.s.prefs.remember(r);
    }
    pub fn keep_places(&mut self) {
        for i in (0..self.tabs.len()).rev() {
            self.remember(i);
        }
        self.s.prefs.open_files = self.tabs.iter().filter_map(|t| t.path.clone()).collect();
    }

    // ---- Closing -------------------------------------------------------------------------

    fn drop_tab(&mut self, i: usize) {
        self.remember(i);
        let t = self.tabs.remove(i);
        self.s.tiles.drop_tab(t.id);
        platform::forget_recovery(t.id);
        drop(t);
        self.s.service.sweep();
        if self.now > i || self.now >= self.tabs.len() {
            self.now = self.now.saturating_sub(1);
        }
        self.title();
    }

    /// Close a tab, asking first when there is unsaved work.
    pub fn close(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if i == self.now {
            self.finish_work();
        }
        if self.tabs[i].saving {
            let id = self.tabs[i].id;
            self.tabs[i].after_save.push(Box::new(move |app: &mut App| {
                if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                    app.close(i);
                }
            }));
            return;
        }
        if !self.tabs[i].is_dirty() {
            self.drop_tab(i);
            if self.quitting {
                self.quit();
            }
            return;
        }
        self.go_tab(i);
        let id = self.tabs[i].id;
        let name = self.tabs[i].name.clone();
        self.show_dialog(dialogs::Choose::new(
            "Save Changes?",
            &format!("“{name}” has changes that are not saved yet."),
            &["Save", "Don't Save", "Cancel"],
            move |app, k| {
                let Some(i) = app.tabs.iter().position(|t| t.id == id) else { return };
                match k {
                    0 => app.save(i, None, move |app, ok| {
                        if ok {
                            if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                                app.drop_tab(i);
                            }
                            if app.quitting {
                                app.quit();
                            }
                        } else {
                            app.quitting = false;
                        }
                    }),
                    1 => {
                        app.drop_tab(i);
                        if app.quitting {
                            app.quit();
                        }
                    }
                    _ => app.quitting = false,
                }
            },
        ));
    }

    /// End the program once everything is saved or given up.
    pub fn quit(&mut self) {
        if !self.quitting {
            self.keep_places();
        }
        self.quitting = true;
        self.finish_work();
        if let Some(i) = self.tabs.iter().position(|t| t.is_dirty() || t.saving) {
            self.close(i);
            return;
        }
        for t in &self.tabs {
            platform::forget_recovery(t.id);
        }
        self.s.prefs.save();
        #[cfg(target_os = "macos")]
        if crate::mac::may_end(true) {
            return;
        }
        self.leaving = true;
        self.s.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    // ---- Saving --------------------------------------------------------------------------

    /// Save to the same file, or ask for a name when there is none.
    pub fn save(&mut self, i: usize, o: Option<SaveOptions>, then: impl FnOnce(&mut App, bool) + Send + 'static) {
        if i == self.now {
            self.finish_work();
        }
        let Some(t) = self.tabs.get(i) else { return };
        // Writing a file anew breaks its signatures, so never do that without a word.
        let anew = !t.doc.can_append() || o.as_ref().is_some_and(|o| o.rewrite);
        if anew && t.path.is_some() && t.is_dirty() && t.doc.is_signed() {
            let id = t.id;
            self.show_dialog(dialogs::Choose::new(
                "This Document Is Signed",
                "These changes can only be saved by writing the whole file anew, and its signatures would no longer be valid. Keep the signed file as it is and save yours under another name?",
                &["Save As…", "Cancel"],
                move |app, k| match app.tabs.iter().position(|t| t.id == id) {
                    Some(i) if k == 0 => app.save_as(i, o, true, then),
                    _ => then(app, false),
                },
            ));
            return;
        }
        match t.path.clone() {
            Some(p) if !cfg!(target_arch = "wasm32") => self.write(i, p, o, true, false, then),
            _ => self.save_as(i, o, true, then),
        }
    }

    /// Another program has changed the file, so nothing was written yet.
    fn ask_replace(&mut self, id: u64, p: PathBuf, o: Option<SaveOptions>, then: impl FnOnce(&mut App, bool) + Send + 'static) {
        self.show_dialog(dialogs::Choose::new(
            "File Was Changed",
            "Another program has changed this file since you opened it. Replace it with yours?",
            &["Save As…", "Replace", "Cancel"],
            move |app, k| {
                let Some(i) = app.tabs.iter().position(|t| t.id == id) else { return };
                match k {
                    0 => app.save_as(i, o, true, then),
                    1 => app.write(i, p, o, true, true, then),
                    _ => then(app, false),
                }
            },
        ));
    }

    pub fn save_as(&mut self, i: usize, o: Option<SaveOptions>, stay: bool, then: impl FnOnce(&mut App, bool) + Send + 'static) {
        if i == self.now {
            self.finish_work();
        }
        let Some(t) = self.tabs.get(i) else { return };
        let id = t.id;
        let name = if t.path.is_some() && !stay { stem(&t.name) + " copy.pdf" } else { stem(&t.name) + ".pdf" };
        let folder = t.path.as_ref().and_then(|p| p.parent()).map_or(self.s.prefs.last_folder.clone(), Path::to_path_buf);
        let a = Ask::new("Save As", &[platform::PDF]).named(&name).within(&folder);
        platform::ask_save(self, a, move |app, p| {
            if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                app.write(i, p, o, stay, true, then);
            }
        });
    }

    /// Write the document in the background. `stay`: from now on this is the document's file.
    /// `sure`: also when another program has changed the file in the meantime.
    pub fn write(&mut self, i: usize, p: PathBuf, o: Option<SaveOptions>, stay: bool, sure: bool, then: impl FnOnce(&mut App, bool) + Send + 'static) {
        let t = &mut self.tabs[i];
        let id = t.id;
        if t.saving {
            // One after the other, so that the newest state is the one that stays.
            t.after_save.push(Box::new(move |app: &mut App| match app.tabs.iter().position(|t| t.id == id) {
                Some(i) => app.write(i, p, o, stay, sure, then),
                None => then(app, false),
            }));
            return;
        }
        t.saving = true;
        let (doc, rev) = (t.doc.clone(), t.doc.rev());
        let same = t.path.as_deref() == Some(&p);
        let first = same && !t.kept && self.s.prefs.backups;
        let (bytes, disk, outside) = (t.bytes, t.disk, t.outside);
        let title = format!("Saving {}", platform::file_name(&p));
        let password = t.password.clone();
        let mut all = Some((p, o, then));
        self.s.service.task(&title, 0, move |_, _| {
            let (p, asked, then) = all.take()?;
            if same && !sure && (outside || crate::watch::stamp(&p).is_some_and(|s| disk.map_or(s.len != bytes as u64, |d| !d.same(s)))) {
                return Some(Box::new(move |app: &mut App| {
                    app.saved(id);
                    app.ask_replace(id, p, asked, then);
                }));
            }
            let mut o = asked.unwrap_or_default();
            o.rewrite |= !doc.can_append();
            let reopen = o.rewrite || !matches!(o.security, Security::Keep);
            let password = match &o.security {
                Security::Lock(l) => if l.owner.is_empty() { l.open.clone() } else { l.owner.clone() },
                Security::Remove => String::new(),
                Security::Keep => password.clone(),
            };
            if first {
                let _ = platform::keep_original(&p);
            }
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write_doc(&doc, &p, &o)))
                .unwrap_or_else(|_| Err(std::io::Error::other("something in this document cannot be written")));
            // After a rewrite the numbers of the objects are new, so read the file again.
            let new = if r.is_ok() && stay && reopen {
                platform::load(&p).ok().and_then(|d| Doc::open(d, &password).ok())
            } else {
                None
            };
            Some(Box::new(move |app: &mut App| {
                let next = app.saved(id);
                let ok = match r {
                    Ok(size) => {
                        if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
                            let t = &mut app.tabs[i];
                            t.kept |= same;
                            if stay {
                                t.bytes = size;
                                t.disk = None;
                                t.outside = false;
                                t.path = Some(p.clone());
                                t.name = platform::file_name(&p);
                                if t.doc.rev() == rev {
                                    if let Some(n) = new {
                                        t.password = password;
                                        t.reload(n);
                                    }
                                    t.mark_saved();
                                }
                                platform::forget_recovery(id);
                                app.remember(i);
                                app.title();
                            }
                        }
                        app.say(&format!("Saved {}.", platform::file_name(&p)), false);
                        true
                    }
                    Err(e) => {
                        let why = plain_error(&e, &platform::file_name(&p));
                        app.show_dialog(Say::new("Not Saved", &format!("{why}\n\nYour changes are still here. Try Save As with another place.")));
                        false
                    }
                };
                then(app, ok);
                for f in next {
                    f(app);
                }
            }))
        });
    }
    /// The writing is over; gives what was waiting for that.
    fn saved(&mut self, id: u64) -> Vec<crate::service::After> {
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) else { return vec![] };
        t.saving = false;
        std::mem::take(&mut t.after_save)
    }

    pub fn revert(&mut self) {
        let Some(t) = self.tabs.get(self.now) else { return };
        let (id, Some(p), pw) = (t.id, t.path.clone(), t.password.clone()) else { return };
        self.show_dialog(dialogs::Choose::new("Revert", "Go back to the file as it was last saved? You can undo this.", &["Revert", "Cancel"], move |app, k| {
            if k != 0 {
                return;
            }
            let (send, p, pw) = (app.s.service.sender(), p.clone(), pw.clone());
            app.opening += 1;
            platform::spawn(move || {
                let r = platform::load(&p).map_err(|e| plain_error(&e, "The file")).and_then(|d| Doc::open(d, &pw).map_err(|e| e.to_string()));
                send(Box::new(move |app: &mut App| {
                    app.opening -= 1;
                    match r {
                        Ok(d) => {
                            if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                                t.renew("Revert", d);
                                t.disk = None;
                            }
                        }
                        Err(e) => app.say(&e, true),
                    }
                }));
            });
        }));
    }

    // ---- After a crash -------------------------------------------------------------------

    /// Keep what is not saved yet, in the background.
    pub fn keep_recovery(&mut self) {
        for t in &mut self.tabs {
            let rev = t.doc.rev();
            if !t.is_dirty() || t.dirty_backup == rev {
                continue;
            }
            t.dirty_backup = rev;
            let (doc, id) = (t.doc.clone(), t.id);
            let base = t.doc.file().as_ref().len();
            let mut n = Note { path: t.path.clone(), name: t.name.clone(), base, whole: t.path.is_none() || !t.doc.can_append() || base < SMALL, ends: ends(t.doc.file().as_ref()) };
            platform::spawn(move || {
                // Only what was added is kept of a big file, as long as the rest is there on the disk.
                n.whole = n.whole || n.path.as_ref().and_then(|p| base_of(p, &n)).is_none();
                let b = if n.whole { doc.to_bytes(&SaveOptions::default()) } else { doc.additions() };
                platform::write_recovery(id, &serde_json::to_vec(&n).unwrap_or_default(), &b);
            });
        }
    }

    /// Offer what was left behind when the program did not end well.
    pub fn recover(&mut self) {
        let v: Vec<(Note, Vec<u8>, String)> = platform::read_recovery().into_iter().filter_map(|(n, b, id)| Some((serde_json::from_slice(&n).ok()?, b, id))).collect();
        if v.is_empty() {
            return;
        }
        let names: Vec<&str> = v.iter().map(|r| r.0.name.as_str()).collect();
        let t = format!("Papermoth did not close properly last time. It kept your unsaved changes to:\n\n{}", names.join("\n"));
        self.show_dialog(dialogs::Choose::new("Unsaved Work", &t, &["Open Them", "Discard", "Later"], move |app, k| {
            for (n, bytes, id) in v {
                match k {
                    0 => app.bring_back(n, bytes, id),
                    1 => platform::forget_recovery_file(&id),
                    // They are offered again at the next start.
                    _ => {}
                }
            }
        }));
    }
    fn bring_back(&mut self, n: Note, bytes: Vec<u8>, id: String) {
        let data = if n.whole {
            Some(bytes)
        } else {
            n.path.as_ref().and_then(|p| base_of(p, &n)).map(|mut b| {
                b.extend(bytes);
                b
            })
        };
        let name = format!("{} (recovered).pdf", stem(&n.name));
        // What was kept goes only when the document is here again.
        let title = name.clone();
        let put = move |app: &mut App, d: Doc, password: &str| {
            app.add_tab(d, &title, None, password);
            if let Some(t) = app.tab() {
                t.mark_new();
            }
            app.keep_recovery();
            platform::forget_recovery_file(&id);
        };
        let data: Option<PdfData> = data.map(Into::into);
        match data.map(|d| (Doc::open(d.clone(), ""), d)) {
            Some((Ok(d), _)) => put(self, d, ""),
            Some((Err(OpenError::Password), data)) => self.show_dialog(dialogs::Password::new(&name, move |app, password| match Doc::open(data.clone(), password) {
                Ok(d) => {
                    put(app, d, password);
                    true
                }
                Err(_) => false,
            })),
            _ => self.say(&format!("The changes to {} could not be brought back, as the file they belong to is gone or was changed.", n.name), true),
        }
    }
}

/// Of files up to this size everything is kept, not only the changes.
const SMALL: usize = 20 << 20;

/// What a recovery file belongs to.
#[derive(Serialize, Deserialize)]
struct Note {
    path: Option<PathBuf>,
    name: String,
    /// How long the original file was when these changes were made.
    base: usize,
    whole: bool,
    /// A sign of the beginning and the end of that file.
    #[serde(default)]
    ends: [u8; 32],
}

fn ends(b: &[u8]) -> [u8; 32] {
    let n = b.len().min(1 << 16);
    papermoth_core::crypt::sha256(&[&b[..n], &b[b.len() - n..]])
}
/// The file on the disk that the changes were made to, if it is still the same.
fn base_of(p: &Path, n: &Note) -> Option<Vec<u8>> {
    let mut b = std::fs::read(p).ok().filter(|b| b.len() >= n.base)?;
    b.truncate(n.base);
    (ends(&b) == n.ends).then_some(b)
}

/// The name without its ending.
pub fn stem(n: &str) -> String {
    n.rsplit_once('.').map_or(n, |s| s.0).to_string()
}

/// Write beside the file first and swap at the end, so that a full disk or a cut
/// connection never leaves half a file.
pub fn write_doc(doc: &Doc, p: &Path, o: &SaveOptions) -> std::io::Result<usize> {
    if cfg!(target_arch = "wasm32") {
        let b = doc.to_bytes(o);
        platform::write_file(p, &b)?;
        return Ok(b.len());
    }
    let p = &platform::behind(p);
    let mut t = platform::temp_beside(p);
    // In a folder where nothing new may be made, the file is written elsewhere first and then copied over.
    let over = p.is_file() && std::fs::File::create(&t).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
    if over {
        // The biggest files are not in memory but read from the disk, so they cannot be written over.
        if std::fs::metadata(p)?.len() > platform::WHOLE {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        t = platform::home().join(platform::file_name(&t));
        std::fs::create_dir_all(platform::home())?;
    }
    let r = (|| {
        let f = std::fs::File::create(&t)?;
        let mut w = std::io::BufWriter::with_capacity(1 << 20, f);
        doc.save(&mut w, o)?;
        w.flush()?;
        let f = w.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()?;
        let n = f.metadata()?.len() as usize;
        drop(f);
        // Read it back before the old file goes.
        let d = platform::load(&t)?;
        if !d.as_ref().starts_with(b"%PDF") || d.as_ref().len() != n {
            return Err(std::io::Error::other("the file did not arrive whole"));
        }
        drop(d);
        if over {
            let mut from = std::fs::File::open(&t)?;
            let mut to = std::fs::OpenOptions::new().write(true).open(p)?;
            std::io::copy(&mut from, &mut to)?;
            to.set_len(n as u64)?;
            to.sync_all()?;
            let _ = std::fs::remove_file(&t);
            return Ok(n);
        }
        if let Ok(m) = std::fs::metadata(p) {
            let _ = std::fs::set_permissions(&t, m.permissions());
        }
        platform::keep_labels(p, &t);
        platform::replace(&t, p)?;
        Ok(n)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&t);
    }
    r
}

/// Files dropped on the window or sent by the system.
impl App {
    pub fn took(&mut self, v: Vec<Picked>) {
        // On the thumbnails they become pages of the open document.
        let over = self.s.ctx.input(|i| i.pointer.hover_pos().or(i.pointer.latest_pos()));
        if let Some(at) = over.and_then(|p| crate::panels::drop_place(&self.s.ctx, p)) {
            crate::pages::insert_files(self, v, at);
            return;
        }
        self.open_all(v);
    }
    pub fn open_bytes(&mut self, name: &str, b: Vec<u8>) {
        self.open(Picked { name: name.into(), path: None, bytes: Some(Arc::new(b)) });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn through_links_and_in_locked_folders() {
        let dir = std::env::temp_dir().join(format!("papermoth-save-{}", std::process::id()));
        let shut = dir.join("shut");
        std::fs::create_dir_all(&shut).unwrap();
        let mut d = Doc::blank();
        d.insert_blank(0, 300., 400.);
        let pages = |p: &Path| Doc::open(std::fs::read(p).unwrap(), "").unwrap().page_count();
        // A link stays a link, and the file it leads to is the one that changes.
        let (real, link) = (dir.join("real.pdf"), dir.join("link.pdf"));
        write_doc(&d, &real, &SaveOptions::default()).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        d.insert_blank(1, 300., 400.);
        let n = write_doc(&d, &link, &SaveOptions::default()).unwrap();
        assert!(link.is_symlink() && !real.is_symlink());
        assert_eq!((pages(&real), std::fs::metadata(&real).unwrap().len() as usize), (2, n));
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
        // In a folder where nothing new may be made, a file can still be saved, also when it gets shorter.
        let p = shut.join("x.pdf");
        std::fs::write(&p, vec![b' '; 100_000]).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = write_doc(&d, &p, &SaveOptions::default());
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(r.unwrap(), std::fs::metadata(&p).unwrap().len() as usize);
        assert_eq!(pages(&p), 2);
        assert_eq!(std::fs::read_dir(&shut).unwrap().count(), 1, "nothing is left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
