//! OpenSSL, loaded when it is first needed: the way on Linux, where every desktop has it. Also gives the
//! pretend scanner of the tests its secure side.

use super::PATIENCE;
use crate::net::http::Wire;
use crate::{Cancel, Trouble};
use libloading::{Library, Symbol};
use std::ffi::{CString, c_char, c_int, c_long, c_void};
use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

type P = *mut c_void;

/// The functions we use, with the library they live in.
struct Lib {
    client_method: unsafe extern "C" fn() -> P,
    server_method: unsafe extern "C" fn() -> P,
    ctx_new: unsafe extern "C" fn(P) -> P,
    ctx_free: unsafe extern "C" fn(P),
    ctx_ctrl: unsafe extern "C" fn(P, c_int, c_long, P) -> c_long,
    ctx_verify: unsafe extern "C" fn(P, c_int, P),
    ctx_ciphers: unsafe extern "C" fn(P, *const c_char) -> c_int,
    ctx_options: unsafe extern "C" fn(P, u64) -> u64,
    ctx_chain: unsafe extern "C" fn(P, *const c_char) -> c_int,
    ctx_key: unsafe extern "C" fn(P, *const c_char, c_int) -> c_int,
    new: unsafe extern "C" fn(P) -> P,
    free: unsafe extern "C" fn(P),
    ctrl: unsafe extern "C" fn(P, c_int, c_long, P) -> c_long,
    set_fd: unsafe extern "C" fn(P, c_int) -> c_int,
    connect: unsafe extern "C" fn(P) -> c_int,
    accept: unsafe extern "C" fn(P) -> c_int,
    read: unsafe extern "C" fn(P, *mut c_void, c_int) -> c_int,
    write: unsafe extern "C" fn(P, *const c_void, c_int) -> c_int,
    error: unsafe extern "C" fn(P, c_int) -> c_int,
    shutdown: unsafe extern "C" fn(P) -> c_int,
    _lib: Library,
}

const NAMES: &[&str] = &[
    "libssl.so.3",
    "libssl.so.1.1",
    "libssl.so.4",
    "libssl.so",
    "/opt/homebrew/opt/openssl@3/lib/libssl.3.dylib",
    "/usr/local/opt/openssl@3/lib/libssl.3.dylib",
];

fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| {
        // Safety: a well-known library; the types above are those of its header files.
        unsafe {
            let lib = NAMES.iter().find_map(|n| Library::new(n).ok())?;
            macro_rules! f {
                ($n:literal) => {{
                    let s: Symbol<_> = lib.get(concat!($n, "\0").as_bytes()).ok()?;
                    *s
                }};
            }
            Some(Lib {
                client_method: f!("TLS_client_method"),
                server_method: f!("TLS_server_method"),
                ctx_new: f!("SSL_CTX_new"),
                ctx_free: f!("SSL_CTX_free"),
                ctx_ctrl: f!("SSL_CTX_ctrl"),
                ctx_verify: f!("SSL_CTX_set_verify"),
                ctx_ciphers: f!("SSL_CTX_set_cipher_list"),
                ctx_options: f!("SSL_CTX_set_options"),
                ctx_chain: f!("SSL_CTX_use_certificate_chain_file"),
                ctx_key: f!("SSL_CTX_use_PrivateKey_file"),
                new: f!("SSL_new"),
                free: f!("SSL_free"),
                ctrl: f!("SSL_ctrl"),
                set_fd: f!("SSL_set_fd"),
                connect: f!("SSL_connect"),
                accept: f!("SSL_accept"),
                read: f!("SSL_read"),
                write: f!("SSL_write"),
                error: f!("SSL_get_error"),
                shutdown: f!("SSL_shutdown"),
                _lib: lib,
            })
        }
    })
    .as_ref()
}

struct Tls {
    lib: &'static Lib,
    ctx: P,
    ssl: P,
    _tcp: TcpStream,
}
// Safety: only ever used through `&mut self`.
unsafe impl Send for Tls {}

impl Drop for Tls {
    fn drop(&mut self) {
        // Safety: both were made below and are released once.
        unsafe {
            (self.lib.shutdown)(self.ssl);
            (self.lib.free)(self.ssl);
            (self.lib.ctx_free)(self.ctx);
        }
    }
}

pub fn wrap(tcp: TcpStream, host: &str, cancel: &Cancel) -> Result<Box<dyn Wire>, Trouble> {
    let lib = lib().ok_or_else(|| Trouble::NotOffered("a secure connection needs OpenSSL on this computer".into()))?;
    // Safety: calls as the library's manual describes them, on objects that live long enough.
    unsafe {
        let ctx = (lib.ctx_new)((lib.client_method)());
        if ctx.is_null() {
            return Err(Trouble::Strange("no secure context".into()));
        }
        (lib.ctx_verify)(ctx, 0, std::ptr::null_mut());
        // Old scanners: everything from TLS 1.0 on, short keys, no secure renegotiation, no goodbye. A
        // Canon G3020 hangs up on anybody who does not offer SHA-1 signatures.
        (lib.ctx_ctrl)(ctx, 123, 0x0301, std::ptr::null_mut());
        (lib.ctx_ciphers)(ctx, c"ALL:!aNULL:!eNULL:@SECLEVEL=0".as_ptr());
        (lib.ctx_options)(ctx, 0x4 | 0x80);
        let signatures = c"ECDSA+SHA256:RSA-PSS+SHA256:RSA+SHA256:ECDSA+SHA384:RSA-PSS+SHA384:RSA+SHA384:RSA-PSS+SHA512:RSA+SHA512:ECDSA+SHA1:RSA+SHA1";
        (lib.ctx_ctrl)(ctx, 98, 0, signatures.as_ptr() as P);
        let ssl = (lib.new)(ctx);
        let t = Tls { lib, ctx, ssl, _tcp: tcp };
        (lib.set_fd)(ssl, t._tcp.as_raw_fd());
        if host.parse::<std::net::IpAddr>().is_err()
            && let Ok(name) = CString::new(host)
        {
            (lib.ctrl)(ssl, 55, 0, name.as_ptr() as P);
        }
        t.greet(lib.connect, cancel)
    }
}

/// The other side of a connection, for a pretend scanner. The files are in PEM form.
#[cfg_attr(not(feature = "pretend"), allow(dead_code))]
pub fn serve(tcp: TcpStream, certificate: &Path, key: &Path) -> Result<Box<dyn Wire>, Trouble> {
    let lib = lib().ok_or_else(|| Trouble::NotOffered("OpenSSL is not here".into()))?;
    let path = |p: &Path| CString::new(p.to_string_lossy().as_bytes()).unwrap_or_default();
    // Safety: as above.
    unsafe {
        let ctx = (lib.ctx_new)((lib.server_method)());
        if ctx.is_null() {
            return Err(Trouble::Strange("no secure context".into()));
        }
        let ok = (lib.ctx_chain)(ctx, path(certificate).as_ptr()) == 1 && (lib.ctx_key)(ctx, path(key).as_ptr(), 1) == 1;
        let ssl = (lib.new)(ctx);
        let t = Tls { lib, ctx, ssl, _tcp: tcp };
        if !ok {
            return Err(Trouble::Strange("certificate".into()));
        }
        (lib.set_fd)(ssl, t._tcp.as_raw_fd());
        t.greet(lib.accept, &Cancel::new())
    }
}

impl Tls {
    fn greet(self, how: unsafe extern "C" fn(P) -> c_int, cancel: &Cancel) -> Result<Box<dyn Wire>, Trouble> {
        let start = Instant::now();
        loop {
            cancel.check()?;
            // Safety: `ssl` is alive and has a connection.
            let r = unsafe { how(self.ssl) };
            if r == 1 {
                return Ok(Box::new(self));
            }
            let e = self.trouble(r);
            if e.kind() != ErrorKind::WouldBlock {
                return Err(if e.kind() == ErrorKind::ConnectionReset { Trouble::Dropped } else { Trouble::Strange("secure connection".into()) });
            }
            if start.elapsed() > PATIENCE {
                return Err(Trouble::Asleep);
            }
        }
    }
    fn trouble(&self, r: c_int) -> io::Error {
        let os = io::Error::last_os_error();
        // Safety: `ssl` is alive; this only looks.
        match unsafe { (self.lib.error)(self.ssl, r) } {
            2 | 3 => ErrorKind::WouldBlock.into(),
            5 if matches!(os.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => ErrorKind::WouldBlock.into(),
            5 | 6 => ErrorKind::ConnectionReset.into(),
            _ => ErrorKind::InvalidData.into(),
        }
    }
}

impl Read for Tls {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Safety: `ssl` is alive and the buffer is ours.
        let n = unsafe { (self.lib.read)(self.ssl, buf.as_mut_ptr() as P, buf.len().min(1 << 30) as c_int) };
        if n > 0 {
            return Ok(n as usize);
        }
        // 6: the other side has said goodbye.
        // Safety: as in `trouble`.
        if unsafe { (self.lib.error)(self.ssl, n) } == 6 { Ok(0) } else { Err(self.trouble(n)) }
    }
}
impl Write for Tls {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // Safety: as in `read`.
        let n = unsafe { (self.lib.write)(self.ssl, buf.as_ptr() as *const c_void, buf.len().min(1 << 30) as c_int) };
        if n > 0 { Ok(n as usize) } else { Err(self.trouble(n)) }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
