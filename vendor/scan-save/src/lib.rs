//! Saves scanned pages: as a PDF that can be searched, or as pictures. And finds a sensible name for the
//! file in the words on the page.

mod date;
mod font;
pub mod name;
pub mod pdf;
mod profile;
mod ready;

pub use date::{Date, dates};
pub use name::suggest;
pub use pdf::{Details, Page, Pdf};
pub use ready::Ready;

use std::io::Write;
use std::path::{Path, PathBuf};

/// Write a file so that it is either there completely or not at all: first under another name in the same
/// folder, then moved into place. `f` writes the content.
pub fn whole_file(to: &Path, f: impl FnOnce(&mut dyn Write) -> std::io::Result<()>) -> std::io::Result<()> {
    let folder = to.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let mut hidden = std::ffi::OsString::from(".");
    hidden.push(to.file_name().unwrap_or_default());
    hidden.push(format!(".{}.part", std::process::id()));
    let part = folder.join(hidden);
    let done = (|| {
        let mut w = std::io::BufWriter::new(std::fs::File::create(&part)?);
        f(&mut w)?;
        w.flush()?;
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&part, to)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// A path that is not taken yet: "name.pdf", then "name 2.pdf", "name 3.pdf".
pub fn free_path(folder: &Path, name: &str, ending: &str) -> PathBuf {
    (1..)
        .map(|n| folder.join(if n == 1 { format!("{name}.{ending}") } else { format!("{name} {n}.{ending}") }))
        .find(|p| !p.exists())
        .unwrap_or_else(|| folder.join(format!("{name}.{ending}")))
}
