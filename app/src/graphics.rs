//! Which graphics unit draws the window, and what happens when none answers.
//!
//! Left alone, the window library starts every graphics driver of the computer and then takes the strongest
//! card. One bad driver ends the program before anything is on the screen (on Windows, Intel's for Vulkan has
//! been seen to do that), and a large card wakes up for a page of text. So on Windows one way is tried at a
//! time, and everywhere the unit that saves power is taken.
//!
//! The library also prepares a check of indirect drawing for every program. The window draws nothing that way, and
//! on Windows the check takes half of the start (measured there by the Photo Library, 24 December 2026).
//!
//! `WGPU_BACKEND`, `WGPU_POWER_PREF` and `WGPU_VALIDATION_INDIRECT_CALL` come before all this.

use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
use eframe::wgpu::{Adapter, Backends, DeviceType, InstanceFlags, PowerPreference, Surface};

/// What comes after the first try. On Windows that was DirectX with a real graphics unit; at the very end
/// DirectX draws without one. Elsewhere it was everything but OpenGL alone.
const NEXT: &[&str] = if cfg!(windows) {
    &["vulkan,gl", "dx12"]
} else if cfg!(target_os = "macos") {
    &[]
} else {
    &["gl"]
};

fn given(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

pub fn choice() -> WgpuConfiguration {
    let mut c = WgpuConfiguration::default();
    let first = given("WGPU_BACKEND").is_none();
    if let WgpuSetup::CreateNew(s) = &mut c.wgpu_setup {
        if cfg!(windows) && first {
            s.instance_descriptor.backends = Backends::DX12;
        }
        if given("WGPU_VALIDATION_INDIRECT_CALL").is_none() {
            s.instance_descriptor.flags.remove(InstanceFlags::VALIDATION_INDIRECT_CALL);
        }
        if given("WGPU_POWER_PREF").is_none() {
            s.power_preference = PowerPreference::LowPower;
            if cfg!(windows) {
                // Windows names the unit of the main screen first.
                s.native_adapter_selector = Some(std::sync::Arc::new(move |all: &[Adapter], on: Option<&Surface<'_>>| {
                    let fits = |a: &&Adapter| on.is_none_or(|s| a.is_surface_supported(s));
                    let real = all.iter().filter(fits).find(|a| a.get_info().device_type != DeviceType::Cpu);
                    real.or_else(|| all.iter().find(fits).filter(|_| !first)).cloned().ok_or_else(|| "no graphics unit answers this way".into())
                }));
            }
        }
    }
    c
}

/// The way after this one. Nothing for a way that somebody chose.
fn next(now: Option<&str>) -> Option<&'static str> {
    match now {
        None => NEXT.first().copied(),
        Some(w) => NEXT.iter().skip_while(|n| **n != w).nth(1).copied(),
    }
}

/// The window did not open. Start this program once more with the next way; the caller then has to end. False
/// when all have been tried.
pub fn again() -> bool {
    let Some(way) = next(given("WGPU_BACKEND").as_deref()) else { return false };
    std::env::current_exe().is_ok_and(|me| std::process::Command::new(me).args(std::env::args_os().skip(1)).env("WGPU_BACKEND", way).spawn().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_comes_once() {
        let (mut now, mut seen) = (None, vec![]);
        while let Some(w) = next(now) {
            assert!(!seen.contains(&w) && Backends::from_comma_list(w) != Backends::empty(), "{w} after {seen:?}");
            seen.push(w);
            now = Some(w);
        }
        assert_eq!(seen, NEXT);
        assert_eq!(next(Some("chosen by somebody")), None);
    }
}
