//! Making documents from other things.

use crate::app::App;
use crate::platform::{self, Ask, Picked};
use crate::run::Pasted;

pub fn from_files(app: &mut App) {
    let a = Ask::new("Make a PDF from", &[platform::READABLE]).within(&app.s.prefs.last_folder.clone());
    platform::ask_open(app, a, true, |app, v| {
        if v.len() == 1 { app.open_all(v) } else { crate::combine::with(app, v) }
    });
}

/// A new document from the picture or words on the clipboard.
pub fn from_clipboard(app: &mut App) {
    let p = app.s.pasted.take().or_else(|| platform::clipboard_picture().map(|p| Pasted::Picture(p.0, p.1, p.2))).or_else(|| platform::clipboard_text().map(Pasted::Text));
    let d = match p {
        Some(Pasted::Picture(w, h, px)) => papermoth_core::create::from_pixels(w as u32, h as u32, &px),
        Some(Pasted::Text(t)) if !t.trim().is_empty() => papermoth_core::create::from_file("clipboard.txt", t.as_bytes()),
        _ => Err("There is nothing on the clipboard to make a document from.".into()),
    };
    match d {
        Ok(d) => {
            app.add_tab(d, "Clipboard.pdf", None, "");
            if let Some(t) = app.tab() {
                t.mark_new();
            }
        }
        Err(e) => app.say(&e, true),
    }
}

/// Turn kinds of pictures that only the system knows into ones we know.
pub fn known(f: Picked) -> Picked {
    #[cfg(target_os = "macos")]
    if matches!(f.ext().as_str(), "heic" | "heif" | "avif" | "psd" | "rtf" | "doc" | "odt" | "webarchive" | "rtfd" | "icns" | "jp2" | "dng" | "cr2" | "nef" | "arw")
        && let Some(p) = &f.path
    {
        let words = matches!(f.ext().as_str(), "rtf" | "doc" | "odt" | "webarchive" | "rtfd");
        let out = std::env::temp_dir().join(format!("papermoth-{}-{}.{}", std::process::id(), crate::service::fresh(), if words { "html" } else { "jpg" }));
        let r = if words {
            std::process::Command::new("textutil").args(["-convert", "html", "-output"]).arg(&out).arg(p).output()
        } else {
            std::process::Command::new("sips").args(["-s", "format", "jpeg", "-s", "formatOptions", "92"]).arg(p).arg("--out").arg(&out).output()
        };
        if r.is_ok_and(|r| r.status.success())
            && let Ok(b) = std::fs::read(&out)
        {
            let _ = std::fs::remove_file(&out);
            let ext = if words { "html" } else { "jpg" };
            return Picked { name: format!("{}.{ext}", crate::files::stem(&f.name)), path: None, bytes: Some(std::sync::Arc::new(b)) };
        }
    }
    f
}
