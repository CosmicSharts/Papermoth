//! Drives the whole window without showing it: opens files, presses keys, clicks and drags as a
//! person would. Used by the tests and by the maker of pictures in `examples/shot.rs`.
#![allow(dead_code)]

use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use papermoth_app::app::App;
use papermoth_app::command::Cmd;
use papermoth_app::platform::{Picked, pretend};
use papermoth_app::tab::Tab;
use papermoth_core::search::{Query, find};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type H = Harness<'static, App>;

pub struct Drive {
    pub h: H,
    /// How long each frame took, in milliseconds.
    pub times: Vec<f32>,
    guard: guard::Guard,
    /// Controls that nobody can speak of, and when they were seen. The test goes on, and fails at its end.
    nameless: Vec<String>,
}
impl Drop for Drive {
    fn drop(&mut self) {
        if !self.nameless.is_empty() {
            let v = format!("{} controls without a name:\n{}", self.nameless.len(), self.nameless.join("\n"));
            if std::thread::panicking() {
                eprintln!("{v}");
            } else {
                panic!("{v}");
            }
        }
    }
}

/// Watches over the window. When a frame does not come to its end, it says where the program stands
/// and stops it, so that a lock nobody opens cannot hold up a run of tests.
mod guard {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    /// Counts up at the start and at the end of each frame: odd while one is being made. `u64::MAX`: over.
    pub struct Guard(Arc<AtomicU64>);
    impl Guard {
        pub fn beat(&self) {
            self.0.fetch_add(1, Relaxed);
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.store(u64::MAX, Relaxed);
        }
    }

    #[cfg(unix)]
    pub fn start() -> Guard {
        extern "C" fn tell(_: libc::c_int) {
            eprintln!("The window hangs here:\n{}", std::backtrace::Backtrace::force_capture());
            // SAFETY: nothing is worth keeping any more.
            unsafe { libc::_exit(99) }
        }
        let n = Arc::new(AtomicU64::new(0));
        // SAFETY: the handler only writes and ends the program; the thread is the one that owns the guard.
        let me = unsafe {
            libc::signal(libc::SIGUSR2, tell as extern "C" fn(libc::c_int) as libc::sighandler_t);
            libc::pthread_self() as usize
        };
        let seen = n.clone();
        let limit = std::env::var("PAPERMOTH_LIMIT").ok().and_then(|t| t.parse().ok()).unwrap_or(60u32);
        std::thread::spawn(move || {
            let (mut last, mut same) = (0, 0);
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let now = seen.load(Relaxed);
                if now == u64::MAX {
                    return;
                }
                same = if now == last && now % 2 == 1 { same + 1 } else { 0 };
                last = now;
                if same == limit {
                    // SAFETY: the guard is alive, and so is its thread.
                    unsafe { libc::pthread_kill(me as libc::pthread_t, libc::SIGUSR2) };
                }
            }
        });
        Guard(n)
    }
    #[cfg(not(unix))]
    pub fn start() -> Guard {
        Guard(Arc::default())
    }
}

/// A document of a few pages.
pub fn guide() -> String {
    let mut t = String::from(
        "# Rainwater at Home\n\nA short guide for a small house: how much water a roof can catch, and what it costs to build.\n\n\
         Every millimetre of rain on one square metre of roof is one litre of water.\n\n\
         | Month | Rain | Caught |\n|---|---|---|\n| January | 61 | 4,392 |\n| February | 48 | 3,456 |\n\n",
    );
    for i in 1..=12 {
        t += &format!("## Step {i}\n\n");
        for k in 0..4 {
            t += &format!("Part {k} of step {i}. The tank stands on firm ground, the pipe falls gently, and the lid keeps leaves and light away from the water in it.\n\n");
        }
    }
    t
}
pub fn open() -> Drive {
    let mut d = Drive::test();
    d.write("Guide", &guide());
    assert!(d.tab().doc.page_count() > 2, "{}", d.state());
    d
}
pub fn notes(d: &mut Drive) -> usize {
    let t = d.tab();
    t.doc.page_ids().iter().map(|p| t.doc.annot_ids(*p).len()).sum()
}
/// A place for a file that goes away with the test.
pub fn temp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("papermoth-tests-{}", std::process::id())).join("Files");
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

impl Drive {
    /// `pictures`: whether the window will be painted too.
    pub fn new(size: [f32; 2], scale: f32, pictures: bool) -> Self {
        pretend::start();
        let b = Harness::builder()
            .with_size(vec2(size[0], size[1]))
            .with_pixels_per_point(scale)
            .with_theme(egui::Theme::Light)
            .with_step_dt(1. / 60.)
            // The keys are those of this computer.
            .with_os(egui::os::OperatingSystem::from_target_os())
            .allow_missing_glyphs()
            // Names are looked at with `unnamed_widgets`.
            .with_accessibility_check(false);
        let mut h: H = if pictures { b.wgpu() } else { b }.build_eframe(|cc| App::new(&cc.egui_ctx));
        h.set_render_every_step(false);
        let mut d = Self { h, times: vec![], guard: guard::start(), nameless: vec![] };
        d.steps(2);
        d
    }
    /// A window for a test, with a folder of settings that is used by nothing else.
    pub fn test() -> Self {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let dir = std::env::temp_dir().join(format!("papermoth-tests-{}", std::process::id()));
            // SAFETY: before any window of this process reads its settings.
            unsafe {
                std::env::set_var("PAPERMOTH_HOME", dir);
                std::env::set_var("PAPERMOTH_QUIET", "1");
            }
        });
        let mut d = Self::new([1280., 860.], 2., false);
        // What another test has set must not matter.
        d.app().s.prefs = Default::default();
        d.steps(2);
        d
    }

    pub fn app(&mut self) -> &mut App {
        self.h.state_mut()
    }
    pub fn tab(&mut self) -> &mut Tab {
        self.app().tab().expect("an open document")
    }
    pub fn state(&mut self) -> String {
        self.app().describe()
    }

    pub fn step(&mut self) {
        let t = Instant::now();
        self.guard.beat();
        self.h.step();
        self.guard.beat();
        self.times.push(t.elapsed().as_secs_f32() * 1000.);
    }
    pub fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.step();
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    /// Wait until all pictures are there and no job is left.
    pub fn ready(&mut self) {
        let t = Instant::now();
        let mut calm = 0;
        while calm < 4 {
            assert!(t.elapsed() < Duration::from_secs(300), "never got ready: {}", self.state());
            self.step();
            let a = self.h.state();
            let looking = a.tabs.get(a.now).is_some_and(|t| t.find.seek.is_some() || t.searching() && !t.find.all);
            calm = if a.opening == 0 && a.s.service.tasks.is_empty() && !a.s.service.busy() && !looking { calm + 1 } else { 0 };
            std::thread::sleep(Duration::from_millis(4));
        }
        self.named("when it was ready");
    }
    /// Everything on the screen has a name that can be spoken.
    pub fn named(&mut self, when: &str) {
        for w in self.h.unnamed_widgets() {
            if !self.nameless.iter().any(|x| x.starts_with(&w)) {
                let title = self.title();
                self.nameless.push(format!("{w} {when}{}", if title.is_empty() { String::new() } else { format!(", in “{title}”") }));
            }
        }
    }

    /// Wait for something to happen, or fail.
    pub fn until(&mut self, what: &str, seconds: u64, mut done: impl FnMut(&mut Self) -> bool) {
        let t = Instant::now();
        while !done(self) {
            assert!(t.elapsed() < Duration::from_secs(seconds), "{what} did not happen: {}\n{}", self.state(), self.names().join("\n"));
            self.steps(3);
        }
    }

    pub fn open(&mut self, v: Vec<Picked>) {
        self.app().open_all(v);
        self.ready();
    }
    /// Open a document made of Markdown.
    pub fn write(&mut self, name: &str, words: &str) {
        self.open(vec![Picked { name: format!("{name}.md"), path: None, bytes: Some(Arc::new(words.as_bytes().to_vec())) }]);
    }

    fn button(&mut self, p: Pos2, b: PointerButton, down: bool, m: Modifiers) {
        self.h.event(Event::ModifiersChanged(m));
        self.h.event(Event::PointerButton { pos: p, button: b, pressed: down, modifiers: m });
        self.step();
    }
    pub fn click_with(&mut self, p: Pos2, b: PointerButton, n: usize, m: Modifiers) {
        self.h.event(Event::PointerMoved(p));
        self.step();
        for _ in 0..n {
            self.button(p, b, true, m);
            self.button(p, b, false, m);
        }
        self.h.event(Event::ModifiersChanged(Modifiers::NONE));
        self.pause();
    }
    /// So long that the next press is not taken for a double click.
    fn pause(&mut self) {
        for _ in 0..22 {
            self.step();
        }
        self.steps(2);
    }
    pub fn click(&mut self, p: Pos2) {
        self.click_with(p, PointerButton::Primary, 1, Modifiers::NONE);
    }
    pub fn point(&mut self, p: Pos2) {
        self.h.event(Event::PointerMoved(p));
        self.steps(3);
    }
    pub fn drag(&mut self, at: &[Pos2]) {
        self.h.event(Event::PointerMoved(at[0]));
        self.step();
        self.button(at[0], PointerButton::Primary, true, Modifiers::NONE);
        for w in at.windows(2) {
            for i in 1..=8 {
                self.h.event(Event::PointerMoved(w[0].lerp(w[1], i as f32 / 8.)));
                self.step();
            }
        }
        self.button(at[at.len() - 1], PointerButton::Primary, false, Modifiers::NONE);
        self.pause();
    }
    /// Turn the wheel over a place.
    pub fn wheel(&mut self, p: Pos2, by: egui::Vec2, m: Modifiers) {
        self.h.event(Event::PointerMoved(p));
        self.h.event(Event::ModifiersChanged(m));
        self.step();
        self.h.event(Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: by, phase: egui::TouchPhase::Move, modifiers: m, source: egui::MouseWheelSource::Wheel });
        self.steps(14);
        self.h.event(Event::ModifiersChanged(Modifiers::NONE));
        self.step();
    }
    pub fn event(&mut self, e: Event) {
        self.h.event(e);
        self.steps(3);
    }
    pub fn text(&mut self, v: &str) {
        for c in v.chars() {
            self.h.event(Event::Text(c.to_string()));
            self.step();
        }
        self.steps(2);
    }
    /// A key such as `cmd+shift+z`.
    pub fn key(&mut self, k: &str) {
        let mut m = Modifiers::NONE;
        let mut key = None;
        for p in k.split('+') {
            match p.to_lowercase().as_str() {
                "cmd" => m |= Modifiers::COMMAND | Modifiers::MAC_CMD,
                "ctrl" => m |= Modifiers::CTRL,
                "shift" => m |= Modifiers::SHIFT,
                "alt" => m |= Modifiers::ALT,
                _ => key = Key::from_name(p).or_else(|| Key::from_name(&p.to_uppercase())),
            }
        }
        let key = key.unwrap_or_else(|| panic!("no key {k}"));
        self.h.event(Event::ModifiersChanged(m));
        self.h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m });
        self.step();
        self.h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: m });
        self.h.event(Event::ModifiersChanged(Modifiers::NONE));
        self.steps(3);
    }
    /// Do something while a key is held down.
    pub fn hold(&mut self, k: &str, f: impl FnOnce(&mut Self)) {
        let key = Key::from_name(k).unwrap_or_else(|| panic!("no key {k}"));
        let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        self.h.event(ev(true));
        self.step();
        f(self);
        self.h.event(ev(false));
        self.steps(3);
    }
    pub fn run(&mut self, c: Cmd) {
        self.app().s.cmds.push(c);
        self.steps(3);
    }
    pub fn command(&mut self, name: &str) {
        let c = Cmd::all().into_iter().find(|c| c.name() == name).unwrap_or_else(|| panic!("no command {name}"));
        self.run(c);
    }
    /// Where a control with these words is. Of several, the one on top: dialogs and menus come last.
    pub fn control(&mut self, words: &str) -> Option<Rect> {
        use egui_kittest::kittest::{NodeT, Queryable};
        // Some parts have no place in the window.
        let placed = |n: &egui_kittest::Node<'_>| n.accesskit_node().bounding_box().is_some();
        let exact = self.h.query_all_by_label(words).filter(placed).last().map(|x| x.rect());
        // A list that drops down shows what is chosen; its name is another one.
        let shown = || self.h.query_all_by_value(words).filter(placed).last().map(|x| x.rect());
        exact.or_else(shown).or_else(|| self.h.query_all_by_label_contains(words).filter(placed).last().map(|x| x.rect()))
    }
    /// Click a control by its words. Tells whether there was one.
    pub fn press(&mut self, words: &str) -> bool {
        match self.control(words) {
            Some(r) => {
                self.click(r.center());
                true
            }
            None => false,
        }
    }
    /// Click a control that has to be there and has to work.
    #[track_caller]
    pub fn must(&mut self, words: &str) {
        use egui_kittest::kittest::{NodeT, Queryable};
        let off = self.h.query_all_by_label(words).last().is_some_and(|n| n.accesskit_node().is_disabled());
        if off || !self.press(words) {
            let what = if off { "cannot be used now" } else { "is not there" };
            panic!("“{words}” {what} in “{}”: {}\n{}", self.title(), self.state(), self.names().join("\n"));
        }
        self.named(&format!("after “{words}”"));
    }
    /// Fill in a field by its name.
    #[track_caller]
    pub fn fill(&mut self, name: &str, words: &str) {
        self.must(name);
        self.key("cmd+a");
        self.text(words);
    }
    /// The title of the dialog in front; empty when there is none.
    pub fn title(&mut self) -> String {
        self.app().dialog.as_ref().map(|d| d.title()).unwrap_or_default()
    }
    /// What the program told last.
    pub fn told(&mut self) -> String {
        self.app().s.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default()
    }
    /// All controls with their names and values, for messages.
    pub fn names(&self) -> Vec<String> {
        use egui_kittest::kittest::NodeT;
        let v = self.h.root().children_recursive();
        v.filter_map(|n| {
            let a = n.accesskit_node();
            let (l, v) = (a.label(), a.value());
            if l.is_none() && v.is_none() {
                return None;
            }
            Some(format!("{:?} “{}”{}{}", a.role(), l.unwrap_or_default(), v.map_or(String::new(), |v| format!(" = {v}")), if a.is_disabled() { " (off)" } else { "" }))
        })
        .collect()
    }
    /// The next questions for a file or folder get these answers.
    pub fn answer(&mut self, p: impl Into<std::path::PathBuf>) {
        pretend::desk(|d| d.answers.push_back(p.into()));
    }
    /// What the program would have done outside of itself, since the last question.
    pub fn done(&mut self) -> Vec<String> {
        pretend::desk(|d| std::mem::take(&mut d.done))
    }

    /// All words of a page.
    pub fn words(&mut self, page: usize) -> String {
        let (t, s) = self.app().both().expect("an open document");
        let id = t.page_id(page);
        t.text_now(&mut s.service, id).0.plain()
    }
    /// Where words stand on the screen. They must be on a page in sight.
    pub fn place(&mut self, words: &str) -> Rect {
        let (t, s) = self.app().both().expect("an open document");
        let seen = t.view().seen.clone();
        let area = t.view().area;
        for p in seen {
            let x = t.text_now(&mut s.service, p.id).0;
            for r in find(&x, &Query { words: words.into(), whole: false, case: true, exact: false }) {
                let mut b = Rect::NOTHING;
                for q in x.quads(r) {
                    q.iter().for_each(|q| b.extend_with(p.out(*q)));
                }
                if area.contains_rect(b) {
                    return b;
                }
            }
        }
        panic!("“{words}” is not in sight: {}", self.state());
    }
    /// Choose words with the pointer.
    pub fn choose(&mut self, words: &str) {
        let r = self.place(words);
        let y = r.center().y;
        self.drag(&[pos2(r.min.x + 0.5, y), pos2(r.max.x - 0.5, y)]);
    }
}
