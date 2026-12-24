//! Work done beside the window: drawing pages, reading text, and long jobs with a way to stop them.

use crate::app::App;
use egui::{Color32, ColorImage};
use kurbo::Affine;
use papermoth_core::render::{Paint, Painter, Tile};
use papermoth_core::search::Folded;
use papermoth_core::text::PageText;
use papermoth_core::content::Scene;
use papermoth_core::{Doc, Id};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

/// A part of a page at one size.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TileKey {
    pub tab: u64,
    pub page: Id,
    pub rev: u64,
    pub scale: u32,
    pub turn: u8,
    pub x: u16,
    pub y: u16,
    /// Bit 0: dark paper. From bit 1: how strong letters are, 0 to 2.
    pub look: u8,
    /// Differs when some annotations are left out or layers switched.
    pub extra: u64,
}

pub struct TileJob {
    pub key: TileKey,
    pub doc: Doc,
    pub scale: f64,
    pub at: (f64, f64),
    pub size: (u16, u16),
    pub paint: Paint,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum JobId {
    Tile(TileKey),
    Text(u64, Id, u64),
    Index(u64, Id, u64),
}

pub enum Job {
    Tile(Box<TileJob>),
    Text { tab: u64, page: Id, rev: u64, doc: Doc, off: Arc<FxHashSet<Id>> },
    Index { tab: u64, page: Id, rev: u64, doc: Doc, off: Arc<FxHashSet<Id>> },
}

impl Job {
    fn id(&self) -> JobId {
        match self {
            Job::Tile(t) => JobId::Tile(t.key),
            Job::Text { tab, page, rev, .. } => JobId::Text(*tab, *page, *rev),
            Job::Index { tab, page, rev, .. } => JobId::Index(*tab, *page, *rev),
        }
    }
}

/// What to do in the window when a job is finished.
pub type After = Box<dyn FnOnce(&mut App) + Send>;

pub enum Done {
    Tile(TileKey, ColorImage),
    Text(u64, Id, u64, Arc<PageText>, Arc<Scene>),
    Index(u64, Id, u64, Arc<Folded>),
    After(After),
}

/// How far a long job is.
pub struct Progress {
    pub title: Mutex<String>,
    pub done: AtomicU32,
    pub total: AtomicU32,
    pub stop: AtomicBool,
    pub over: AtomicBool,
}
impl Progress {
    pub fn step(&self) {
        self.done.fetch_add(1, Relaxed);
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
}

/// The end of a job that leaves nothing to do in the window.
pub fn nothing() -> Option<After> {
    Some(Box::new(|_| {}))
}

type Steps = Box<dyn FnMut(&mut Painter, &Progress) -> Option<After> + Send>;

#[derive(Default)]
struct Queue {
    jobs: Vec<(i32, Job)>,
    running: FxHashSet<JobId>,
    quit: bool,
    /// Goes up when a file was closed, so that the workers let go of it.
    sweep: u64,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

pub struct Service {
    shared: Arc<Shared>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    ctx: egui::Context,
    /// For small things done at once, and for everything in a browser.
    pub painter: Painter,
    #[allow(dead_code)]
    inline: Vec<(Arc<Progress>, Steps)>,
    pub tasks: Vec<Arc<Progress>>,
    pub threads: usize,
}

static COUNT: AtomicU64 = AtomicU64::new(1);
/// A number never used before.
pub fn fresh() -> u64 {
    COUNT.fetch_add(1, Relaxed)
}

fn run(p: &mut Painter, j: Job) -> Done {
    match j {
        Job::Tile(t) => {
            let (w, h) = t.doc.page_size(t.key.page);
            let m = Affine::translate((-t.at.0, -t.at.1)) * Affine::scale(t.scale) * turned(t.key.turn, w, h);
            let dark = t.key.look & 1 != 0;
            // Light letters on dark look stronger by themselves.
            let weight = [0., 0.6, 1.][(t.key.look >> 1).min(2) as usize] * if dark { 0.5 } else { 1. };
            // Photos stay as they are on dark pages.
            let paint = Paint { keep_photos: dark, weight, ..t.paint.clone() };
            let tile = p.draw(&t.doc, t.key.page, m, t.size.0, t.size.1, &paint);
            Done::Tile(t.key, image(tile, dark))
        }
        Job::Text { tab, page, rev, doc, off } => {
            let (t, s) = p.text(&doc, page, &off);
            Done::Text(tab, page, rev, Arc::new(t), Arc::new(s))
        }
        Job::Index { tab, page, rev, doc, off } => {
            Done::Index(tab, page, rev, Arc::new(Folded::new(&p.text(&doc, page, &off).0)))
        }
    }
}

/// How many jobs went wrong since the program was started.
pub static FAILED: AtomicU32 = AtomicU32::new(0);

/// What stands in for a job that went wrong, so that one bad page never stops the program.
fn failed(j: &JobId, size: (u16, u16)) -> Done {
    FAILED.fetch_add(1, Relaxed);
    match *j {
        JobId::Tile(k) => Done::Tile(k, ColorImage::filled([size.0.max(1) as usize, size.1.max(1) as usize], Color32::WHITE)),
        JobId::Text(t, p, r) => Done::Text(t, p, r, Default::default(), Default::default()),
        JobId::Index(t, p, r) => Done::Index(t, p, r, Default::default()),
    }
}

/// Turn the page as seen by quarter turns, clockwise.
pub fn turned(turn: u8, w: f64, h: f64) -> Affine {
    match turn % 4 {
        1 => Affine::new([0., 1., -1., 0., h, 0.]),
        2 => Affine::new([-1., 0., 0., -1., w, h]),
        3 => Affine::new([0., -1., 1., 0., 0., w]),
        _ => Affine::IDENTITY,
    }
}

/// To a texture; dark paper swaps light and dark but keeps the hue.
pub fn image(t: Tile, dark: bool) -> ColorImage {
    let mut px: Vec<Color32> = Vec::with_capacity(t.w * t.h);
    if dark {
        px.extend(t.rgba.chunks_exact(4).map(|c| {
            let (r, g, b) = (c[0] as i32, c[1] as i32, c[2] as i32);
            let sum = r.max(g).max(b) + r.min(g).min(b);
            let f = |v: i32| {
                let v = (v + 255 - sum).clamp(0, 255);
                // Soft paper and soft ink are easier on the eyes than pure black and white.
                (30 + v * 200 / 255) as u8
            };
            Color32::from_rgba_premultiplied(f(r), f(g), f(b), c[3])
        }));
    } else {
        px.extend(t.rgba.chunks_exact(4).map(|c| Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3])));
    }
    ColorImage::new([t.w, t.h], px)
}

impl Service {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared { queue: Default::default(), wake: Condvar::new() });
        let threads = if cfg!(target_arch = "wasm32") {
            0
        } else {
            std::thread::available_parallelism().map_or(2, |n| n.get()).div_ceil(2).clamp(1, 6)
        };
        for i in 0..threads {
            let (shared, tx, ctx) = (shared.clone(), tx.clone(), ctx.clone());
            // Nested groups can go deep.
            let b = std::thread::Builder::new().name(format!("page {i}")).stack_size(16 << 20);
            let _ = b.spawn(move || {
                let mut p = Painter::new();
                let mut swept = 0;
                loop {
                    let mut q = shared.queue.lock().unwrap();
                    let (job, id) = loop {
                        if q.quit {
                            return;
                        }
                        if q.sweep != swept {
                            swept = q.sweep;
                            drop(q);
                            p.clear();
                            q = shared.queue.lock().unwrap();
                            continue;
                        }
                        let best = q.jobs.iter().enumerate().max_by_key(|(_, j)| j.0).map(|b| b.0);
                        if let Some(b) = best {
                            let j = q.jobs.swap_remove(b).1;
                            let id = j.id();
                            q.running.insert(id);
                            break (j, id);
                        }
                        q = shared.wake.wait(q).unwrap();
                    };
                    drop(q);
                    let size = if let Job::Tile(t) = &job { t.size } else { (1, 1) };
                    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut p, job))).unwrap_or_else(|_| {
                        p = Painter::new();
                        failed(&id, size)
                    });
                    let ok = tx.send(done).is_ok();
                    shared.queue.lock().unwrap().running.remove(&id);
                    ctx.request_repaint();
                    if !ok {
                        return;
                    }
                }
            });
        }
        Self { shared, tx, rx, ctx, painter: Painter::new(), inline: vec![], tasks: vec![], threads }
    }

    /// Set the list of page work, most important first by number. What is not asked for again is dropped.
    pub fn want(&self, jobs: Vec<(i32, Job)>) {
        let mut q = self.shared.queue.lock().unwrap();
        let Queue { jobs: list, running, .. } = &mut *q;
        *list = jobs;
        list.retain(|j| !running.contains(&j.1.id()));
        let n = list.len();
        drop(q);
        if n > 0 {
            self.shared.wake.notify_all();
        }
    }
    /// Free what the workers remember of files that were closed.
    pub fn sweep(&mut self) {
        self.painter.clear();
        self.shared.queue.lock().unwrap().sweep += 1;
        self.shared.wake.notify_all();
    }
    pub fn busy(&self) -> bool {
        let q = self.shared.queue.lock().unwrap();
        !q.jobs.is_empty() || !q.running.is_empty()
    }

    pub fn finished(&mut self) -> Vec<Done> {
        // Without threads, do a little work each time.
        if self.threads == 0 {
            let start = web_time::Instant::now();
            while start.elapsed().as_millis() < 12 {
                let j = {
                    let mut q = self.shared.queue.lock().unwrap();
                    let best = q.jobs.iter().enumerate().max_by_key(|(_, j)| j.0).map(|b| b.0);
                    best.map(|b| q.jobs.swap_remove(b).1)
                };
                if let Some(j) = j {
                    let _ = self.tx.send(run(&mut self.painter, j));
                } else if let Some((p, f)) = self.inline.first_mut() {
                    if let Some(a) = f(&mut self.painter, p) {
                        p.over.store(true, Relaxed);
                        let _ = self.tx.send(Done::After(a));
                        drop(self.inline.remove(0));
                    }
                } else {
                    break;
                }
                self.ctx.request_repaint();
            }
        }
        self.tasks.retain(|t| !t.over.load(Relaxed));
        self.rx.try_iter().collect()
    }

    /// Start a long job. It is called again and again until it says what to do at the end.
    pub fn task(
        &mut self,
        title: &str,
        total: usize,
        f: impl FnMut(&mut Painter, &Progress) -> Option<After> + Send + 'static,
    ) -> Arc<Progress> {
        let p = Arc::new(Progress {
            title: Mutex::new(title.into()),
            done: 0.into(),
            total: (total as u32).into(),
            stop: false.into(),
            over: false.into(),
        });
        self.tasks.push(p.clone());
        if self.threads == 0 {
            self.inline.push((p.clone(), Box::new(f)));
            self.ctx.request_repaint();
            return p;
        }
        let (tx, ctx, q) = (self.tx.clone(), self.ctx.clone(), p.clone());
        let mut f = f;
        let b = std::thread::Builder::new().name("task".into()).stack_size(16 << 20);
        let _ = b.spawn(move || {
            let mut painter = Painter::new();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut shown = web_time::Instant::now();
                loop {
                    if let Some(a) = f(&mut painter, &q) {
                        return a;
                    }
                    if shown.elapsed().as_millis() > 80 {
                        shown = web_time::Instant::now();
                        ctx.request_repaint();
                    }
                }
            }));
            let a = r.unwrap_or_else(|_| {
                let t = q.title.lock().map(|t| t.clone()).unwrap_or_default();
                Box::new(move |app: &mut App| app.say(&format!("{t} could not be finished. Your document is unchanged."), true)) as After
            });
            q.over.store(true, Relaxed);
            let _ = tx.send(Done::After(a));
            ctx.request_repaint();
        });
        p
    }

    /// A way for other threads to act on the window.
    pub fn sender(&self) -> impl Fn(After) + Send + Clone + 'static {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        move |a| {
            let _ = tx.send(Done::After(a));
            ctx.request_repaint();
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        if let Ok(mut q) = self.shared.queue.lock() {
            q.quit = true;
        }
        self.shared.wake.notify_all();
    }
}

/// Drawn parts of pages, kept until space is needed.
pub struct Tiles {
    map: FxHashMap<TileKey, Tex>,
    by_page: FxHashMap<(u64, Id), Vec<TileKey>>,
    bytes: usize,
    clock: u64,
    pub budget: usize,
}
struct Tex {
    tex: egui::TextureHandle,
    used: u64,
}

impl Default for Tiles {
    fn default() -> Self {
        let budget = if cfg!(target_arch = "wasm32") { 160 << 20 } else { 420 << 20 };
        Self { map: Default::default(), by_page: Default::default(), bytes: 0, clock: 0, budget }
    }
}

fn weight(t: &egui::TextureHandle) -> usize {
    let s = t.resolution();
    s[0] * s[1] * 4
}

impl Tiles {
    pub fn put(&mut self, ctx: &egui::Context, k: TileKey, img: ColorImage) {
        self.remove(&k);
        let tex = ctx.load_texture("tile", img, egui::TextureOptions::LINEAR);
        self.bytes += weight(&tex);
        self.map.insert(k, Tex { tex, used: self.clock });
        self.by_page.entry((k.tab, k.page)).or_default().push(k);
    }
    fn remove(&mut self, k: &TileKey) {
        if let Some(t) = self.map.remove(k) {
            self.bytes -= weight(&t.tex);
            if let Some(v) = self.by_page.get_mut(&(k.tab, k.page)) {
                v.retain(|x| x != k);
                if v.is_empty() {
                    self.by_page.remove(&(k.tab, k.page));
                }
            }
        }
    }
    pub fn get(&mut self, k: &TileKey) -> Option<egui::TextureHandle> {
        let t = self.map.get_mut(k)?;
        t.used = self.clock;
        Some(t.tex.clone())
    }
    pub fn has(&self, k: &TileKey) -> bool {
        self.map.contains_key(k)
    }
    /// Other tiles of a page, to stand in until the right ones are ready.
    pub fn stand_ins(&mut self, k: &TileKey) -> Vec<(TileKey, egui::TextureHandle)> {
        let Some(v) = self.by_page.get(&(k.tab, k.page)) else { return vec![] };
        let mut v: Vec<TileKey> =
            v.iter().filter(|t| t.turn == k.turn && t.look == k.look && !(t.scale == k.scale && t.rev == k.rev && t.extra == k.extra)).copied().collect();
        // The latest state of the page and the closest size go on top.
        let want = f32::from_bits(k.scale);
        v.sort_by(|a, b| {
            let d = |t: &TileKey| (f32::from_bits(t.scale) / want).ln().abs();
            a.rev.cmp(&b.rev).then(d(b).total_cmp(&d(a)))
        });
        let n = v.len().saturating_sub(24);
        v.drain(..n);
        v.into_iter().filter_map(|k| self.get(&k).map(|t| (k, t))).collect()
    }
    /// Pages of a document that have been drawn.
    pub fn pages(&self, tab: u64) -> Vec<Id> {
        self.by_page.keys().filter(|k| k.0 == tab).map(|k| k.1).collect()
    }
    pub fn drop_tab(&mut self, tab: u64) {
        let v: Vec<TileKey> = self.map.keys().filter(|k| k.tab == tab).copied().collect();
        v.iter().for_each(|k| self.remove(k));
    }
    /// Once per picture of the window: forget what has not been used for longest.
    pub fn tidy(&mut self) {
        self.clock += 1;
        if self.bytes <= self.budget {
            return;
        }
        let mut v: Vec<(u64, TileKey)> = self.map.iter().filter(|t| t.1.used + 2 < self.clock).map(|(k, t)| (t.used, *k)).collect();
        v.sort_unstable_by_key(|v| v.0);
        for (_, k) in v {
            if self.bytes <= self.budget * 3 / 4 {
                break;
            }
            self.remove(&k);
        }
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}
