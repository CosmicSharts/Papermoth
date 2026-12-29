//! What only a Mac has: the menu bar of the system, files opened from the Finder, and the question about unsaved work
//! when people log out.

use crate::app::App;
use crate::command::{Cmd, M, menus};
use crate::platform::{self, Picked};
use crate::state;
use egui::{Event, Key, Modifiers, RawInput};
use muda::accelerator::{Key as MenuKey, KeyAccelerator, Modifiers as MenuModifiers, NamedKey};
use muda::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, PredefinedMenuItem, Submenu};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::cell::RefCell;
use std::ffi::{CString, c_char, c_void};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

/// What the system asked for since the last picture.
enum Asked {
    /// A line of the menu, and whether its key was pressed instead.
    Line(usize, bool),
    Open(Vec<PathBuf>),
    Quit,
}
static ASKED: Mutex<Vec<Asked>> = Mutex::new(vec![]);
static CTX: OnceLock<egui::Context> = OnceLock::new();
/// The system waits to hear whether it may end the program.
static WAITS: AtomicBool = AtomicBool::new(false);

struct Bar {
    lines: Vec<(CheckMenuItem, Cmd)>,
    /// The lists in it: open documents, recent files and so on.
    lists: u64,
    looked: f64,
    _menu: Menu,
}
thread_local!(static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) });

fn put(a: Asked) {
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).push(a);
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

/// Whether the settings of this Mac ask for inches.
pub fn uses_inches() -> bool {
    let l: Retained<AnyObject> = unsafe { msg_send![class!(NSLocale), currentLocale] };
    let metric: bool = unsafe { msg_send![&*l, usesMetricSystem] };
    !metric
}

/// Tests run without a window, so that nothing appears on the screen of whoever works there.
pub fn hidden() -> bool {
    std::env::var_os("PAPERMOTH_HIDDEN").is_some()
}

pub fn start(o: eframe::NativeOptions, make: eframe::AppCreator<'static>) -> eframe::Result {
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
    let mut b = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event();
    b.with_default_menu(false);
    if hidden() {
        b.with_activation_policy(ActivationPolicy::Accessory).with_activate_ignoring_other_apps(false);
    }
    // Papermoth brings its windows back itself. Without this, a program that is not in the shape of an app
    // waits six seconds for the system to do it.
    unsafe {
        let yes: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: true];
        let v: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionaryWithObject: &*yes, forKey: &*NSString::from_str("ApplePersistenceIgnoreState")];
        let d: Retained<AnyObject> = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let _: () = msg_send![&*d, registerDefaults: &*v];
    }
    let l = b.build()?;
    listen();
    let mut app = eframe::create_native("Papermoth", o, make, &l);
    Ok(l.run_app(&mut app)?)
}

extern "C-unwind" fn open_urls(_: &AnyObject, _: Sel, _: &AnyObject, urls: &NSArray<NSURL>) {
    let v = urls.iter().filter_map(|u| {
        let p: Option<Retained<NSString>> = unsafe { msg_send![&*u, path] };
        Some(PathBuf::from(p?.to_string()))
    });
    put(Asked::Open(v.collect()));
}
extern "C-unwind" fn should_end(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
    if CTX.get().is_none() {
        return 1;
    }
    WAITS.store(true, Relaxed);
    put(Asked::Quit);
    // Later: the answer follows once people have decided about unsaved work.
    2
}
fn system() -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSApplication), sharedApplication] }
}
/// The window library has a delegate of its own that knows neither files nor questions, so it learns them here.
fn listen() {
    unsafe {
        let app = system();
        let d: Option<Retained<AnyObject>> = msg_send![&*app, delegate];
        let Some(d) = d else { return };
        let c = d.class() as *const AnyClass as *mut AnyClass;
        let f: extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>) = open_urls;
        objc2::ffi::class_addMethod(c, sel!(application:openURLs:), std::mem::transmute::<_, Imp>(f), c"v@:@@".as_ptr());
        let f: extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize = should_end;
        objc2::ffi::class_addMethod(c, sel!(applicationShouldTerminate:), std::mem::transmute::<_, Imp>(f), c"Q@:@".as_ptr());
        // What a delegate can do is looked up when it is set.
        let none: Option<&AnyObject> = None;
        let _: () = msg_send![&*app, setDelegate: none];
        let _: () = msg_send![&*app, setDelegate: &*d];
    }
}
/// Show the program again if it was hidden, in front of the others.
pub fn forward() {
    let app = system();
    let none: Option<&AnyObject> = None;
    unsafe {
        let _: () = msg_send![&*app, unhide: none];
        let _: () = msg_send![&*app, activateIgnoringOtherApps: true];
    }
}
/// Tell the system that waits whether the program may end. Answers whether it was waiting.
pub fn may_end(yes: bool) -> bool {
    if !WAITS.swap(false, Relaxed) {
        return false;
    }
    let _: () = unsafe { msg_send![&*system(), replyToApplicationShouldTerminate: yes] };
    true
}
/// The Dock and the Apple menu list it too.
pub fn remember(p: &Path) {
    if crate::platform::pretend::on() {
        return;
    }
    unsafe {
        let u: Option<Retained<AnyObject>> = msg_send![class!(NSURL), fileURLWithPath: &*NSString::from_str(&p.to_string_lossy())];
        if let Some(u) = u {
            let c: Retained<AnyObject> = msg_send![class!(NSDocumentController), sharedDocumentController];
            let _: () = msg_send![&*c, noteNewRecentDocumentURL: &*u];
        }
    }
}

pub fn ready(app: &mut App) {
    let _ = CTX.set(app.s.ctx.clone());
    app.native_menu = true;
    MenuEvent::set_event_handler(Some(Arc::new(|e: MenuEvent| {
        let kind: usize = unsafe {
            let ev: Option<Retained<AnyObject>> = msg_send![&*system(), currentEvent];
            ev.map_or(0, |e| msg_send![&*e, type])
        };
        if let Ok(i) = e.id.0.parse() {
            put(Asked::Line(i, kind == 10));
        }
    })));
}

fn lists(app: &App) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    let p = &app.s.prefs;
    p.recent.iter().take(20).for_each(|r| r.path.hash(&mut h));
    app.tabs.iter().for_each(|t| t.name.hash(&mut h));
    p.stamps.iter().for_each(|s| s.name.hash(&mut h));
    p.signs.iter().for_each(|s| s.name.hash(&mut h));
    p.keys.hash(&mut h);
    h.finish()
}

fn accelerator(k: &str) -> Option<KeyAccelerator> {
    let mut m = MenuModifiers::empty();
    let mut key = None;
    for p in k.replace("++", "+Plus").split('+') {
        match p {
            "Cmd" => m |= MenuModifiers::META,
            "Ctrl" => m |= MenuModifiers::CONTROL,
            "Alt" => m |= MenuModifiers::ALT,
            "Shift" => m |= MenuModifiers::SHIFT,
            "Left" => key = Some(MenuKey::Named(NamedKey::ArrowLeft)),
            "Right" => key = Some(MenuKey::Named(NamedKey::ArrowRight)),
            "Plus" => key = Some(MenuKey::Character("+".into())),
            p if p.chars().count() == 1 => key = Some(MenuKey::Character(p.to_lowercase())),
            _ => {}
        }
    }
    // Without Cmd it would catch letters that are typed.
    if !m.contains(MenuModifiers::META) { None } else { Some(KeyAccelerator::new(m, key?)) }
}

struct Builder<'a> {
    app: &'a App,
    lines: Vec<(CheckMenuItem, Cmd)>,
}
impl Builder<'_> {
    fn line(&mut self, m: &Submenu, title: &str, c: Cmd) {
        let i = CheckMenuItem::with_id(self.lines.len().to_string(), title.replace('&', "&&"), true, false, None);
        let _ = i.set_key_accelerator(accelerator(&self.app.s.prefs.key(c)));
        let _ = m.append(&i);
        self.lines.push((i, c));
    }
    fn fill(&mut self, m: &Submenu, v: &[M]) {
        let p = &self.app.s.prefs;
        let sep = || PredefinedMenuItem::separator();
        for x in v {
            match x {
                M::C(c) => self.line(m, &crate::kit::title_of(self.app.tabs.get(self.app.now), *c), *c),
                M::Named(t, c) => self.line(m, t, *c),
                M::Sep => {
                    let _ = m.append(&sep());
                }
                M::Sub(t, v) => {
                    let s = Submenu::new(t.replace('&', "&&"), true);
                    let _ = m.append(&s);
                    self.fill(&s, v);
                }
                M::Recents => {
                    let v: Vec<String> = p.recent.iter().take(20).map(|r| platform::file_name(&r.path)).collect();
                    v.iter().enumerate().for_each(|(i, n)| self.line(m, n, Cmd::Recent(i as u8)));
                    if !v.is_empty() {
                        let _ = m.append(&sep());
                    }
                    self.line(m, Cmd::ClearRecent.title(), Cmd::ClearRecent);
                }
                M::Tabs => self.app.tabs.iter().enumerate().for_each(|(i, t)| self.line(m, &t.name, Cmd::Tab(i as u8))),
                M::Stamps => {
                    p.stamps.iter().enumerate().for_each(|(i, s)| self.line(m, &s.name, Cmd::MyStamp(i as u8)));
                    if !p.stamps.is_empty() {
                        let _ = m.append(&sep());
                    }
                    papermoth_core::annots::STAMPS.iter().enumerate().for_each(|(i, s)| self.line(m, &crate::kit::stamp_title(s.1), Cmd::Stamp(i as u8)));
                }
                M::Signs => {
                    p.signs.iter().take(12).enumerate().for_each(|(i, s)| self.line(m, &format!("Place {}", s.name), Cmd::MySign(i as u8)));
                    if !p.signs.is_empty() {
                        let _ = m.append(&sep());
                    }
                }
            }
        }
    }
}

fn build(app: &App) -> Bar {
    let menu = Menu::new();
    let mut b = Builder { app, lines: vec![] };
    let own = Submenu::new("Papermoth", true);
    let _ = menu.append(&own);
    b.line(&own, Cmd::About.title(), Cmd::About);
    let _ = own.append(&PredefinedMenuItem::separator());
    b.line(&own, Cmd::Preferences.title(), Cmd::Preferences);
    let rest: [&dyn IsMenuItem; 7] = [
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::services(None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::hide(Some("Hide Papermoth")),
        &PredefinedMenuItem::hide_others(None),
        &PredefinedMenuItem::show_all(None),
        &PredefinedMenuItem::separator(),
    ];
    let _ = own.append_items(&rest);
    b.line(&own, Cmd::Quit.title(), Cmd::Quit);
    for (t, mut v) in menus() {
        // On a Mac these two live in the menu of the program.
        v.retain(|m| !matches!(m, M::C(Cmd::About | Cmd::Preferences)));
        while matches!(v.last(), Some(M::Sep)) {
            v.pop();
        }
        let m = Submenu::new(t, true);
        let _ = menu.append(&m);
        if t == "Window" {
            let _ = m.append_items(&[&PredefinedMenuItem::minimize(None), &PredefinedMenuItem::maximize(Some("Zoom")), &PredefinedMenuItem::separator()]);
        }
        b.fill(&m, &v);
        match t {
            "Window" => m.set_as_windows_menu_for_nsapp(),
            "Help" => m.set_as_help_menu_for_nsapp(),
            _ => {}
        }
    }
    menu.init_for_nsapp();
    Bar { lines: b.lines, lists: lists(app), looked: f64::MIN, _menu: menu }
}

/// Commands that also mean something to a field in which people type.
fn edits(c: Cmd) -> bool {
    matches!(c, Cmd::Undo | Cmd::Redo | Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::Delete | Cmd::SelectAll)
}

/// At the end of every picture: the menu shows what is possible now.
pub fn frame(app: &mut App) {
    if !app.native_menu {
        return;
    }
    // Nobody is quitting any more: the system, which may be ending the session, hears it at once.
    let asked = ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|a| matches!(a, Asked::Quit));
    if !app.quitting && !asked {
        may_end(false);
    }
    let now = app.s.ctx.input(|i| i.time);
    BAR.with_borrow_mut(|bar| {
        if bar.as_ref().is_none_or(|b| b.lists != lists(app)) {
            *bar = Some(build(app));
        }
        let Some(b) = bar else { return };
        let wait = 0.12 - (now - b.looked);
        if wait > 0. {
            app.s.ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        b.looked = now;
        let modal = app.dialog.is_some();
        let typing = app.s.typing || modal;
        let t = app.tabs.get(app.now);
        for (i, c) in &b.lines {
            let can = if modal { edits(*c) } else { edits(*c) && typing || state::can(t, &app.s, *c) };
            let on = !modal && state::is_on(t, &app.s, *c);
            if i.is_enabled() != can {
                i.set_enabled(can);
            }
            if i.is_checked() != on {
                i.set_checked(on);
            }
        }
    });
}

/// Before a picture: what was asked for goes the same way as if the menu were in the window.
pub fn input(app: &mut App, raw: &mut RawInput) {
    if !app.native_menu {
        return;
    }
    for a in std::mem::take(&mut *ASKED.lock().unwrap_or_else(|e| e.into_inner())) {
        match a {
            Asked::Open(v) => {
                app.open_all(v.into_iter().map(Picked::file).collect());
                crate::app::forward(&app.s.ctx);
            }
            Asked::Quit => app.s.cmds.push(Cmd::Quit),
            Asked::Line(i, key) => {
                let Some(c) = BAR.with_borrow(|b| b.as_ref().and_then(|b| b.lines.get(i)).map(|l| l.1)) else { continue };
                // The mark was set by the click itself; the next look puts it right.
                BAR.with_borrow_mut(|b| b.iter_mut().for_each(|b| b.looked = f64::MIN));
                if key || edits(c) && (app.s.typing || app.dialog.is_some()) {
                    press(raw, c, &app.s.prefs.key(c));
                } else if app.dialog.is_none() {
                    app.s.cmds.push(c);
                }
            }
        }
    }
}
/// As if the key had been pressed in the window. The menu gets it first and keeps it.
fn press(raw: &mut RawInput, c: Cmd, key: &str) {
    match c {
        Cmd::Copy => return raw.events.push(Event::Copy),
        Cmd::Cut => return raw.events.push(Event::Cut),
        Cmd::Paste => {
            if let Some(t) = platform::clipboard_text().filter(|t| !t.is_empty()) {
                raw.events.push(Event::Paste(t));
            } else if let Some((w, h, d)) = platform::clipboard_picture() {
                raw.events.push(Event::PasteImage(Arc::new(egui::ColorImage::from_rgba_unmultiplied([w, h], &d))));
            }
            return;
        }
        _ => {}
    }
    let Some(k) = crate::command::read_key(key).or((c == Cmd::Delete).then_some(egui::KeyboardShortcut::new(Modifiers::NONE, Key::Delete))) else { return };
    let modifiers = Modifiers { mac_cmd: k.modifiers.command, ..k.modifiers };
    for pressed in [true, false] {
        raw.events.push(Event::Key { key: k.logical_key, physical_key: None, pressed, repeat: false, modifiers });
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    w: f64,
    h: f64,
}
// SAFETY: the same two numbers in the same order as the system's CGSize.
unsafe impl objc2::Encode for Size {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
/// How large the picture on the clipboard says it is, in points.
pub fn clipboard_points() -> Option<(f64, f64)> {
    // SAFETY: plain calls to classes that every program with a window has; nothing is kept but numbers.
    unsafe {
        let board: Option<Retained<AnyObject>> = msg_send![class!(NSPasteboard), generalPasteboard];
        let new: objc2::rc::Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
        let image: Option<Retained<AnyObject>> = msg_send![new, initWithPasteboard: &*board?];
        let s: Size = msg_send![&*image?, size];
        (s.w >= 1. && s.h >= 1.).then_some((s.w, s.h))
    }
}

type CfString = *const c_void;
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CfString;
    fn CFRelease(o: *const c_void);
}
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSSetDefaultRoleHandlerForContentType(kind: CfString, role: u32, app: CfString) -> i32;
}

/// Ask the system to open PDF files with this program.
pub fn be_default() -> Result<String, String> {
    let s = |t: &str| {
        let c = CString::new(t).expect("no zero inside");
        // Plain text with an end, as the call wants it.
        unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), 0x0800_0100) }
    };
    let (kind, app) = (s("com.adobe.pdf"), s("io.github.cosmicsharts.papermoth"));
    let r = unsafe { LSSetDefaultRoleHandlerForContentType(kind, 0xffff_ffff, app) };
    unsafe {
        CFRelease(kind);
        CFRelease(app);
    }
    if r == 0 { Ok("PDF files now open in Papermoth.".into()) } else { Err("In the Finder, choose Get Info on a PDF file, then Papermoth under “Open with”, and Change All.".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_of_the_menu() {
        // Whatever has a key with Cmd shows it, and letters alone stay with the window.
        for c in Cmd::all() {
            let k = c.key();
            let a = accelerator(k);
            assert_eq!(a.is_some(), k.contains("Cmd"), "{k}");
            if a.is_some() {
                let mut raw = RawInput::default();
                if !matches!(c, Cmd::Copy | Cmd::Cut | Cmd::Paste) {
                    press(&mut raw, c, k);
                    assert_eq!(raw.events.len(), 2, "{k}");
                }
            }
        }
        // What the system keeps for itself.
        assert!(Cmd::all().all(|c| !matches!(c.key(), "Cmd+H" | "Cmd+M" | "Cmd+Alt+H")));
    }
    /// Asks the real clipboard, whatever is on it, and changes nothing.
    #[test]
    fn the_size_of_a_picture_can_be_asked() {
        if let Some((w, h)) = super::clipboard_points() {
            assert!(w >= 1. && h >= 1. && w.is_finite() && h.is_finite());
        }
    }
}
