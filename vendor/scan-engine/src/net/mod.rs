//! Talking to scanners over the network.

pub(crate) mod escl;
pub(crate) mod http;
pub(crate) mod tls;
pub(crate) mod xml;

use crate::scan::{Abilities, Event, Settings, State};
use crate::{Cancel, Link, Scanner, Trouble};
use escl::{Caps, Escl};
use http::Site;
use std::sync::Mutex;

/// What is known about the scanners met since the program started: how they were reached, where they
/// really are, and what they can do. Asking again takes some of them a second.
struct Known {
    id: String,
    link: Link,
    site: Site,
    caps: Caps,
}
static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

fn known<T>(id: &str, f: impl FnOnce(&Known) -> T) -> Option<T> {
    KNOWN.lock().ok()?.iter().find(|k| k.id == id).map(f)
}

fn open(scanner: &Scanner, cancel: &Cancel) -> Result<Escl, Trouble> {
    let Link::Network { host, address, port, secure, path } = &scanner.link else { return Err(Trouble::OutOfReach) };
    let site = Site { host: host.clone(), address: *address, port: *port, secure: *secure };
    // It may have moved since it was found. News from the caller counts more.
    let moved = known(&scanner.id, |k| (k.link == scanner.link).then(|| k.site.clone())).flatten();
    let mut e = Escl::new(moved.unwrap_or(site), path, cancel);
    let id = scanner.id.clone();
    e.again = Some(Box::new(move |c| crate::find::locate(&id, c)));
    Ok(e)
}

fn caps(e: &mut Escl, scanner: &Scanner) -> Result<Caps, Trouble> {
    let c = match e.caps() {
        Err(Trouble::OutOfReach) if e.look_again() => e.caps()?,
        c => c?,
    };
    if let Ok(mut k) = KNOWN.lock() {
        k.retain(|k| k.id != scanner.id);
        k.push(Known { id: scanner.id.clone(), link: scanner.link.clone(), site: e.site().clone(), caps: c.clone() });
    }
    Ok(c)
}

pub(crate) fn abilities(scanner: &Scanner, cancel: &Cancel) -> Result<Abilities, Trouble> {
    Ok(caps(&mut open(scanner, cancel)?, scanner)?.abilities())
}

pub(crate) fn state(scanner: &Scanner, cancel: &Cancel) -> Result<State, Trouble> {
    let mut e = open(scanner, cancel)?;
    let s = match e.status() {
        Err(Trouble::OutOfReach) if e.look_again() => e.status()?,
        s => s?,
    };
    Ok(s.state())
}

pub(crate) fn scan(scanner: &Scanner, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    let mut e = open(scanner, cancel)?;
    let now = e.ready(on)?;
    let c = match known(&scanner.id, |k| k.caps.clone()) {
        Some(c) => c,
        None => caps(&mut e, scanner)?,
    };
    e.scan(&c, &now, settings, on)
}

/// Ask whoever answers there who it is.
pub(crate) fn introduce(site: Site, path: &str, cancel: &Cancel) -> Result<(Site, Caps), Trouble> {
    let mut e = Escl::new(site, path, cancel);
    let c = e.caps()?;
    Ok((e.site().clone(), c))
}
