//! Starting the program on a computer (the browser has its own way, in `web.rs`).

use crate::app::App;
use crate::graphics;
use crate::platform::{self, Picked};
use crate::prefs::Prefs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Whether the window stood once. If not, another graphics driver may do better.
static OPENED: AtomicBool = AtomicBool::new(false);
/// The window is going. Files handed over from now on are for the next start.
pub static CLOSING: AtomicBool = AtomicBool::new(false);

pub fn main() -> eframe::Result {
    let _ = crate::app::BEGAN.set(web_time::Instant::now());
    let mut files: Vec<PathBuf> = vec![];
    let mut new_window = false;
    for a in std::env::args_os().skip(1) {
        match a.to_str() {
            Some("--new-window") => new_window = true,
            #[cfg(windows)]
            Some("--register") => {
                let _ = platform::windows::register();
                return Ok(());
            }
            #[cfg(windows)]
            Some("--unregister") => {
                platform::windows::unregister();
                return Ok(());
            }
            // The system may pass things of its own.
            Some(s) if s.starts_with('-') => {}
            _ => files.push(std::path::absolute(&a).unwrap_or_else(|_| a.into())),
        }
    }
    let home = platform::home();
    let _ = std::fs::create_dir_all(&home);
    // A second start hands its files to the window that is open already.
    let lock = std::fs::File::create(home.join("running")).ok();
    let first = lock.as_ref().is_some_and(|l| l.try_lock().is_ok());
    if !first && !new_window {
        hand_over(&home, &files);
        return Ok(());
    }

    let inbox = home.join("Inbox");
    let prefs = Prefs::load();
    let mut v = egui::ViewportBuilder::default()
        .with_title("Papermoth")
        .with_app_id("papermoth")
        .with_min_inner_size([560., 380.])
        .with_drag_and_drop(true);
    match prefs.window {
        Some([x, y, w, h]) if w > 100. && h > 100. => {
            v = v.with_inner_size([w, h]).with_clamp_size_to_monitor_size(true).with_maximized(prefs.maximized);
            if first && !(x == 0. && y == 0.) {
                v = v.with_position([x, y]);
            }
        }
        _ => v = v.with_inner_size([1280., 900.]).with_clamp_size_to_monitor_size(true),
    }
    if std::env::var_os("PAPERMOTH_HIDDEN").is_some() {
        v = v.with_visible(false).with_active(false);
    }
    if !cfg!(target_os = "macos") {
        v = v.with_icon(egui::IconData { rgba: crate::icons::app_icon(256), width: 256, height: 256 });
    }
    let o = eframe::NativeOptions { viewport: v, renderer: eframe::Renderer::Wgpu, wgpu_options: graphics::choice(), persist_window: false, ..Default::default() };
    let make: eframe::AppCreator<'static> = Box::new(move |cc| {
        OPENED.store(true, Relaxed);
        let mut app = App::new(&cc.egui_ctx);
        app.first = first;
        if first {
            app.recover();
            watch(&app, home.clone());
        }
        if files.is_empty() && first && app.s.prefs.reopen {
            files = app.s.prefs.open_files.clone();
            files.retain(|f| f.is_file());
        }
        app.open_all(files.into_iter().map(Picked::file).collect());
        #[cfg(target_os = "macos")]
        crate::mac::ready(&mut app);
        report(&app);
        Ok(Box::new(app))
    });
    let r = start(o, make);
    CLOSING.store(true, Relaxed);
    // Given back first, so that a second try is the first window.
    drop(lock);
    // Somebody opened a file while this window was closing, and it was handed over here.
    if r.is_ok() && first && waiting(&inbox) {
        let _ = std::env::current_exe().map(|me| std::process::Command::new(me).spawn());
    }
    if let Err(e) = &r
        && !OPENED.load(Relaxed)
    {
        if graphics::again() {
            return Ok(());
        }
        // Better than nothing happening at all.
        if std::env::var_os("PAPERMOTH_HIDDEN").is_none() {
            let text = format!("Papermoth could not open its window. The graphics driver of this computer did not answer. A newer one usually helps.\n\n({e})");
            let _ = rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Papermoth").set_description(text).show();
        }
    }
    r
}

#[cfg(not(target_os = "macos"))]
fn start(o: eframe::NativeOptions, make: eframe::AppCreator<'static>) -> eframe::Result {
    // A bad driver can also make the drawing library give up in the middle, before the window is there.
    let run = std::panic::AssertUnwindSafe(|| eframe::run_native("Papermoth", o, make));
    std::panic::catch_unwind(run).unwrap_or_else(|e| {
        if OPENED.load(Relaxed) {
            std::panic::resume_unwind(e);
        }
        Err(eframe::Error::AppCreation("the drawing library stopped".into()))
    })
}
#[cfg(target_os = "macos")]
fn start(o: eframe::NativeOptions, make: eframe::AppCreator<'static>) -> eframe::Result {
    crate::mac::start(o, make)
}

/// Leave a note for the window that is open already.
fn hand_over(home: &Path, files: &[PathBuf]) {
    // This program was just started by hand, so it may pass on the right to come to the front.
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY);
    }
    let dir = home.join("Inbox");
    let _ = std::fs::create_dir_all(&dir);
    let list: Vec<String> = files.iter().filter_map(|f| f.to_str().map(String::from)).collect();
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!("{n}.part"));
    if std::fs::write(&tmp, serde_json::to_vec(&list).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join(format!("{n}.json")));
    }
}

fn waiting(inbox: &Path) -> bool {
    std::fs::read_dir(inbox).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|e| e == "json"))
}

/// Look for such notes now and then.
fn watch(app: &App, home: PathBuf) {
    let dir = home.join("Inbox");
    let _ = std::fs::create_dir_all(&dir);
    // What lies here from long ago nobody waits for any more. A note from a moment ago is of a program that
    // was started together with this one, as when several files are opened at once.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let when: u128 = f.path().file_stem().and_then(|n| n.to_str()?.parse().ok()).unwrap_or(0);
        if now.abs_diff(when) > 30_000_000_000 {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let send = app.s.service.sender();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if CLOSING.load(Relaxed) {
                return;
            }
            let mut v: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
            v.retain(|p| p.extension().is_some_and(|e| e == "json"));
            v.sort();
            for p in v {
                let list: Vec<String> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
                let _ = std::fs::remove_file(&p);
                send(Box::new(move |app: &mut App| {
                    app.open_all(list.into_iter().map(|f| Picked::file(f.into())).collect());
                    crate::app::forward(&app.s.ctx);
                }));
            }
        }
    });
}

/// For tests: write down four times a second what the window shows, and how soon the first page stood there.
fn report(app: &App) {
    let Some(p) = std::env::var_os("PAPERMOTH_REPORT").map(PathBuf::from) else { return };
    let send = app.s.service.sender();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let p = p.clone();
            send(Box::new(move |app: &mut App| {
                // The window is not on the screen in tests, and is painted all the same.
                app.s.ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                let first = app.first_page.map_or(String::new(), |t| format!("\nfirst page {} ms after the start", t.as_millis()));
                let _ = std::fs::write(p, app.describe() + &first);
            }));
        }
    });
}
