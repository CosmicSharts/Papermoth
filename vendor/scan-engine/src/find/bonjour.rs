//! Finding scanners through the Mac's own Bonjour service.

use super::{Crowd, Found, Notice, PLAIN, SECURE, notes};
use crate::{Cancel, Trouble};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

type Ref = *mut c_void;
type Browsed = extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type Resolved = extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_char, u16, u16, *const u8, *mut c_void);
type Addressed = extern "C" fn(Ref, u32, u32, i32, *const c_char, *const libc::sockaddr, u32, *mut c_void);

unsafe extern "C" {
    fn DNSServiceBrowse(r: *mut Ref, flags: u32, road: u32, kind: *const c_char, domain: *const c_char, f: Browsed, x: *mut c_void) -> i32;
    fn DNSServiceResolve(r: *mut Ref, flags: u32, road: u32, name: *const c_char, kind: *const c_char, domain: *const c_char, f: Resolved, x: *mut c_void) -> i32;
    fn DNSServiceGetAddrInfo(r: *mut Ref, flags: u32, road: u32, protocol: u32, host: *const c_char, f: Addressed, x: *mut c_void) -> i32;
    fn DNSServiceRefSockFD(r: Ref) -> c_int;
    fn DNSServiceProcessResult(r: Ref) -> i32;
    fn DNSServiceRefDeallocate(r: Ref);
}

/// The person has said no under Local Network.
const DENIED: i32 = -65570;

type Key = (String, bool, u32);

enum News {
    Here { key: Key, domain: CString },
    Gone(Key),
    Resolved { key: Key, host: CString, port: u16, notes: Vec<(String, String)> },
    Address { key: Key, address: IpAddr },
    Trouble(i32),
}

/// What a callback needs to know.
struct Post {
    tx: Sender<News>,
    key: Key,
}

/// A question that is being answered. Dropping it ends it.
struct Asked {
    r: Ref,
    fd: c_int,
    key: Key,
    born: Instant,
    browse: bool,
    _post: Box<Post>,
}
impl Drop for Asked {
    fn drop(&mut self) {
        // Safety: made by the calls below and ended once; the post outlives it.
        unsafe { DNSServiceRefDeallocate(self.r) }
    }
}

fn text(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

extern "C" fn browsed(_: Ref, flags: u32, road: u32, e: i32, name: *const c_char, _: *const c_char, domain: *const c_char, x: *mut c_void) {
    // Safety: `x` is the boxed post of a question that is still open.
    let p = unsafe { &*(x as *const Post) };
    let key = (text(name), p.key.1, road);
    let _ = p.tx.send(if e != 0 {
        News::Trouble(e)
    } else if flags & 2 != 0 {
        News::Here { key, domain: CString::new(text(domain)).unwrap_or_default() }
    } else {
        News::Gone(key)
    });
}

extern "C" fn resolved(_: Ref, _: u32, _: u32, e: i32, _: *const c_char, host: *const c_char, port: u16, n: u16, txt: *const u8, x: *mut c_void) {
    // Safety: as above; the notes are `n` bytes long.
    let (p, t) = unsafe { (&*(x as *const Post), if txt.is_null() { &[][..] } else { std::slice::from_raw_parts(txt, n as usize) }) };
    if e == 0 {
        let host = CString::new(text(host)).unwrap_or_default();
        let _ = p.tx.send(News::Resolved { key: p.key.clone(), host, port: u16::from_be(port), notes: notes(t) });
    }
}

extern "C" fn addressed(_: Ref, flags: u32, _: u32, e: i32, _: *const c_char, a: *const libc::sockaddr, _: u32, x: *mut c_void) {
    if e != 0 || flags & 2 == 0 || a.is_null() {
        return;
    }
    // Safety: as above; the family says what kind of address it is.
    let (p, v4) = unsafe {
        let p = &*(x as *const Post);
        if (*a).sa_family as i32 != libc::AF_INET {
            return;
        }
        (p, (*(a as *const libc::sockaddr_in)).sin_addr.s_addr)
    };
    let _ = p.tx.send(News::Address { key: p.key.clone(), address: Ipv4Addr::from(u32::from_be(v4)).into() });
}

fn open(key: Key, browse: bool, tx: &Sender<News>, f: impl FnOnce(*mut Ref, *mut c_void) -> i32) -> Result<Asked, i32> {
    let post = Box::new(Post { tx: tx.clone(), key: key.clone() });
    let mut r = std::ptr::null_mut();
    let e = f(&mut r, &*post as *const Post as *mut c_void);
    if e != 0 {
        return Err(e);
    }
    // Safety: the question was accepted.
    let fd = unsafe { DNSServiceRefSockFD(r) };
    Ok(Asked { r, fd, key, born: Instant::now(), browse, _post: post })
}

fn kind(secure: bool) -> CString {
    CString::new(if secure { SECURE } else { PLAIN }).unwrap_or_default()
}

/// Look until told to stop. An error means that the service cannot be used.
pub fn look(stop: &Cancel, on: &mut dyn FnMut(Found)) -> Result<(), Trouble> {
    let start = Instant::now();
    let (tx, rx) = channel();
    let fail = |e| if e == DENIED { Trouble::NotAllowed } else { Trouble::Strange(format!("Bonjour {e}")) };
    let browse = |secure: bool| {
        let k = kind(secure);
        // Safety: the strings live through the call, the post as long as the question.
        open((String::new(), secure, 0), true, &tx, |r, x| unsafe { DNSServiceBrowse(r, 0, 0, k.as_ptr(), c"local".as_ptr(), browsed, x) }).map_err(fail)
    };
    let mut asked = vec![browse(false)?, browse(true)?];
    let (mut asked_at, mut patience) = (start, Duration::from_secs(4));
    let mut crowd = Crowd::default();
    let mut half: Vec<Notice> = vec![];
    let mut looked = false;
    while !stop.is_cancelled() {
        let mut fds: Vec<libc::pollfd> = asked.iter().map(|a| libc::pollfd { fd: a.fd, events: libc::POLLIN, revents: 0 }).collect();
        // Safety: a list of our own, with its length.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 80) };
        if n > 0 {
            for (a, f) in asked.iter().zip(&fds) {
                if f.revents != 0 {
                    // Safety: the question is open and has an answer waiting.
                    let e = unsafe { DNSServiceProcessResult(a.r) };
                    if e != 0 {
                        return Err(fail(e));
                    }
                }
            }
        }
        for news in rx.try_iter().collect::<Vec<_>>() {
            match news {
                News::Trouble(e) => return Err(fail(e)),
                News::Here { key, domain } => {
                    let (k, name) = (kind(key.1), CString::new(key.0.clone()).unwrap_or_default());
                    // Safety: as above.
                    let q = open(key.clone(), false, &tx, |r, x| unsafe {
                        DNSServiceResolve(r, 0, key.2, name.as_ptr(), k.as_ptr(), domain.as_ptr(), resolved, x)
                    });
                    asked.extend(q);
                }
                News::Gone(key) => {
                    half.retain(|n| n.key != key);
                    asked.retain(|a| a.browse || a.key != key);
                    crowd.remove(|n| n.key == key, on);
                }
                News::Resolved { key, host, port, notes } => {
                    half.retain(|n| n.key != key);
                    half.push(Notice { key: key.clone(), host: host.to_string_lossy().into_owned(), port, address: None, notes });
                    asked.retain(|a| a.browse || a.key != key);
                    // Safety: as above.
                    let q = open(key.clone(), false, &tx, |r, x| unsafe { DNSServiceGetAddrInfo(r, 0, key.2, 1, host.as_ptr(), addressed, x) });
                    asked.extend(q);
                }
                News::Address { key, address } => {
                    if let Some(n) = half.iter_mut().find(|n| n.key == key) {
                        n.address = Some(address);
                        crowd.put(n.clone(), on);
                    }
                    asked.retain(|a| a.browse || a.key != key);
                }
            }
        }
        // A scanner whose address does not come is still worth showing; its name may do.
        asked.retain(|a| {
            let old = !a.browse && a.born.elapsed() > Duration::from_secs(3);
            if old && let Some(n) = half.iter().find(|n| n.key == a.key) {
                crowd.put(n.clone(), on);
            }
            !old
        });
        // While the Mac waits for the person to allow it, a question gets no answer at all, and may not
        // get one afterwards either. So ask anew as long as nothing was found, less and less often.
        if crowd.notices.is_empty() && half.is_empty() && asked_at.elapsed() > patience {
            asked = vec![browse(false)?, browse(true)?];
            asked_at = Instant::now();
            patience = (patience * 5 / 4).min(Duration::from_secs(15));
        }
        if !looked && start.elapsed() > Duration::from_millis(2500) {
            looked = true;
            on(Found::Looked);
        }
    }
    Ok(())
}
