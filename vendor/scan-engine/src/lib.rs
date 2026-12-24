//! Finds scanners, scans, cleans up the pages and reads their text. It opens no windows.
//!
//! The steps are `find`, `abilities`, `scan`, `clean` and `read`. All of them except `find` block, so
//! call them from a thread of your own. Every long one takes a [`Cancel`].

// A browser has no scanners, and most of the code that talks to them stays unused there.
#![cfg_attr(not(any(unix, windows)), allow(dead_code))]

mod cable;
mod cancel;
pub mod clean;
pub mod find;
mod jpeg;
mod net;
mod parallel;
pub mod picture;
pub mod read;
pub mod scan;
mod trouble;

pub use cancel::Cancel;
pub use clean::{CleanUp, Cleaned, Corners, Crop, Look, Slot, Turn, clean, pair_sides, things};
pub use find::{Finder, Found, Link, Scanner, at_address, find};
pub use picture::Picture;
pub use read::{Area, Line, ReadSettings, Reading, Word, languages, read, warm_up};
pub use scan::{Abilities, Colour, Event, Feeder, Limits, Page, Paper, Settings, Source, Stage, State, abilities, scan, state};
pub use trouble::Trouble;

/// What only the pretend scanner of the tests needs.
#[cfg(feature = "pretend")]
pub mod testing {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::path::Path;

    pub trait Both: Read + Write + Send {}
    impl<T: Read + Write + Send> Both for T {}

    /// The scanner's side of an encrypted connection. Not on Windows, which has no OpenSSL.
    #[cfg(not(unix))]
    pub fn serve(_: TcpStream, _: &Path, _: &Path) -> Result<Box<dyn Both>, crate::Trouble> {
        Err(crate::Trouble::Strange("no encryption for tests here".into()))
    }
    /// The scanner's side of an encrypted connection.
    #[cfg(unix)]
    pub fn serve(tcp: TcpStream, certificate: &Path, key: &Path) -> Result<Box<dyn Both>, crate::Trouble> {
        crate::net::tls::openssl::serve(tcp, certificate, key).map(|w| Box::new(w) as Box<dyn Both>)
    }
}
