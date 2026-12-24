//! Encrypted connections, with what each system brings along: that is the only thing that gets on with
//! old scanners, and it adds nothing to the size of the program.
//!
//! Scanners sign their own certificates, and some make a new one each time, so there is nothing to
//! check them against. The encryption keeps others from listening in; it does not prove who answers.

use super::http::Wire;
use crate::{Cancel, Trouble};
use std::net::TcpStream;
use std::time::Duration;

/// Small scanners need seconds to work out a key.
const PATIENCE: Duration = Duration::from_secs(25);

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as system;

#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as system;

#[cfg(all(unix, any(not(target_os = "macos"), feature = "pretend")))]
pub mod openssl;
#[cfg(all(unix, not(target_os = "macos")))]
use openssl as system;

// Nothing to connect with in a browser.
#[cfg(not(any(unix, windows)))]
mod system {
    use super::*;
    pub fn wrap(_: TcpStream, _: &str, _: &Cancel) -> Result<Box<dyn Wire>, Trouble> {
        Err(Trouble::OutOfReach)
    }
}

pub(crate) fn wrap(tcp: TcpStream, host: &str, cancel: &Cancel) -> Result<Box<dyn Wire>, Trouble> {
    #[cfg(all(target_os = "macos", feature = "pretend"))]
    if std::env::var_os("PLATEN_OPENSSL").is_some() {
        // For testing the Linux way on a Mac.
        return openssl::wrap(tcp, host, cancel);
    }
    system::wrap(tcp, host, cancel)
}
