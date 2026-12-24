//! Asking the network directly: "is there a scanner here?" (multicast DNS). Used on Windows and Linux.

use super::{Crowd, Found, Notice, PLAIN, SECURE, notes};
use crate::Cancel;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const PTR: u16 = 12;
const TXT: u16 = 16;
const A: u16 = 1;
const AAAA: u16 = 28;
const SRV: u16 = 33;

#[derive(Debug, PartialEq)]
enum Fact {
    Name(String),
    Service { host: String, port: u16 },
    Notes(Vec<(String, String)>),
    Address(IpAddr),
}

/// One statement in an answer: about `name`, true for `life` seconds.
#[derive(Debug, PartialEq)]
struct Record {
    name: String,
    life: u32,
    fact: Fact,
}

/// Read a name, following its shortcuts into other parts of the message.
fn name(m: &[u8], mut at: usize) -> Option<(String, usize)> {
    let (mut out, mut end, mut jumps) = (String::new(), None, 0);
    loop {
        let n = *m.get(at)? as usize;
        match n >> 6 {
            0 if n == 0 => return Some((out, end.unwrap_or(at + 1))),
            0 => {
                let part = m.get(at + 1..at + 1 + n)?;
                if !out.is_empty() {
                    out.push('.');
                }
                // A dot inside a part of the name is written with a backslash.
                for c in String::from_utf8_lossy(part).chars() {
                    if matches!(c, '.' | '\\') {
                        out.push('\\');
                    }
                    out.push(c);
                }
                at += 1 + n;
            }
            3 => {
                let to = (n & 0x3F) << 8 | *m.get(at + 1)? as usize;
                end.get_or_insert(at + 2);
                jumps += 1;
                if jumps > 20 || to >= m.len() {
                    return None;
                }
                at = to;
            }
            _ => return None,
        }
        if out.len() > 1024 {
            return None;
        }
    }
}

fn read(m: &[u8]) -> Option<Vec<Record>> {
    let u16_at = |i: usize| Some(u16::from_be_bytes([*m.get(i)?, *m.get(i + 1)?]));
    let mut at = 12;
    for _ in 0..u16_at(4)? {
        at = name(m, at)?.1 + 4;
    }
    let count = u16_at(6)? as usize + u16_at(8)? as usize + u16_at(10)? as usize;
    let mut v = vec![];
    for _ in 0..count.min(400) {
        let Some((n, i)) = name(m, at) else { break };
        let (Some(kind), Some(hi), Some(lo), Some(len)) = (u16_at(i), u16_at(i + 4), u16_at(i + 6), u16_at(i + 8)) else { break };
        let data = i + 10;
        let Some(d) = m.get(data..data + len as usize) else { break };
        at = data + len as usize;
        let fact = match kind {
            PTR => name(m, data).map(|n| Fact::Name(n.0)),
            SRV if d.len() > 6 => name(m, data + 6).map(|h| Fact::Service { host: h.0, port: u16::from_be_bytes([d[4], d[5]]) }),
            TXT => Some(Fact::Notes(notes(d))),
            A if d.len() == 4 => Some(Fact::Address(Ipv4Addr::new(d[0], d[1], d[2], d[3]).into())),
            AAAA => <[u8; 16]>::try_from(d).ok().map(|d| Fact::Address(Ipv6Addr::from(d).into())),
            _ => None,
        };
        if let Some(fact) = fact {
            v.push(Record { name: n, life: (hi as u32) << 16 | lo as u32, fact });
        }
    }
    Some(v)
}

/// Write a question for each name.
fn ask(q: &[(String, u16)]) -> Vec<u8> {
    let mut m = vec![0, 0, 0, 0, 0, q.len() as u8, 0, 0, 0, 0, 0, 0];
    for (n, kind) in q {
        let mut part = String::new();
        let mut chars = n.chars();
        let mut put = |p: &mut String| {
            let b = p.as_bytes();
            if !b.is_empty() {
                m.push(b.len().min(63) as u8);
                m.extend(&b[..b.len().min(63)]);
            }
            p.clear();
        };
        while let Some(c) = chars.next() {
            match c {
                '\\' => part.extend(chars.next()),
                '.' => put(&mut part),
                c => part.push(c),
            }
        }
        put(&mut part);
        m.push(0);
        m.extend(kind.to_be_bytes());
        // "Answer me directly."
        m.extend([0x80, 0x01]);
    }
    m
}

/// This computer's own addresses, one for each network it is on.
#[cfg(unix)]
fn roads() -> Vec<Ipv4Addr> {
    let mut v = vec![];
    // Safety: the list is made by the system, read here and given back.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) == 0 {
            let mut i = list;
            while !i.is_null() {
                let a = &*i;
                let up = a.ifa_flags as i32 & libc::IFF_UP != 0 && a.ifa_flags as i32 & libc::IFF_MULTICAST != 0;
                if up && !a.ifa_addr.is_null() && (*a.ifa_addr).sa_family as i32 == libc::AF_INET {
                    let s = &*(a.ifa_addr as *const libc::sockaddr_in);
                    v.push(Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr)));
                }
                i = a.ifa_next;
            }
            libc::freeifaddrs(list);
        }
    }
    v.retain(|a| !a.is_loopback());
    v
}

#[cfg(windows)]
fn roads() -> Vec<Ipv4Addr> {
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    let mut v = vec![];
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 32 << 10;
    for _ in 0..3 {
        let mut b = vec![0u64; (size as usize).div_ceil(8)];
        let list = b.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        // Safety: the system fills our buffer with a list that points only into that buffer, or says
        // that it needs a larger one.
        unsafe {
            if GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(list), &mut size) != 0 {
                continue;
            }
            let mut i = list;
            while !i.is_null() {
                let a = &*i;
                // 1 is "up".
                let mut u = if a.OperStatus.0 == 1 { a.FirstUnicastAddress } else { std::ptr::null_mut() };
                while !u.is_null() {
                    let s = (*u).Address.lpSockaddr as *const SOCKADDR_IN;
                    if !s.is_null() && (*s).sin_family == AF_INET {
                        v.push(Ipv4Addr::from(u32::from_be((*s).sin_addr.S_un.S_addr)));
                    }
                    u = (*u).Next;
                }
                i = a.Next;
            }
        }
        break;
    }
    v.retain(|a| !a.is_loopback());
    v
}

/// Send what goes to the whole network out by this road.
#[cfg(unix)]
fn aim(s: &UdpSocket, by: Ipv4Addr) {
    use std::os::fd::AsRawFd;
    let a = libc::in_addr { s_addr: u32::from(by).to_be() };
    // Safety: a plain option of our own socket, with the size of its value.
    unsafe {
        libc::setsockopt(s.as_raw_fd(), libc::IPPROTO_IP, libc::IP_MULTICAST_IF, &a as *const _ as *const _, size_of_val(&a) as u32);
    }
}
#[cfg(windows)]
fn aim(s: &UdpSocket, by: Ipv4Addr) {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Networking::WinSock::{IP_MULTICAST_IF, IPPROTO_IP, SOCKET, setsockopt};
    // Safety: a plain option of our own socket.
    unsafe {
        setsockopt(SOCKET(s.as_raw_socket() as usize), IPPROTO_IP.0, IP_MULTICAST_IF, Some(&by.octets()));
    }
}

// A browser has no networks of its own to look at.
#[cfg(not(any(unix, windows)))]
fn roads() -> Vec<Ipv4Addr> {
    vec![]
}
#[cfg(not(any(unix, windows)))]
fn aim(_: &UdpSocket, _: Ipv4Addr) {}

fn sockets() -> Vec<UdpSocket> {
    let mut v = vec![];
    let mut roads = roads();
    if roads.is_empty() {
        roads.push(Ipv4Addr::UNSPECIFIED);
    }
    for r in roads {
        if let Ok(s) = UdpSocket::bind((r, 0)) {
            if !r.is_unspecified() {
                aim(&s, r);
            }
            let _ = s.set_multicast_ttl_v4(255);
            let _ = s.set_nonblocking(true);
            v.push(s);
        }
    }
    v
}

/// All facts heard so far.
#[derive(Default)]
struct Memory {
    /// Announcement, encrypted, last heard.
    here: Vec<(String, bool, Instant)>,
    services: Vec<(String, String, u16)>,
    notes: Vec<(String, Vec<(String, String)>)>,
    addresses: Vec<(String, IpAddr)>,
}

fn set<T>(v: &mut Vec<T>, x: T, same: impl Fn(&T) -> bool) {
    match v.iter_mut().find(|o| same(o)) {
        Some(o) => *o = x,
        None => v.push(x),
    }
}

impl Memory {
    fn learn(&mut self, r: Record) {
        let n = r.name;
        match r.fact {
            Fact::Name(who) => {
                let l = n.to_ascii_lowercase();
                let secure = l.starts_with(SECURE);
                if !secure && !l.starts_with(PLAIN) {
                    return;
                }
                if r.life == 0 {
                    self.here.retain(|h| h.0 != who);
                } else {
                    let key = who.clone();
                    set(&mut self.here, (who, secure, Instant::now()), |h| h.0 == key && h.1 == secure);
                }
            }
            Fact::Service { host, port } => {
                let key = n.clone();
                set(&mut self.services, (n, host, port), |s| s.0.eq_ignore_ascii_case(&key));
            }
            Fact::Notes(t) => {
                let key = n.clone();
                set(&mut self.notes, (n, t), |s| s.0.eq_ignore_ascii_case(&key));
            }
            Fact::Address(a) => {
                let old = self.addresses.iter().find(|o| o.0.eq_ignore_ascii_case(&n)).map(|o| o.1);
                // Prefer the old kind of address; many scanners do not listen on the new one.
                if a.is_ipv4() || old.is_none_or(|o| o.is_ipv6()) {
                    let key = n.clone();
                    set(&mut self.addresses, (n, a), |s| s.0.eq_ignore_ascii_case(&key));
                }
            }
        }
    }
    fn missing(&self) -> Vec<(String, u16)> {
        let mut q = vec![];
        for h in &self.here {
            match self.services.iter().find(|s| s.0.eq_ignore_ascii_case(&h.0)) {
                None => q.push((h.0.clone(), SRV)),
                Some(s) if !self.addresses.iter().any(|a| a.0.eq_ignore_ascii_case(&s.1)) => q.push((s.1.clone(), A)),
                _ => {}
            }
            if !self.notes.iter().any(|n| n.0.eq_ignore_ascii_case(&h.0)) {
                q.push((h.0.clone(), TXT));
            }
        }
        q.truncate(20);
        q
    }
    fn notices(&self) -> Vec<Notice> {
        self.here
            .iter()
            .filter_map(|h| {
                let s = self.services.iter().find(|s| s.0.eq_ignore_ascii_case(&h.0))?;
                Some(Notice {
                    key: (first(&h.0), h.1, 0),
                    host: s.1.clone(),
                    port: s.2,
                    address: self.addresses.iter().find(|a| a.0.eq_ignore_ascii_case(&s.1)).map(|a| a.1),
                    notes: self.notes.iter().find(|n| n.0.eq_ignore_ascii_case(&h.0)).map(|n| n.1.clone())?,
                })
            })
            .collect()
    }
}

/// The scanner's name, from `Name\.with dots._uscan._tcp.local`.
fn first(full: &str) -> String {
    let mut s = String::new();
    let mut c = full.chars();
    while let Some(x) = c.next() {
        match x {
            '\\' => s.extend(c.next()),
            '.' => break,
            x => s.push(x),
        }
    }
    s
}

/// The address everybody listens on. Tests use one of their own.
fn everybody() -> SocketAddr {
    std::env::var("PLATEN_MDNS").ok().and_then(|s| s.parse().ok()).unwrap_or(SocketAddr::from(([224, 0, 0, 251], 5353)))
}

pub fn look(stop: &Cancel, on: &mut dyn FnMut(Found)) {
    let to = everybody();
    let local = to.ip().is_loopback();
    let start = Instant::now();
    let mut socks = vec![];
    let (mut crowd, mut mem) = (Crowd::default(), Memory::default());
    let (mut next, mut round, mut looked) = (start, 0u32, false);
    let mut buf = vec![0; 9000];
    let list = [(format!("{PLAIN}.local"), PTR), (format!("{SECURE}.local"), PTR)];
    while !stop.is_cancelled() {
        if Instant::now() >= next {
            // The computer may have joined another network since.
            if round < 2 || round.is_multiple_of(4) || socks.is_empty() {
                socks = if local { UdpSocket::bind("127.0.0.1:0").into_iter().inspect(|s| drop(s.set_nonblocking(true))).collect() } else { sockets() };
            }
            let mut q = list.to_vec();
            q.extend(mem.missing());
            let m = ask(&q);
            for s in &socks {
                let _ = s.send_to(&m, to);
            }
            // Often at first, then now and then.
            next = Instant::now() + Duration::from_millis([250, 750, 1500, 2500, 5000].get(round as usize).copied().unwrap_or(15_000));
            round += 1;
        }
        let mut heard = false;
        for s in &socks {
            while let Ok((n, _)) = s.recv_from(&mut buf) {
                for r in read(&buf[..n]).unwrap_or_default() {
                    mem.learn(r);
                    heard = true;
                }
            }
        }
        // Silent for a minute, asked four times: it has gone.
        let before = mem.here.len();
        mem.here.retain(|h| h.2.elapsed() < Duration::from_secs(70));
        if heard || before != mem.here.len() {
            let now = mem.notices();
            crowd.remove(|n| !now.iter().any(|x| x.key == n.key), on);
            for n in now {
                crowd.put(n, on);
            }
            if heard && !mem.missing().is_empty() {
                next = next.min(Instant::now() + Duration::from_millis(60));
            }
        }
        if !looked && start.elapsed() > Duration::from_millis(3000) {
            looked = true;
            on(Found::Looked);
        }
        let calm = start.elapsed() > Duration::from_secs(20);
        if stop.sleep(Duration::from_millis(if calm { 250 } else { 25 })).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_can_be_read_back() {
        let q = [("_uscan._tcp.local".to_string(), PTR), ("My\\. Scanner._uscan._tcp.local".to_string(), SRV)];
        let m = ask(&q);
        let (a, at) = name(&m, 12).unwrap();
        assert_eq!(a, q[0].0);
        assert_eq!(name(&m, at + 4).unwrap().0, q[1].0);
        assert_eq!(first(&q[1].0), "My. Scanner");
    }

    #[test]
    fn answers_with_shortcuts_and_nonsense() {
        // Header: one answer. The name points at itself further on.
        let mut m = vec![0, 0, 0x84, 0, 0, 0, 0, 2, 0, 0, 0, 0];
        m.extend(b"\x06_uscan\x04_tcp\x05local\x00");
        m.extend([0, 12, 0, 1, 0, 0, 0, 120, 0, 4]);
        m.extend(b"\x01S\xC0\x0C");
        m.extend(b"\x01h\xC0\x18");
        m.extend([0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4, 10, 0, 0, 7]);
        let r = read(&m).unwrap();
        assert_eq!(r[0].fact, Fact::Name("S._uscan._tcp.local".into()));
        assert_eq!(r[1].name, "h.local");
        assert_eq!(r[1].fact, Fact::Address(IpAddr::from([10, 0, 0, 7])));
        // A name that points at itself for ever, and every cut-off version of a good message.
        assert!(name(&[0xC0, 0x00], 0).is_none());
        for n in 0..m.len() {
            let _ = read(&m[..n]);
        }
    }
}
