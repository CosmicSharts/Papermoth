//! A pretend scanner that stays there, to try programs against:
//! `serve [glass|feeder|both] [seconds] [jam|lid|busy|slow|empty|secure]`.
//! On a Mac it is also announced, on this computer only: nothing goes out to the network.

use pretend_scanner::{Build, Habits, Pages, Pretend, certificate};
use samples::scene::{Item, Lid, Scan};
use samples::pages;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    let mut args = std::env::args().skip(1);
    let build = match args.next().as_deref() {
        Some("feeder") => Build::GlassAndFeeder,
        Some("both") => Build::BothSides,
        _ => Build::GlassOnly,
    };
    let seconds = args.next().and_then(|s| s.parse().ok()).unwrap_or(60);
    let mut habits = Habits { build, ..Default::default() };
    let mut sheets = 3;
    match args.next().as_deref() {
        Some("jam") => habits.jam_after = Some(1),
        Some("lid") => habits.lid_open = true,
        Some("busy") => habits.busy = Duration::from_secs(600),
        Some("slow") => habits.speed = Some(300_000),
        Some("empty") => sheets = 0,
        Some("secure") => habits.secure = Some(certificate(&std::env::temp_dir()).expect("the program openssl")),
        _ => {}
    }
    let ready: Vec<Vec<u8>> = (1..=3)
        .map(|n| {
            let s = pages::letter(n, 300.);
            let scan = Scan { lid: Lid::White, seed: n, specks: 50, ..Default::default() };
            scan.of(&[Item { sheet: &s, x: 106., y: 147., tilt: 0.7 }]).to_jpeg(85)
        })
        .collect();
    let pages: Pages = Arc::new(move |o| ready[o.page as usize % ready.len()].clone());
    let p = Pretend::start(habits, sheets, pages).unwrap();
    println!("{}", p.address());
    if let Some(port) = p.secure_port {
        println!("https://127.0.0.1:{port}");
    }
    #[cfg(target_os = "macos")]
    let _known = here::announce("Pretend Scanner", p.address().rsplit(':').next().unwrap().parse().unwrap());
    std::thread::sleep(Duration::from_secs(seconds));
    for l in p.log() {
        println!("{l}");
    }
}

#[cfg(target_os = "macos")]
mod here {
    use std::ffi::{CString, c_char, c_void};

    /// Only programs on this computer hear of it.
    const ONLY_HERE: u32 = u32::MAX;
    type Told = extern "C" fn(*mut c_void, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
    unsafe extern "C" {
        #[allow(clippy::too_many_arguments)]
        fn DNSServiceRegister(r: *mut *mut c_void, flags: u32, road: u32, name: *const c_char, kind: *const c_char, domain: *const c_char, host: *const c_char, port: u16, len: u16, notes: *const c_void, f: Option<Told>, x: *mut c_void) -> i32;
        fn DNSServiceRefDeallocate(r: *mut c_void);
    }
    pub struct Known(*mut c_void);
    impl Drop for Known {
        fn drop(&mut self) {
            // SAFETY: made below, ended once.
            unsafe { DNSServiceRefDeallocate(self.0) }
        }
    }
    pub fn announce(name: &str, port: u16) -> Option<Known> {
        let mut notes = vec![];
        for n in [
            "txtvers=1",
            &format!("ty={name}"),
            "pdl=application/pdf,image/jpeg",
            "cs=color,grayscale,binary",
            "is=platen,adf",
            "duplex=T",
            "rs=eSCL",
            "vers=2.63",
            "UUID=00000000-0000-1000-8000-00000000c0de",
        ] {
            notes.push(n.len() as u8);
            notes.extend(n.as_bytes());
        }
        let (name, kind, host) = (CString::new(name).unwrap(), c"_uscan._tcp", c"localhost.");
        let mut r = std::ptr::null_mut();
        // SAFETY: the texts live until the call is over; no callback.
        let e = unsafe { DNSServiceRegister(&mut r, 0, ONLY_HERE, name.as_ptr(), kind.as_ptr(), std::ptr::null(), host.as_ptr(), port.to_be(), notes.len() as u16, notes.as_ptr().cast(), None, std::ptr::null_mut()) };
        println!("announced here: {e}");
        (e == 0).then_some(Known(r))
    }
}
