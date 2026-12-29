//! What differs between a Mac, Windows, Linux and a browser: files, folders, dialogs, printing.

use crate::app::App;
use crate::service::After;
use std::path::{Path, PathBuf};

/// A file the user chose.
#[derive(Clone)]
pub struct Picked {
    pub name: String,
    pub path: Option<PathBuf>,
    pub bytes: Option<std::sync::Arc<Vec<u8>>>,
}
impl Picked {
    pub fn file(p: PathBuf) -> Self {
        Self { name: file_name(&p), path: Some(p), bytes: None }
    }
    pub fn ext(&self) -> String {
        self.name.rsplit_once('.').map_or(String::new(), |e| e.1.to_lowercase())
    }
    pub fn read(&self) -> std::io::Result<Vec<u8>> {
        match (&self.bytes, &self.path) {
            (Some(b), _) => Ok(b.to_vec()),
            (None, Some(p)) => std::fs::read(p),
            _ => Ok(vec![]),
        }
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

pub const PDF: (&str, &[&str]) = ("PDF", &["pdf"]);
pub const PICTURES: (&str, &[&str]) = ("Pictures", &["png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif", "webp"]);
/// A Mac reads a few more kinds, with tools that come with it.
#[cfg(target_os = "macos")]
pub const READABLE: (&str, &[&str]) = (
    "Files",
    &[
        "pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif", "webp", "txt", "md", "htm", "html", "docx", "csv", "tsv", "heic", "heif", "rtf", "doc", "odt", "log",
    ],
);
#[cfg(not(target_os = "macos"))]
pub const READABLE: (&str, &[&str]) =
    ("Files", &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif", "webp", "txt", "md", "htm", "html", "docx", "csv", "tsv", "log"]);

/// A question for a file or a folder.
pub struct Ask {
    pub title: String,
    pub kinds: Vec<(String, Vec<String>)>,
    pub name: String,
    pub folder: PathBuf,
}
impl Ask {
    pub fn new(title: &str, kinds: &[(&str, &[&str])]) -> Self {
        Self {
            title: title.into(),
            kinds: kinds.iter().map(|k| (k.0.to_string(), k.1.iter().map(|s| s.to_string()).collect())).collect(),
            name: String::new(),
            folder: PathBuf::new(),
        }
    }
    pub fn named(mut self, n: &str) -> Self {
        self.name = n.into();
        self
    }
    pub fn within(mut self, p: &Path) -> Self {
        self.folder = p.to_path_buf();
        self
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn dialog(&self) -> rfd::FileDialog {
        let mut d = rfd::FileDialog::new().set_title(&self.title);
        for (n, e) in &self.kinds {
            d = d.add_filter(n, e);
        }
        if !self.name.is_empty() {
            d = d.set_file_name(&self.name);
        }
        if self.folder.is_dir() {
            d = d.set_directory(&self.folder);
        }
        d
    }
}

/// For tests: nothing outside the program is touched. Questions for files get the answers that
/// were laid out, and what would have been opened or copied is only noted down.
#[cfg(not(target_arch = "wasm32"))]
pub mod pretend {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    static ON: AtomicBool = AtomicBool::new(false);
    #[derive(Default)]
    pub struct Desk {
        pub answers: VecDeque<PathBuf>,
        pub done: Vec<String>,
        pub text: Option<String>,
        pub picture: Option<(usize, usize, Vec<u8>)>,
    }
    thread_local!(static DESK: RefCell<Desk> = RefCell::default());
    /// What was sent to the printer: the words of the command, and the file with the sheets.
    pub static PRINTED: std::sync::Mutex<Vec<(Vec<String>, Vec<u8>)>> = std::sync::Mutex::new(vec![]);

    pub fn start() {
        ON.store(true, Relaxed);
    }
    pub fn on() -> bool {
        ON.load(Relaxed)
    }
    pub fn desk<R>(f: impl FnOnce(&mut Desk) -> R) -> R {
        DESK.with_borrow_mut(f)
    }
    /// Note what would have been done. True when it must not be done.
    pub fn instead(what: impl FnOnce() -> String) -> bool {
        if on() {
            desk(|d| d.done.push(what()));
        }
        on()
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod here {
    use super::*;

    /// Where settings, backups and recovery files live.
    pub fn home() -> PathBuf {
        if let Some(p) = std::env::var_os("PAPERMOTH_HOME") {
            return p.into();
        }
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
        let base = if cfg!(target_os = "macos") {
            env("HOME").map(|h| h.join("Library/Application Support"))
        } else if cfg!(windows) {
            env("APPDATA")
        } else {
            env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
        };
        base.unwrap_or_else(std::env::temp_dir).join("Papermoth")
    }
    pub fn read_setting(name: &str) -> Option<Vec<u8>> {
        std::fs::read(home().join(name)).ok()
    }
    pub fn write_setting(name: &str, b: &[u8]) {
        let p = home().join(name);
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        // Never leave half a file behind, and let nobody else read it.
        let t = p.with_extension("new");
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let ok = o.open(&t).and_then(|mut f| std::io::Write::write_all(&mut f, b)).is_ok();
        if ok {
            let _ = std::fs::rename(&t, &p);
        }
    }

    pub fn user_name() -> String {
        #[cfg(target_os = "macos")]
        {
            // The full name of the person, as the Mac knows it.
            unsafe {
                let p = libc::getpwuid(libc::getuid());
                if !p.is_null() && !(*p).pw_gecos.is_null() {
                    let s = std::ffi::CStr::from_ptr((*p).pw_gecos).to_string_lossy();
                    let s = s.split(',').next().unwrap_or("").trim().to_string();
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
        }
        std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default()
    }
    pub fn uses_inches() -> bool {
        #[cfg(target_os = "macos")]
        return crate::mac::uses_inches();
        #[cfg(windows)]
        return super::windows::uses_inches();
        #[allow(unreachable_code)]
        let l = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default();
        l.contains("_US") || l.contains("_CA")
    }

    pub fn ask_open(app: &mut App, a: Ask, many: bool, then: impl FnOnce(&mut App, Vec<Picked>) + Send + 'static) {
        let v: Vec<PathBuf> = if pretend::on() {
            pretend::desk(|d| {
                d.done.push(format!("asked for a file: {}", a.title));
                let n = if many { d.answers.len() } else { d.answers.len().min(1) };
                d.answers.drain(..n).collect()
            })
        } else {
            let d = a.dialog();
            if many { d.pick_files().unwrap_or_default() } else { d.pick_file().into_iter().collect() }
        };
        if !v.is_empty() {
            then(app, v.into_iter().map(Picked::file).collect());
        }
    }
    pub fn ask_folder(app: &mut App, a: Ask, then: impl FnOnce(&mut App, PathBuf) + Send + 'static) {
        let p = if pretend::instead(|| format!("asked for a folder: {}", a.title)) { pretend::desk(|d| d.answers.pop_front()) } else { a.dialog().pick_folder() };
        if let Some(p) = p {
            then(app, p);
        }
    }
    /// Ask where to save, then hand over the place.
    pub fn ask_save(app: &mut App, a: Ask, then: impl FnOnce(&mut App, PathBuf) + Send + 'static) {
        let ext = a.kinds.first().and_then(|k| k.1.first()).cloned().unwrap_or_default();
        let p = if pretend::instead(|| format!("asked where to save: {} “{}”", a.title, a.name)) { pretend::desk(|d| d.answers.pop_front()) } else { a.dialog().save_file() };
        if let Some(mut p) = p {
            if p.extension().is_none() && !ext.is_empty() {
                p.set_extension(ext);
            }
            then(app, p);
        }
    }
    /// The file itself instead of a link that leads to it, so that the link stays one.
    pub fn behind(p: &Path) -> PathBuf {
        if p.is_symlink() { std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) } else { p.to_path_buf() }
    }
    /// Write a file whole or not at all.
    pub fn write_file(p: &Path, b: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        let p = &behind(p);
        let t = temp_beside(p);
        let r = (|| {
            let mut f = std::fs::File::create(&t)?;
            f.write_all(b)?;
            f.sync_all()?;
            drop(f);
            if let Ok(m) = std::fs::metadata(p) {
                let _ = std::fs::set_permissions(&t, m.permissions());
            }
            replace(&t, p)
        })();
        if r.is_err() {
            let _ = std::fs::remove_file(&t);
        }
        r
    }
    /// Put a file that was just written in the place of another.
    pub fn replace(t: &Path, p: &Path) -> std::io::Result<()> {
        let r = std::fs::rename(t, p);
        // Windows may not let a file go that is still read here, but it may get another name.
        #[cfg(windows)]
        if r.is_err() && p.is_file() {
            let old = temp_beside(p);
            match std::fs::rename(p, &old) {
                Ok(()) => {
                    if let Err(e) = std::fs::rename(t, p) {
                        let _ = std::fs::rename(&old, p);
                        return Err(e);
                    }
                    let _ = std::fs::remove_file(&old);
                    return Ok(());
                }
                // This one says that another program holds the file.
                Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => return Err(e),
                Err(_) => {}
            }
        }
        r
    }
    pub fn temp_beside(p: &Path) -> PathBuf {
        static NR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nr = NR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        p.with_file_name(format!(".{}.{}-{nr}.part", file_name(p), std::process::id()))
    }

    pub fn show_in_folder(p: &Path) {
        if pretend::instead(|| format!("showed in its folder: {}", p.display())) {
            return;
        }
        let _ = if cfg!(target_os = "macos") {
            std::process::Command::new("open").arg("-R").arg(p).spawn()
        } else if cfg!(windows) {
            // The Explorer reads its line itself and wants the marks around the name only.
            let mut c = std::process::Command::new("explorer");
            #[cfg(windows)]
            std::os::windows::process::CommandExt::raw_arg(&mut c, format!("/select,\"{}\"", p.display()));
            c.spawn()
        } else {
            std::process::Command::new("xdg-open").arg(p.parent().unwrap_or(p)).spawn()
        };
    }
    /// Open a file or folder with the program the system uses for it.
    pub fn open_with_system(p: &Path) {
        if pretend::instead(|| format!("opened: {}", p.display())) {
            return;
        }
        #[cfg(windows)]
        super::windows::open(&p.to_string_lossy());
        #[cfg(not(windows))]
        let _ = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(p).spawn();
    }

    pub fn copy_picture(w: usize, h: usize, rgba: Vec<u8>) {
        if pretend::instead(|| format!("copied a picture of {w} × {h}")) {
            return pretend::desk(|d| d.picture = Some((w, h, rgba)));
        }
        if let Ok(mut c) = arboard::Clipboard::new() {
            let _ = c.set_image(arboard::ImageData { width: w, height: h, bytes: rgba.into() });
        }
    }
    pub fn clipboard_picture() -> Option<(usize, usize, Vec<u8>)> {
        if pretend::on() {
            return pretend::desk(|d| d.picture.clone());
        }
        let i = arboard::Clipboard::new().ok()?.get_image().ok()?;
        Some((i.width, i.height, i.bytes.into_owned()))
    }
    /// How large the picture on the clipboard is, in points, where the system knows.
    pub fn clipboard_points() -> Option<(f64, f64)> {
        #[cfg(target_os = "macos")]
        if !pretend::on() {
            return crate::mac::clipboard_points();
        }
        None
    }
    pub fn clipboard_text() -> Option<String> {
        if pretend::on() {
            return pretend::desk(|d| d.text.clone());
        }
        arboard::Clipboard::new().ok()?.get_text().ok().filter(|t| !t.is_empty())
    }
    pub fn spawn(f: impl FnOnce() + Send + 'static) {
        std::thread::spawn(f);
    }

    /// Files that were dropped on the window.
    pub fn from_drop(app: &mut App, v: Vec<egui::DroppedFileHandle>, then: fn(&mut App, Vec<Picked>)) {
        let v = v.iter().map(|f| f.path()).filter(|p| p.is_file()).map(|p| Picked::file(p.to_path_buf())).collect();
        then(app, v);
    }

    /// Make this the program that opens PDF files. Says what happened.
    pub fn be_default() -> Result<String, String> {
        if pretend::instead(|| "became the program for PDF files".into()) {
            return Ok("PDF files now open in Papermoth.".into());
        }
        #[cfg(target_os = "macos")]
        {
            return crate::mac::be_default();
        }
        #[cfg(windows)]
        {
            super::windows::register()?;
            super::windows::open("ms-settings:defaultapps?registeredAppUser=Papermoth");
            return Ok("In the window that opens, choose Papermoth for .pdf files.".into());
        }
        #[allow(unreachable_code)]
        match std::process::Command::new("xdg-mime").args(["default", "papermoth.desktop", "application/pdf"]).status() {
            Ok(s) if s.success() => Ok("PDF files now open in Papermoth.".into()),
            _ => Err("Choose Papermoth for PDF files in the settings of your desktop.".into()),
        }
    }

    /// A new message with this file attached, in the mail program of the computer.
    pub fn email(app: &mut App, p: &Path) {
        if pretend::instead(|| format!("attached to a message: {}", p.display())) {
            return;
        }
        let send = app.s.service.sender();
        let p = p.to_path_buf();
        // Some mail programs answer only when the message is closed again.
        spawn(move || {
            #[cfg(windows)]
            let ok = super::windows::email(&p);
            #[cfg(target_os = "macos")]
            let ok = std::process::Command::new("open").args(["-a", "Mail"]).arg(&p).status().is_ok_and(|s| s.success());
            #[cfg(not(any(windows, target_os = "macos")))]
            let ok = std::process::Command::new("xdg-email").arg("--attach").arg(&p).status().is_ok_and(|s| s.success());
            if !ok {
                show_in_folder(&p);
                send(Box::new(|app: &mut App| app.say("No mail program could be started. The file is shown in its folder, so you can drag it into a message.", true)));
            }
        });
    }

    // ---- Copies in case something goes wrong ----

    /// Put the file as it was into the folder of backups, and clear out old ones.
    pub fn keep_original(p: &Path) -> std::io::Result<()> {
        let dir = home().join("Backups");
        std::fs::create_dir_all(&dir)?;
        let (y, m, d, h, mi, s) = papermoth_core::civil(papermoth_core::unix_time());
        let n = file_name(p);
        let to = dir.join(format!("{y}-{m:02}-{d:02} {h:02}{mi:02}{s:02} {n}"));
        std::fs::copy(p, to)?;
        // The names begin with the time of the copy. The dates of the files say nothing, as a copy
        // may keep those of its original.
        let mut v: Vec<(String, u64)> = std::fs::read_dir(&dir)?
            .filter_map(|e| {
                let e = e.ok()?;
                let n = e.file_name().into_string().ok()?;
                n.starts_with(|c: char| c.is_ascii_digit()).then_some((n, e.metadata().ok()?.len()))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        let (y, m, d, ..) = papermoth_core::civil(papermoth_core::unix_time() - 60 * 86_400);
        for i in too_many(&v, &format!("{y}-{m:02}-{d:02}")) {
            let _ = std::fs::remove_file(dir.join(&v[i].0));
        }
        Ok(())
    }
    /// Which copies may go, the newest first in the list: all but the newest hundred, up to two
    /// gigabytes, and none from before the day given. The newest always stays.
    pub(super) fn too_many(v: &[(String, u64)], day: &str) -> Vec<usize> {
        let mut sum = 0;
        let mut out = vec![];
        for (i, (name, n)) in v.iter().enumerate() {
            sum += n;
            if i > 0 && (i >= 100 || sum > 2 << 30 || name.as_str() < day) {
                out.push(i);
            }
        }
        out
    }
    fn recovery() -> PathBuf {
        home().join("Recovery")
    }
    /// The name of this run of the program, unlike that of any other, with a file that stays locked
    /// as long as it runs, whatever ends it.
    static RUN: std::sync::OnceLock<(String, Option<std::fs::File>)> = std::sync::OnceLock::new();
    fn this_run() -> &'static str {
        let make = || {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
            let n = format!("{t:x}x{:x}", std::process::id());
            let f = std::fs::File::create(recovery().join(format!("{n}.run"))).ok().filter(|f| f.try_lock().is_ok());
            (n, f)
        };
        &RUN.get_or_init(make).0
    }
    /// Whether a run is still going. The number of its process would not tell: once the computer was
    /// started again, any other program may have it.
    fn runs(name: &str) -> bool {
        let p = recovery().join(format!("{name}.run"));
        let Ok(f) = std::fs::File::open(&p) else { return false };
        let on = matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock));
        drop(f);
        if !on {
            let _ = std::fs::remove_file(p);
        }
        on
    }
    pub fn write_recovery(tab: u64, note: &[u8], data: &[u8]) {
        let d = recovery();
        if std::fs::create_dir_all(&d).is_ok() {
            let n = format!("{}-{tab}", this_run());
            if write_file(&d.join(format!("{n}.data")), data).is_ok() {
                let _ = write_file(&d.join(format!("{n}.json")), note);
            }
        }
    }
    pub fn forget_recovery(tab: u64) {
        if let Some((n, _)) = RUN.get() {
            forget_recovery_file(&format!("{n}-{tab}"));
        }
    }
    pub fn forget_recovery_file(n: &str) {
        for e in ["data", "json"] {
            let _ = std::fs::remove_file(recovery().join(format!("{n}.{e}")));
        }
    }
    /// Notes, data and names of what other runs of the program left behind.
    pub fn read_recovery() -> Vec<(Vec<u8>, Vec<u8>, String)> {
        let Ok(d) = std::fs::read_dir(recovery()) else { return vec![] };
        let mut out = vec![];
        for e in d.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(n) = n.strip_suffix(".run") {
                // Of a run that is over, only what it left behind matters.
                runs(n);
                continue;
            }
            let Some((n, end)) = n.rsplit_once('.') else { continue };
            if n.split_once('-').is_none_or(|(r, _)| runs(r)) {
                continue;
            }
            if end != "json" {
                // Cut off before its note was written: nobody can tell what it belongs to.
                if end == "data" && !recovery().join(format!("{n}.json")).exists() {
                    let _ = std::fs::remove_file(e.path());
                }
                continue;
            }
            if let (Ok(a), Ok(b)) = (std::fs::read(e.path()), std::fs::read(recovery().join(format!("{n}.data")))) {
                out.push((a, b, n.to_string()));
            }
        }
        out
    }

    /// Tags, colors and other marks of the system go with the new file.
    #[cfg(target_os = "macos")]
    pub fn keep_labels(from: &Path, to: &Path) {
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
        if let (Ok(a), Ok(b)) = (c(from), c(to)) {
            // SAFETY: both are valid paths that end with zero.
            unsafe { libc::copyfile(a.as_ptr(), b.as_ptr(), std::ptr::null_mut(), libc::COPYFILE_XATTR) };
        }
    }
    #[cfg(not(target_os = "macos"))]
    pub fn keep_labels(_: &Path, _: &Path) {}
}

#[cfg(target_arch = "wasm32")]
mod here {
    use super::*;
    use wasm_bindgen::JsCast;

    /// The browser keeps only text; other things are written as such.
    const BYTES: &str = "bytes:";
    fn store() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }
    pub fn home() -> PathBuf {
        PathBuf::from("Papermoth")
    }
    pub fn read_setting(name: &str) -> Option<Vec<u8>> {
        let t = store()?.get_item(&format!("papermoth/{name}")).ok()??;
        match t.strip_prefix(BYTES) {
            Some(b) => papermoth_core::create::base64(b),
            None => Some(t.into_bytes()),
        }
    }
    pub fn write_setting(name: &str, b: &[u8]) {
        let Some(s) = store() else { return };
        let key = format!("papermoth/{name}");
        let _ = match std::str::from_utf8(b) {
            Ok(t) => s.set_item(&key, t),
            Err(_) => s.set_item(&key, &(BYTES.to_string() + &papermoth_core::export::base64(b))),
        };
    }
    pub fn user_name() -> String {
        String::new()
    }
    pub fn uses_inches() -> bool {
        web_sys::window().and_then(|w| w.navigator().language()).is_some_and(|l| l.ends_with("US") || l.ends_with("CA"))
    }
    fn dialog(a: &Ask) -> rfd::AsyncFileDialog {
        let mut d = rfd::AsyncFileDialog::new();
        for (n, e) in &a.kinds {
            d = d.add_filter(n, e);
        }
        d
    }
    pub fn ask_open(app: &mut App, a: Ask, many: bool, then: impl FnOnce(&mut App, Vec<Picked>) + Send + 'static) {
        let send = app.s.service.sender();
        let d = dialog(&a);
        wasm_bindgen_futures::spawn_local(async move {
            let v = if many { d.pick_files().await.unwrap_or_default() } else { d.pick_file().await.into_iter().collect() };
            let mut out = vec![];
            for f in v {
                out.push(Picked { name: f.file_name(), path: None, bytes: Some(std::sync::Arc::new(f.read().await)) });
            }
            if !out.is_empty() {
                send(Box::new(move |app: &mut App| then(app, out)));
            }
        });
    }
    pub fn ask_folder(app: &mut App, _: Ask, _: impl FnOnce(&mut App, PathBuf) + Send + 'static) {
        app.say("A browser cannot open folders. Use the program for this.", true);
    }
    /// In a browser the file is offered as a download under this name.
    pub fn ask_save(app: &mut App, a: Ask, then: impl FnOnce(&mut App, PathBuf) + Send + 'static) {
        let ext = a.kinds.first().and_then(|k| k.1.first()).cloned().unwrap_or_default();
        let mut p = PathBuf::from(if a.name.is_empty() { "document".to_string() } else { a.name });
        if p.extension().is_none() {
            p.set_extension(ext);
        }
        then(app, p);
    }
    pub fn write_file(p: &Path, b: &[u8]) -> std::io::Result<()> {
        let go = || -> Option<()> {
            let a = js_sys::Array::new();
            a.push(&js_sys::Uint8Array::from(b));
            let blob = web_sys::Blob::new_with_u8_array_sequence(&a).ok()?;
            let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
            let doc = web_sys::window()?.document()?;
            let e: web_sys::HtmlAnchorElement = doc.create_element("a").ok()?.dyn_into().ok()?;
            e.set_href(&url);
            e.set_download(&file_name(p));
            e.click();
            // Some browsers fetch it only after this has returned.
            let done = wasm_bindgen::closure::Closure::once_into_js(move || web_sys::Url::revoke_object_url(&url));
            web_sys::window()?.set_timeout_with_callback_and_timeout_and_arguments_0(done.unchecked_ref(), 60_000).ok().map(|_| ())
        };
        go().ok_or_else(|| std::io::Error::other("the browser refused the download"))
    }
    pub fn temp_beside(p: &Path) -> PathBuf {
        p.to_path_buf()
    }
    pub fn behind(p: &Path) -> PathBuf {
        p.to_path_buf()
    }
    pub fn replace(_: &Path, _: &Path) -> std::io::Result<()> {
        Ok(())
    }
    pub fn show_in_folder(_: &Path) {}
    pub fn open_with_system(_: &Path) {}
    pub fn copy_picture(_: usize, _: usize, _: Vec<u8>) {}
    pub fn clipboard_picture() -> Option<(usize, usize, Vec<u8>)> {
        None
    }
    pub fn clipboard_points() -> Option<(f64, f64)> {
        None
    }
    pub fn clipboard_text() -> Option<String> {
        None
    }
    pub fn spawn(f: impl FnOnce() + Send + 'static) {
        f()
    }
    pub fn from_drop(app: &mut App, v: Vec<egui::DroppedFileHandle>, then: fn(&mut App, Vec<Picked>)) {
        let send = app.s.service.sender();
        wasm_bindgen_futures::spawn_local(async move {
            let mut out = vec![];
            for f in v {
                if let Ok(b) = f.bytes_async().await {
                    out.push(Picked { name: file_name(f.path()), path: None, bytes: Some(std::sync::Arc::new(b)) });
                }
            }
            send(Box::new(move |app: &mut App| then(app, out)));
        });
    }
    pub fn be_default() -> Result<String, String> {
        Err("Install Papermoth on this computer for that.".into())
    }
    pub fn email(app: &mut App, _: &Path) {
        app.say("Save the file and attach it to a message yourself.", true);
    }
    pub fn keep_original(_: &Path) -> std::io::Result<()> {
        Ok(())
    }
    pub fn write_recovery(_: u64, _: &[u8], _: &[u8]) {}
    pub fn forget_recovery(_: u64) {}
    pub fn forget_recovery_file(_: &str) {}
    pub fn read_recovery() -> Vec<(Vec<u8>, Vec<u8>, String)> {
        vec![]
    }
    pub fn keep_labels(_: &Path, _: &Path) {}
}
pub use here::*;

/// What Windows has to be told, all of it only for the user who runs the program.
#[cfg(windows)]
pub mod windows {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegSetKeyValueW};
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(t: &str) -> Vec<u16> {
        t.encode_utf16().chain([0]).collect()
    }
    /// Open a file, folder or address with the program that belongs to it. No command line is
    /// involved, so names cannot smuggle in commands.
    pub fn open(what: &str) {
        let (f, verb) = (wide(what), wide("open"));
        // SAFETY: both texts end with 0 and outlive the call; everything else may be null.
        unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), f.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    }
    /// Whether Windows is set to inches and pounds.
    pub fn uses_inches() -> bool {
        use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IMEASURE, LOCALE_RETURN_NUMBER};
        let mut n = [0u16; 2];
        // SAFETY: a number is written over the two halves given, and no name means the user's own settings.
        let r = unsafe { GetLocaleInfoEx(std::ptr::null(), LOCALE_IMEASURE | LOCALE_RETURN_NUMBER, n.as_mut_ptr(), 2) };
        r != 0 && n[0] == 1
    }
    /// A new message with this file, in the mail program that Windows knows. Comes back when the
    /// message is closed. Answers whether there was one.
    pub fn email(p: &std::path::Path) -> bool {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
        use windows_sys::Win32::System::Mapi::{LPMAPISENDMAILW, MAPI_DIALOG, MAPI_LOGON_UI, MapiFileDescW, MapiMessageW};
        let (mut path, mut name) = (wide(&p.to_string_lossy()), wide(&super::file_name(p)));
        // SAFETY: the function has this shape by its description; all texts end with 0 and outlive the call.
        unsafe {
            let lib = LoadLibraryExW(wide("mapi32.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if lib.is_null() {
                return false;
            }
            let f: LPMAPISENDMAILW = std::mem::transmute(GetProcAddress(lib, c"MAPISendMailW".as_ptr().cast()));
            let Some(f) = f else { return false };
            let mut file = MapiFileDescW { nPosition: u32::MAX, lpszPathName: path.as_mut_ptr(), lpszFileName: name.as_mut_ptr(), ..Default::default() };
            let m = MapiMessageW { lpszSubject: name.as_mut_ptr(), nFileCount: 1, lpFiles: &mut file, ..Default::default() };
            // 1: the message was closed without sending it.
            f(0, 0, &m, MAPI_DIALOG | MAPI_LOGON_UI, 0) < 2
        }
    }
    fn set(key: &str, value: &str, t: &str) -> Result<(), String> {
        let (k, v, t) = (wide(key), wide(value), wide(t));
        // SAFETY: the texts end with 0, and the length given is that of the data in bytes.
        let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), REG_SZ, t.as_ptr().cast(), (t.len() * 2) as u32) };
        if r == 0 { Ok(()) } else { Err(format!("Windows did not accept it (error {r}).")) }
    }
    const KIND: &str = "Software\\Classes\\Papermoth.pdf";
    const ABOUT: &str = "Software\\Papermoth\\Capabilities";

    /// Say what Papermoth can open, so that Windows offers it.
    pub fn register() -> Result<(), String> {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let me = me.to_string_lossy();
        set(KIND, "", "PDF Document")?;
        set(&format!("{KIND}\\DefaultIcon"), "", &format!("\"{me}\",0"))?;
        set(&format!("{KIND}\\shell\\open\\command"), "", &format!("\"{me}\" \"%1\""))?;
        set("Software\\Classes\\.pdf\\OpenWithProgids", "Papermoth.pdf", "")?;
        set(ABOUT, "ApplicationName", "Papermoth")?;
        set(ABOUT, "ApplicationDescription", "Read, edit, sign and combine PDF files")?;
        set(&format!("{ABOUT}\\FileAssociations"), ".pdf", "Papermoth.pdf")?;
        set("Software\\RegisteredApplications", "Papermoth", ABOUT)?;
        // SAFETY: tells the desktop to look at the list again; takes nothing.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
        Ok(())
    }
    /// Take back everything `register` said.
    pub fn unregister() {
        for k in [KIND, "Software\\Papermoth"] {
            let k = wide(k);
            // SAFETY: the text ends with 0.
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
        }
        for (k, v) in [("Software\\Classes\\.pdf\\OpenWithProgids", "Papermoth.pdf"), ("Software\\RegisteredApplications", "Papermoth")] {
            let (k, v) = (wide(k), wide(v));
            // SAFETY: the texts end with 0.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr()) };
        }
    }
}

/// Send a few bytes to an address that starts with `http://`, and bring back the answer.
#[cfg(not(target_arch = "wasm32"))]
pub fn post(url: &str, kind: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::{Read, Write};
    use std::net::ToSocketAddrs;
    use std::time::Duration;
    let rest = url.trim().strip_prefix("http://").ok_or("The address of a time server starts with http://")?;
    if pretend::instead(|| format!("asked {url}")) {
        return Err("Tests ask nobody.".into());
    }
    let (host, path) = rest.split_once('/').map_or((rest, String::new()), |(h, p)| (h, p.to_string()));
    let full = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    let far = |_| format!("{host} cannot be reached. Are you online?");
    let mut last = Err(std::io::Error::other("no address"));
    for a in full.to_socket_addrs().map_err(far)? {
        last = std::net::TcpStream::connect_timeout(&a, Duration::from_secs(8));
        if last.is_ok() {
            break;
        }
    }
    let mut s = last.map_err(far)?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(15)));
    let head = format!("POST /{path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Papermoth\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    s.write_all(head.as_bytes()).and_then(|()| s.write_all(body)).map_err(far)?;
    let mut v = vec![];
    s.take(4 << 20).read_to_end(&mut v).map_err(far)?;
    answer(&v).ok_or_else(|| format!("{host} did not answer as a time server should."))
}
#[cfg(target_arch = "wasm32")]
pub fn post(_: &str, _: &str, _: &[u8]) -> Result<Vec<u8>, String> {
    Err("Time servers can only be asked from the installed program.".into())
}

/// The content of an answer from a server, if it was a good one.
#[cfg(not(target_arch = "wasm32"))]
fn answer(v: &[u8]) -> Option<Vec<u8>> {
    let at = v.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&v[..at]).to_lowercase();
    if head.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    let mut b = &v[at + 4..];
    let field = |n: &str| head.lines().find_map(|l| l.strip_prefix(n)).map(|x| x.trim().to_string());
    if field("transfer-encoding:").is_some_and(|x| x.contains("chunked")) {
        let mut out = vec![];
        loop {
            let e = b.windows(2).position(|w| w == b"\r\n")?;
            let n = std::str::from_utf8(&b[..e]).ok()?.split(';').next()?.trim();
            let n = usize::from_str_radix(n, 16).ok()?;
            if n == 0 {
                return Some(out);
            }
            out.extend(b.get(e + 2..e + 2 + n)?);
            b = b.get(e + 4 + n..)?;
        }
    }
    match field("content-length:").and_then(|n| n.parse().ok()) {
        Some(n) => b.get(..n).map(<[u8]>::to_vec),
        None => Some(b.to_vec()),
    }
}

/// Do something in the window later, from anywhere.
pub fn later(app: &App, f: impl FnOnce(&mut App) + Send + 'static) {
    app.s.service.sender()(Box::new(f) as After);
}

/// Files up to this size are read into memory; bigger ones stay on disk.
pub const WHOLE: u64 = 400 << 20;

/// Read a document file. A share that drops out must not take the program with it, so all but
/// the biggest files are read whole.
#[cfg(not(target_arch = "wasm32"))]
pub fn load(p: &Path) -> std::io::Result<papermoth_core::PdfData> {
    let f = std::fs::File::open(p)?;
    if f.metadata()?.len() <= WHOLE {
        return Ok(std::fs::read(p)?.into());
    }
    // SAFETY: only for very big files. Saving never writes into an open file but replaces it.
    let m = unsafe { memmap2::Mmap::map(&f)? };
    Ok(std::sync::Arc::new(m).into())
}
#[cfg(target_arch = "wasm32")]
pub fn load(p: &Path) -> std::io::Result<papermoth_core::PdfData> {
    Ok(std::fs::read(p)?.into())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn old_copies_go() {
        let v: Vec<(String, u64)> = [("2026-12-24 010203 b.pdf", 10), ("2026-12-24 010100 a.pdf", 3 << 30), ("2026-10-01 000000 c.pdf", 10)].map(|(a, b)| (a.to_string(), b)).into();
        assert_eq!(here::too_many(&v, "2026-10-25"), [1, 2]);
        assert_eq!(here::too_many(&v[2..], "2026-10-25"), [0usize; 0]);
        let many: Vec<(String, u64)> = (0..130).map(|i| (format!("2026-12-24 {:06} x.pdf", 999 - i), 1)).collect();
        assert_eq!(here::too_many(&many, "2026-10-25").len(), 30);
    }
    #[test]
    fn answers_of_servers() {
        assert_eq!(answer(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabcde").unwrap(), b"abc");
        assert_eq!(answer(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n").unwrap(), b"abcde");
        assert_eq!(answer(b"HTTP/1.0 200 OK\r\n\r\nall of it").unwrap(), b"all of it");
        assert!(answer(b"HTTP/1.1 404 Not Found\r\n\r\nno").is_none());
        assert!(answer(b"HTTP/1.1 200 OK\r\nContent-Length: 30\r\n\r\ncut").is_none());
    }

    #[test]
    fn a_question_and_its_answer() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0; 2000];
            let mut v = vec![];
            while !v.ends_with(b"question") {
                let n = s.read(&mut b).unwrap();
                v.extend(&b[..n]);
            }
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nanswer").unwrap();
            String::from_utf8(v).unwrap()
        });
        assert_eq!(post(&format!("http://{at}/tsa"), "application/x", b"question").unwrap(), b"answer");
        let q = h.join().unwrap();
        assert!(q.starts_with("POST /tsa HTTP/1.1\r\n") && q.contains("Content-Length: 8"), "{q}");
        assert!(post("https://example.com", "", b"").is_err());
    }
}
