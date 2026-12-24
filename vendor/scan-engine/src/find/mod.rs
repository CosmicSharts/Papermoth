//! Finding scanners: on the network, at an address that was typed in, and on a cable.

#[cfg(target_os = "macos")]
mod bonjour;
pub(crate) mod mdns;

use crate::net::http::Site;
use crate::net::{escl, introduce};
use crate::{Cancel, Trouble};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A scanner that was found. Plain data: keep it (it can be saved with serde) and it can be used
/// again next time without searching.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Scanner {
    /// Stays the same when the scanner gets a new address.
    pub id: String,
    /// The name people know it by, such as "Canon G3020 series".
    pub name: String,
    /// Where it stands, if its owner has told it. Often empty.
    pub place: String,
    pub link: Link,
}

/// How a scanner is reached.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Link {
    Network {
        /// The scanner's own name on the network, or the address that was typed in.
        host: String,
        /// The last address known to work.
        address: Option<IpAddr>,
        port: u16,
        /// Over an encrypted connection.
        secure: bool,
        /// Where its scanning pages start, usually `eSCL`.
        path: String,
    },
    /// Through the computer's own scanner support. `key` is the system's name for it.
    Cable { key: String },
}

/// What [`find`] reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// A scanner has appeared, or something about it has changed. The same `id` replaces the old one.
    Here(Scanner),
    /// The scanner with this `id` has gone.
    Gone(String),
    /// The first look round is over. If nothing has been found by now, there is probably nothing there.
    /// The search goes on.
    Looked,
    /// The search cannot work.
    Trouble(Trouble),
}

/// Keeps looking until it is dropped.
pub struct Finder {
    stop: Cancel,
}
impl Drop for Finder {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// Look for scanners, on the network and on cables. Returns at once and calls `on` from another thread,
/// whenever something changes.
///
/// On a Mac, scanners on a cable are only found while the program's main thread runs its event loop, as
/// it does in every program with a window.
pub fn find(on: impl FnMut(Found) + Send + 'static) -> Finder {
    let stop = Cancel::new();
    // Both roads report through one door. The first look round is over when both have looked.
    let door = Arc::new(Mutex::new((on, 2, Twins::default())));
    type Road = fn(&Cancel, &mut dyn FnMut(Found));
    let roads: [(&str, Road); 2] = [("find scanners", look), ("find scanners on cables", crate::cable::look)];
    for (name, road) in roads {
        let (stop, door) = (stop.clone(), door.clone());
        let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
            let mut looked = false;
            let mut tell = |f: Found| {
                let Ok(mut d) = door.lock() else { return };
                if f == Found::Looked {
                    if std::mem::replace(&mut looked, true) {
                        return;
                    }
                    d.1 -= 1;
                    if d.1 > 0 {
                        return;
                    }
                }
                if !stop.is_cancelled() {
                    let (on, _, twins) = &mut *d;
                    twins.pass(f, on);
                }
            };
            road(&stop, &mut tell);
            // A road that is closed has been looked at too.
            tell(Found::Looked);
        });
    }
    Finder { stop }
}

/// The same scanner is often there twice: on the network, and through the support of the system, which on Windows
/// lists network scanners too. Then only the network one is told, because it works without a driver.
#[derive(Default)]
struct Twins {
    network: Vec<Scanner>,
    /// And whether each has been told.
    cable: Vec<(Scanner, bool)>,
}

impl Twins {
    fn pass(&mut self, f: Found, on: &mut dyn FnMut(Found)) {
        match f {
            Found::Here(s) if matches!(s.link, Link::Cable { .. }) => {
                let told = self.cable.iter().position(|c| c.0.id == s.id).is_some_and(|i| self.cable.remove(i).1);
                if told {
                    on(Found::Here(s.clone()));
                }
                self.cable.push((s, told));
            }
            Found::Here(s) => {
                self.network.retain(|n| n.id != s.id);
                self.network.push(s.clone());
                on(Found::Here(s));
            }
            Found::Gone(id) => {
                self.network.retain(|n| n.id != id);
                let hidden = self.cable.iter().position(|c| c.0.id == id).is_some_and(|i| !self.cable.remove(i).1);
                if !hidden {
                    on(Found::Gone(id));
                }
            }
            other => return on(other),
        }
        for (s, told) in &mut self.cable {
            let twin = self.network.iter().any(|n| same(s, n));
            if twin == *told {
                *told = !twin;
                on(if twin { Found::Gone(s.id.clone()) } else { Found::Here(s.clone()) });
            }
        }
    }
}

/// Both names have the same long number in them, such as "G3020 series _9B1154000000" and "c9B115400000.local".
fn same(cable: &Scanner, network: &Scanner) -> bool {
    let Link::Network { host, .. } = &network.link else { return false };
    let tidy = |s: &str| s.bytes().filter(u8::is_ascii_alphanumeric).map(|b| b.to_ascii_uppercase()).collect::<Vec<u8>>();
    let (host, name) = (tidy(host.split('.').next().unwrap_or("")), tidy(&cable.name));
    host.windows(8).any(|w| w.iter().filter(|b| b.is_ascii_digit()).count() > 3 && name.windows(8).any(|n| n == w))
}

/// Look on the network until told to stop.
fn look(stop: &Cancel, on: &mut dyn FnMut(Found)) {
    #[cfg(target_os = "macos")]
    if std::env::var_os("PLATEN_MDNS").is_none() {
        // The Mac's own service knows the answer already, and asks the person for leave when it must.
        let mut told = false;
        while !stop.is_cancelled() {
            match bonjour::look(stop, on) {
                Err(Trouble::NotAllowed) => {
                    if !std::mem::replace(&mut told, true) {
                        on(Found::Trouble(Trouble::NotAllowed));
                        on(Found::Looked);
                    }
                    // They may change their mind in the settings. Then the scanner is there by itself.
                    for _ in 0..20 {
                        if stop.is_cancelled() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                Err(_) => return mdns::look(stop, on),
                Ok(()) => return,
            }
        }
        return;
    }
    mdns::look(stop, on);
}

/// Where the scanner with this identity is now.
pub(crate) fn locate(id: &str, cancel: &Cancel) -> Option<Site> {
    let (tx, rx) = channel();
    let finder = Finder { stop: Cancel::new() };
    let stop = finder.stop.clone();
    std::thread::spawn(move || {
        look(&stop, &mut |f| {
            if let Found::Here(s) = f {
                let _ = tx.send(s);
            }
        })
    });
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end && !cancel.is_cancelled() {
        match rx.recv_timeout(Duration::from_millis(60)) {
            Ok(Scanner { id: i, link: Link::Network { host, address, port, secure, .. }, .. }) if i == id => {
                return Some(Site { host, address, port, secure });
            }
            Err(RecvTimeoutError::Disconnected) => return None,
            _ => {}
        }
    }
    None
}

/// The two ways a scanner makes itself known.
const PLAIN: &str = "_uscan._tcp";
const SECURE: &str = "_uscans._tcp";

/// One announcement: the same scanner often makes several, plain and encrypted, by cable and by Wi-Fi.
#[derive(Clone, Debug, Default, PartialEq)]
struct Notice {
    /// What tells announcements apart.
    key: (String, bool, u32),
    host: String,
    port: u16,
    address: Option<IpAddr>,
    notes: Vec<(String, String)>,
}

impl Notice {
    fn note(&self, k: &str) -> &str {
        self.notes.iter().find(|n| n.0.eq_ignore_ascii_case(k)).map_or("", |n| n.1.trim())
    }
    fn id(&self) -> String {
        let u = escl::tidy_id(self.note("UUID"));
        if u.is_empty() { format!("name:{}", self.key.0.to_lowercase()) } else { u }
    }
    fn scanner(&self) -> Scanner {
        let path = self.note("rs").trim_matches('/');
        Scanner {
            id: self.id(),
            name: tidy_name(&self.key.0),
            place: self.note("note").into(),
            link: Link::Network {
                host: self.host.trim_end_matches('.').into(),
                address: self.address,
                port: self.port,
                secure: self.key.1,
                path: if path.is_empty() { "eSCL".into() } else { path.into() },
            },
        }
    }
}

/// Leave out the serial number some makers put behind the name: "HP OfficeJet 8020 [A1B2C3]".
fn tidy_name(s: &str) -> String {
    let t = s.trim();
    if let Some(at) = t.rfind([' ', '\u{a0}'])
        && let Some(x) = t[at..].trim().strip_prefix(['[', '(']).and_then(|x| x.strip_suffix([']', ')']))
        && x.len() >= 6
        && x.chars().all(|c| c.is_ascii_hexdigit())
    {
        return t[..at].trim().into();
    }
    t.into()
}

/// Everything that has been announced, and what the caller has been told about it.
#[derive(Default)]
struct Crowd {
    notices: Vec<Notice>,
    told: Vec<Scanner>,
}

impl Crowd {
    fn put(&mut self, n: Notice, on: &mut dyn FnMut(Found)) {
        match self.notices.iter_mut().find(|o| o.key == n.key) {
            Some(o) if *o == n => return,
            Some(o) => *o = n,
            None => self.notices.push(n),
        }
        self.tell(on);
    }
    fn remove(&mut self, gone: impl Fn(&Notice) -> bool, on: &mut dyn FnMut(Found)) {
        let before = self.notices.len();
        self.notices.retain(|n| !gone(n));
        if self.notices.len() != before {
            self.tell(on);
        }
    }
    fn tell(&mut self, on: &mut dyn FnMut(Found)) {
        let mut now: Vec<Scanner> = vec![];
        // The plain way comes first: small scanners need seconds to greet in the encrypted one.
        for secure in [false, true] {
            for n in self.notices.iter().filter(|n| n.key.1 == secure && n.port > 0 && !n.host.is_empty()) {
                let s = n.scanner();
                match now.iter_mut().find(|o| o.id == s.id) {
                    None => now.push(s),
                    // The same scanner by another road: keep the one with an address.
                    Some(o) => {
                        if let (Link::Network { address: None, .. }, Link::Network { address: Some(_), secure: s2, .. }) = (&o.link, &s.link)
                            && *s2 == secure
                        {
                            *o = s;
                        }
                    }
                }
            }
        }
        for o in &self.told {
            if !now.iter().any(|n| n.id == o.id) {
                on(Found::Gone(o.id.clone()));
            }
        }
        for n in &now {
            if !self.told.contains(n) {
                on(Found::Here(n.clone()));
            }
        }
        self.told = now;
    }
}

/// Read the notes that come with an announcement: `key=value`, each with its length in front.
fn notes(mut b: &[u8]) -> Vec<(String, String)> {
    let mut v = vec![];
    while let Some((&n, rest)) = b.split_first() {
        let n = (n as usize).min(rest.len());
        let s = String::from_utf8_lossy(&rest[..n]);
        if let Some((k, x)) = s.split_once('=') {
            v.push((k.trim().to_string(), x.to_string()));
        }
        b = &rest[n..];
    }
    v
}

/// Find the scanner at an address that somebody typed in, such as `192.168.1.20` or `printer.local:8080`.
pub fn at_address(typed: &str, cancel: &Cancel) -> Result<Scanner, Trouble> {
    let (tries, path) = places(typed).ok_or(Trouble::OutOfReach)?;
    let (tx, rx) = channel();
    let all = tries.len();
    for (i, site) in tries.into_iter().enumerate() {
        let (tx, path, cancel) = (tx.clone(), path.clone(), cancel.clone());
        std::thread::spawn(move || {
            let _ = tx.send((i, introduce(site, &path, &cancel)));
        });
    }
    drop(tx);
    let mut done: Vec<Option<Result<(Site, escl::Caps), Trouble>>> = (0..all).map(|_| None).collect();
    loop {
        // Take the best one as soon as nothing better can come.
        for d in &mut done {
            match d {
                None => break,
                Some(Ok(_)) => {
                    let Some(Ok((site, caps))) = d.take() else { unreachable!() };
                    let host = site.host.trim_end_matches('.').to_string();
                    return Ok(Scanner {
                        id: if caps.id.is_empty() { format!("at:{host}:{}", site.port) } else { caps.id },
                        name: if caps.name.is_empty() { format!("Scanner at {host}") } else { caps.name },
                        place: String::new(),
                        link: Link::Network { address: host.parse().ok(), host, port: site.port, secure: site.secure, path },
                    });
                }
                Some(Err(_)) => {}
            }
        }
        cancel.check()?;
        match rx.recv_timeout(Duration::from_millis(60)) {
            Ok((i, r)) => done[i] = Some(r),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    // The most telling answer wins.
    let e: Vec<Trouble> = done.into_iter().flatten().filter_map(|d| d.err()).collect();
    let rank = |t: &Trouble| match t {
        Trouble::OutOfReach => 0,
        Trouble::Dropped | Trouble::Asleep => 1,
        Trouble::Strange(_) | Trouble::NotAScanner => 2,
        _ => 3,
    };
    Err(e.into_iter().max_by_key(rank).unwrap_or(Trouble::OutOfReach))
}

/// The places to try for what was typed, best first, and the path.
fn places(typed: &str) -> Option<(Vec<Site>, String)> {
    let t = typed.trim();
    let (scheme, rest) = match t.split_once("://") {
        Some((s, r)) => (Some(s.eq_ignore_ascii_case("https")), r),
        None => (None, t),
    };
    let (place, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    // People paste the address of the scanner's own web page.
    let path = path.find("eSCL").map_or("eSCL", |i| &path[..i + 4]);
    let (host, port) = if let Some(r) = place.strip_prefix('[') {
        let (h, p) = r.split_once(']')?;
        (h, p.strip_prefix(':').and_then(|p| p.parse().ok()))
    } else if place.matches(':').count() == 1 {
        let (h, p) = place.split_once(':')?;
        (h, Some(p.trim().parse().ok()?))
    } else {
        (place, None)
    };
    let host = host.trim();
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    let address = host.parse().ok();
    let site = |port, secure| Site { host: host.into(), address, port, secure };
    let v = match (scheme, port) {
        (Some(s), p) => vec![site(p.unwrap_or(if s { 443 } else { 80 }), s)],
        (None, Some(443)) => vec![site(443, true)],
        (None, Some(p)) => vec![site(p, false), site(p, true)],
        (None, None) => vec![site(80, false), site(8080, false), site(443, true)],
    };
    Some((v, path.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scanner_that_is_there_twice_is_told_once() {
        let net = Scanner {
            id: "n".into(),
            name: "Canon G3020 series".into(),
            place: "".into(),
            link: Link::Network { host: "c9B115400000.local".into(), address: None, port: 80, secure: false, path: "eSCL".into() },
        };
        let cable = |id: &str, name: &str| Scanner { id: id.into(), name: name.into(), place: "".into(), link: Link::Cable { key: id.into() } };
        let (twin, other) = (cable("t", "G3020 series _9B1154000000"), cable("o", "Canon LiDE 300"));
        let mut told = vec![];
        let mut t = Twins::default();
        for f in [Found::Here(twin.clone()), Found::Here(other.clone()), Found::Here(net.clone()), Found::Here(twin.clone()), Found::Gone("n".into()), Found::Gone("t".into())] {
            t.pass(f, &mut |f| told.push(f));
        }
        let want = [
            Found::Here(twin.clone()),
            Found::Here(other),
            Found::Here(net),
            Found::Gone("t".into()),
            Found::Gone("n".into()),
            Found::Here(twin),
            Found::Gone("t".into()),
        ];
        assert_eq!(told, want);
    }

    fn notice(name: &str, secure: bool, road: u32, uuid: &str) -> Notice {
        Notice {
            key: (name.into(), secure, road),
            host: "scanner.local.".into(),
            port: if secure { 443 } else { 80 },
            address: Some(IpAddr::from([192, 168, 1, 9])),
            notes: vec![("UUID".into(), uuid.into()), ("rs".into(), "/eSCL".into())],
        }
    }

    #[test]
    fn one_scanner_is_told_once() {
        let mut c = Crowd::default();
        let mut log = vec![];
        c.put(notice("A Scanner", true, 1, "X1"), &mut |f| log.push(f));
        c.put(notice("A Scanner", false, 1, "X1"), &mut |f| log.push(f));
        c.put(notice("A Scanner", false, 2, "X1"), &mut |f| log.push(f));
        c.put(notice("Another [A1B2C3]", false, 1, ""), &mut |f| log.push(f));
        c.remove(|n| n.key.0 == "A Scanner", &mut |f| log.push(f));
        let short: Vec<String> = log
            .iter()
            .map(|f| match f {
                Found::Here(Scanner { id, name, link: Link::Network { secure, path, .. }, .. }) => format!("{id} {name} {secure} {path}"),
                f => format!("{f:?}"),
            })
            .collect();
        assert_eq!(short, ["x1 A Scanner true eSCL", "x1 A Scanner false eSCL", "name:another [a1b2c3] Another false eSCL", "Gone(\"x1\")"]);
    }

    #[test]
    fn typed_addresses() {
        let p = |t: &str| {
            places(t).map(|(v, path)| {
                let v: Vec<String> = v.iter().map(|s| format!("{}:{}{}", s.host, s.port, if s.secure { "s" } else { "" })).collect();
                format!("{} {path}", v.join(" "))
            })
        };
        assert_eq!(p(" 192.168.1.20 ").unwrap(), "192.168.1.20:80 192.168.1.20:8080 192.168.1.20:443s eSCL");
        assert_eq!(p("printer.local:8080").unwrap(), "printer.local:8080 printer.local:8080s eSCL");
        assert_eq!(p("https://10.0.0.5/index.html?x").unwrap(), "10.0.0.5:443s eSCL");
        assert_eq!(p("http://10.0.0.5:9095/scan/eSCL/ScannerStatus").unwrap(), "10.0.0.5:9095 scan/eSCL");
        assert_eq!(p("[fe80::1]:80").unwrap(), "fe80::1:80 fe80::1:80s eSCL");
        assert_eq!(p("my printer"), None);
        assert_eq!(p(""), None);
    }

    #[test]
    fn names() {
        assert_eq!(tidy_name("HP OfficeJet 8020 [A1B2C3]"), "HP OfficeJet 8020");
        assert_eq!(tidy_name("Brother MFC (upstairs)"), "Brother MFC (upstairs)");
        assert_eq!(tidy_name("Canon G3020 series"), "Canon G3020 series");
    }
}
