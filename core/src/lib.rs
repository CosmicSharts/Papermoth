//! The Papermoth document engine.

#[macro_use]
pub mod obj;
pub mod optimize;
pub mod access;
pub mod annots;
pub mod blocks;
pub mod cert;
pub mod compare;
pub mod content;
pub mod create;
pub mod crypt;
pub mod der;
pub mod detect;
pub mod doc;
pub mod draw;
pub mod edit;
pub mod export;
pub mod flow;
pub mod fonts;
pub mod forms;
pub mod images;
pub mod impose;
pub mod info;
pub mod layout;
pub mod marks;
pub mod outline;
pub mod pages;
pub mod par;
pub mod raster;
pub mod redact;
pub mod render;
pub mod running;
pub mod script;
pub mod script_calc;
pub mod search;
pub mod share;
pub mod sign;
pub mod text;
pub mod unseen;
pub mod versions;
pub mod write;
pub mod zipped;

pub use doc::{Doc, OpenError, Res};
pub use hayro_syntax::PdfData;
pub use kurbo;
pub use obj::{Dict, Id, Name, Obj, Stream, name, nums, text};
pub use write::{Importer, SaveOptions, Security};

/// Seconds since 1970, in UTC.
pub fn unix_time() -> i64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Minutes that local time is ahead of UTC. Set by the program at start.
pub static ZONE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Find out how far local time is ahead of UTC, for the dates shown and written from now on.
pub fn set_zone() {
    ZONE.store(zone(unix_time()), std::sync::atomic::Ordering::Relaxed);
}
#[cfg(unix)]
fn zone(t: i64) -> i32 {
    // SAFETY: both values live through the call, and all zeros are a valid `tm`.
    unsafe {
        let mut d: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&(t as libc::time_t), &mut d).is_null() { 0 } else { (d.tm_gmtoff / 60) as i32 }
    }
}
#[cfg(windows)]
fn zone(_: i64) -> i32 {
    // SAFETY: the value lives through the call, and all zeros are a valid one.
    unsafe {
        let mut z: windows_sys::Win32::System::Time::TIME_ZONE_INFORMATION = std::mem::zeroed();
        // 1: standard time, 2: daylight saving time.
        -(match windows_sys::Win32::System::Time::GetTimeZoneInformation(&mut z) {
            1 => z.Bias + z.StandardBias,
            2 => z.Bias + z.DaylightBias,
            _ => z.Bias,
        })
    }
}
#[cfg(target_arch = "wasm32")]
fn zone(_: i64) -> i32 {
    -(js_sys::Date::new_0().get_timezone_offset() as i32)
}

/// The time now, as PDF files write it.
pub fn now() -> String {
    pdf_date(unix_time())
}

/// A moment in the way PDF files write it: `D:20261224091500+04'00'`.
pub fn pdf_date(unix: i64) -> String {
    let z = ZONE.load(std::sync::atomic::Ordering::Relaxed);
    let (y, mo, d, h, mi, s) = civil(unix + z as i64 * 60);
    let sign = if z < 0 { '-' } else { '+' };
    let a = z.abs();
    format!("D:{y:04}{mo:02}{d:02}{h:02}{mi:02}{s:02}{sign}{:02}'{:02}'", a / 60, a % 60)
}

/// Year, month, day, hour, minute, second.
pub fn civil(unix: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = unix.div_euclid(86400);
    let t = unix.rem_euclid(86400) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d, t / 3600, t / 60 % 60, t % 60)
}

/// Read a date as PDF files write it, into seconds since 1970.
pub fn read_date(s: &str) -> Option<i64> {
    let s = s.trim().trim_start_matches("D:");
    let b = s.as_bytes();
    let n = |a: usize, l: usize, or: i64| -> i64 {
        s.get(a..a + l).and_then(|t| t.parse().ok()).unwrap_or(or)
    };
    let y = n(0, 4, -1);
    if y < 0 {
        return None;
    }
    let (m, d) = (n(4, 2, 1).clamp(1, 12), n(6, 2, 1).clamp(1, 31));
    let t = n(8, 2, 0) * 3600 + n(10, 2, 0) * 60 + n(12, 2, 0);
    let zone = match b.get(14) {
        Some(c @ (b'+' | b'-')) => {
            let v = n(15, 2, 0) * 3600 + n(18, 2, 0) * 60;
            if *c == b'-' { -v } else { v }
        }
        _ => 0,
    };
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy.rem_euclid(400);
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * mm + 2) / 5 + d - 1;
    Some((era * 146_097 + doe - 719_468) * 86400 + t - zone)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::civil(1_798_068_900), (2026, 12, 23, 23, 35, 0));
        assert_eq!(super::read_date("D:20261223233500Z"), Some(1_798_068_900));
        assert_eq!(super::read_date("D:20261224033500+04'00'"), Some(1_798_068_900));
        assert_eq!(super::read_date(&super::pdf_date(951_827_696)), Some(951_827_696));
    }
    /// A date written with the clock of this computer means the same moment when it is read.
    #[test]
    fn local_time() {
        super::set_zone();
        let t = super::unix_time();
        assert_eq!(super::read_date(&super::pdf_date(t)), Some(t));
    }
}
