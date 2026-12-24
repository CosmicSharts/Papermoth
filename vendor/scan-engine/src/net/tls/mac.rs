//! Secure Transport. Old, but it is on every Mac, works over a connection of our own and still talks to
//! scanners that newer code turns away.

use super::PATIENCE;
use crate::net::http::Wire;
use crate::{Cancel, Trouble};
use std::ffi::{c_char, c_void};
use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::Instant;

type Ctx = *mut c_void;
type Io = extern "C" fn(*const c_void, *mut c_void, *mut usize) -> i32;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SSLCreateContext(alloc: *const c_void, side: i32, kind: i32) -> Ctx;
    fn SSLSetIOFuncs(c: Ctx, read: Io, write: Io) -> i32;
    fn SSLSetConnection(c: Ctx, to: *const c_void) -> i32;
    fn SSLSetPeerDomainName(c: Ctx, name: *const c_char, len: usize) -> i32;
    fn SSLSetSessionOption(c: Ctx, option: i32, value: u8) -> i32;
    fn SSLSetProtocolVersionMin(c: Ctx, version: i32) -> i32;
    fn SSLHandshake(c: Ctx) -> i32;
    fn SSLRead(c: Ctx, to: *mut c_void, len: usize, done: *mut usize) -> i32;
    fn SSLWrite(c: Ctx, from: *const c_void, len: usize, done: *mut usize) -> i32;
    fn SSLClose(c: Ctx) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(x: *const c_void);
}

const WOULD_BLOCK: i32 = -9803;
const CLOSED: i32 = -9805;
const CLOSED_ABORT: i32 = -9806;
const CLOSED_NO_NOTIFY: i32 = -9816;
const SERVER_SHOWN: i32 = -9841;

struct Tls {
    ctx: Ctx,
    /// Boxed, because the context keeps its address.
    tcp: Box<TcpStream>,
}
// Safety: the context is only ever used through `&mut self`.
unsafe impl Send for Tls {}

impl Drop for Tls {
    fn drop(&mut self) {
        // Safety: made by `SSLCreateContext` and not released before.
        unsafe {
            SSLClose(self.ctx);
            CFRelease(self.ctx);
        }
    }
}

extern "C" fn pull(to: *const c_void, data: *mut c_void, len: *mut usize) -> i32 {
    // Safety: `to` is the boxed stream of a living `Tls`, and the system gives a buffer of `len` bytes.
    let (mut tcp, buf) = unsafe { (&*(to as *const TcpStream), std::slice::from_raw_parts_mut(data as *mut u8, *len)) };
    let (mut done, mut r) = (0, 0);
    while done < buf.len() {
        match tcp.read(&mut buf[done..]) {
            Ok(0) => {
                r = CLOSED;
                break;
            }
            Ok(n) => done += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => {
                r = if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) { WOULD_BLOCK } else { CLOSED_ABORT };
                break;
            }
        }
    }
    // Safety: as above.
    unsafe { *len = done };
    r
}

extern "C" fn push(to: *const c_void, data: *mut c_void, len: *mut usize) -> i32 {
    // Safety: as in `pull`.
    let (mut tcp, buf) = unsafe { (&*(to as *const TcpStream), std::slice::from_raw_parts(data as *const u8, *len)) };
    if tcp.write_all(buf).is_ok() { 0 } else { CLOSED_ABORT }
}

pub fn wrap(tcp: TcpStream, host: &str, cancel: &Cancel) -> Result<Box<dyn Wire>, Trouble> {
    let tcp = Box::new(tcp);
    // Safety: plain calls on a fresh context; the boxed stream lives as long as the context.
    unsafe {
        let ctx = SSLCreateContext(std::ptr::null(), 1, 0);
        if ctx.is_null() {
            return Err(Trouble::Strange("no secure context".into()));
        }
        let t = Tls { ctx, tcp };
        SSLSetIOFuncs(ctx, pull, push);
        SSLSetConnection(ctx, &*t.tcp as *const TcpStream as *const c_void);
        // Stop after the certificate has arrived, instead of refusing a home-made one.
        SSLSetSessionOption(ctx, 0, 1);
        SSLSetProtocolVersionMin(ctx, 4);
        if host.parse::<std::net::IpAddr>().is_err() {
            SSLSetPeerDomainName(ctx, host.as_ptr() as *const c_char, host.len());
        }
        let start = Instant::now();
        loop {
            cancel.check()?;
            match SSLHandshake(ctx) {
                0 => return Ok(Box::new(t)),
                WOULD_BLOCK | SERVER_SHOWN if start.elapsed() < PATIENCE => {}
                WOULD_BLOCK | SERVER_SHOWN => return Err(Trouble::Asleep),
                CLOSED | CLOSED_ABORT | CLOSED_NO_NOTIFY => return Err(Trouble::Dropped),
                e => return Err(Trouble::Strange(format!("secure connection {e}"))),
            }
        }
    }
}

impl Read for Tls {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        // Safety: the context is alive and the buffer is ours.
        let r = unsafe { SSLRead(self.ctx, buf.as_mut_ptr() as *mut c_void, buf.len(), &mut n) };
        match r {
            _ if n > 0 => Ok(n),
            0 | CLOSED | CLOSED_NO_NOTIFY => Ok(0),
            WOULD_BLOCK => Err(ErrorKind::WouldBlock.into()),
            _ => Err(ErrorKind::ConnectionReset.into()),
        }
    }
}
impl Write for Tls {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut n = 0;
        // Safety: as in `read`.
        let r = unsafe { SSLWrite(self.ctx, buf.as_ptr() as *const c_void, buf.len(), &mut n) };
        if r == 0 || n > 0 { Ok(n) } else { Err(ErrorKind::ConnectionReset.into()) }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
