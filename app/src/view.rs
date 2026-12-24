//! The pages in the window: layout, scrolling, zooming, and which parts must be drawn.

use crate::app::Shared;
use crate::service::{Job, TileJob, TileKey, turned};
use crate::tab::Tab;
use crate::kit;
use crate::theme::{self, hline, vline};
use egui::{Align2, Color32, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};
use kurbo::{Affine, Point};
use papermoth_core::outline::{self, Dest};
use papermoth_core::render::Paint;
use papermoth_core::Id;
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Space between rows of pages, around them, and between two facing pages.
pub const GAP: f64 = 9.;
const EDGE: f64 = 8.;
const HALF: f64 = 1.;
pub const BAR: f32 = 13.;
/// Size of a drawn part, in pixels.
pub const TW: u32 = if cfg!(target_arch = "wasm32") { 4096 } else { 2048 };
pub const TH: u32 = if cfg!(target_arch = "wasm32") { 2048 } else { 1024 };
pub const LEAST: f64 = 0.05;
pub const MOST: f64 = 64.;
pub const STEPS: [f64; 22] =
    [0.05, 0.0833, 0.125, 0.25, 0.3333, 0.5, 0.6667, 0.75, 1., 1.25, 1.5, 2., 3., 4., 6., 8., 12., 16., 24., 32., 48., 64.];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Mode {
    Single,
    Continuous,
    Two,
    TwoContinuous,
}
impl Mode {
    pub fn flows(self) -> bool {
        matches!(self, Mode::Continuous | Mode::TwoContinuous)
    }
    pub fn pairs(self) -> bool {
        matches!(self, Mode::Two | Mode::TwoContinuous)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Zoom {
    Page,
    Width,
    Visible,
    At(f64),
}

/// A place to return to: a page, how far into it (points), and the zoom.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    pub page: usize,
    pub off: (f64, f64),
    pub zoom: Zoom,
}

/// Where a window stands on its document, and how it shows it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    /// Pages from the beginning: 2.25 is a quarter down the third page.
    pub at: f64,
    /// How far the middle of the window is from the middle of the pages, in points.
    side: f64,
    zoom: Zoom,
    mode: Mode,
    cover: bool,
    turn: u8,
}
impl Place {
    /// How the pages are laid out.
    pub fn shape(&self) -> (Mode, bool, u8) {
        (self.mode, self.cover, self.turn)
    }
}

/// Two documents that move as one.
#[derive(Clone, Debug)]
pub struct Tied {
    pub key: (u64, u64),
    /// How many pages the right one is ahead.
    pub by: f64,
    /// Where both stood last.
    pub at: (Place, Place),
    /// Go there once more, whether something moved or not.
    pub again: bool,
}

/// A page on the screen.
#[derive(Clone, Copy, Debug)]
pub struct PageAt {
    pub index: usize,
    pub id: Id,
    pub rect: Rect,
    /// From page space to the screen.
    pub m: Affine,
    pub scale: f64,
}
impl PageAt {
    pub fn out(&self, p: Point) -> Pos2 {
        let p = self.m * p;
        pos2(p.x as f32, p.y as f32)
    }
    pub fn back(&self, p: Pos2) -> Point {
        self.m.inverse() * Point::new(p.x as f64, p.y as f64)
    }
    pub fn out_rect(&self, r: kurbo::Rect) -> Rect {
        let b = self.m.transform_rect_bbox(r);
        Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))
    }
    pub fn back_rect(&self, r: Rect) -> kurbo::Rect {
        self.m.inverse().transform_rect_bbox(kurbo::Rect::new(r.min.x as f64, r.min.y as f64, r.max.x as f64, r.max.y as f64))
    }
}

/// Where rows of pages lie, in points.
#[derive(Default)]
pub struct Layout {
    key: (u64, bool, bool, bool),
    pub rows: Vec<[u32; 2]>,
    w: Vec<f32>,
    /// Sums of the heights of the rows above.
    y: Vec<f64>,
    widest: f64,
    sizes: Arc<Vec<(f32, f32)>>,
}
const NONE: u32 = u32::MAX;

pub struct View {
    pub mode: Mode,
    pub cover: bool,
    pub turn: u8,
    pub zoom: Zoom,
    /// Window units per point.
    pub scale: f64,
    /// Top left of the window on the laid out pages, in window units.
    pub pos: (f64, f64),
    pub area: Rect,
    /// The row shown when pages do not flow.
    pub row: usize,
    pub page: usize,
    lay: Layout,
    pub seen: Vec<PageAt>,
    pub back: Vec<Spot>,
    pub ahead: Vec<Spot>,
    glide: Option<((f64, f64), (f64, f64), f64)>,
    /// Speed after letting go of the page.
    pub fling: Vec2,
    zoomed: f64,
    /// Window units per point at 100 %.
    pub base: f64,
    /// Left and right edge of what is on the page, for Fit Visible.
    pub visible: (f64, f64),
    pending: Option<Spot>,
    turned_at: f64,
    pull: f32,
    pub started: bool,
}

impl View {
    pub fn new(mode: Mode, zoom: Zoom, cover: bool, ppi: f64) -> Self {
        Self {
            mode,
            cover,
            turn: 0,
            zoom,
            scale: ppi / 72.,
            pos: (0., 0.),
            area: Rect::NOTHING,
            row: 0,
            page: 0,
            lay: Layout::default(),
            seen: vec![],
            back: vec![],
            ahead: vec![],
            glide: None,
            fling: Vec2::ZERO,
            zoomed: 0.,
            base: ppi / 72.,
            visible: (0., 0.),
            pending: None,
            turned_at: 0.,
            pull: 0.,
            started: false,
        }
    }
    pub fn copy(&self) -> Self {
        let mut v = Self::new(self.mode, self.zoom, self.cover, self.base * 72.);
        v.turn = self.turn;
        v.pending = Some(self.spot());
        v
    }

    fn lay_out(&mut self, sizes: Arc<Vec<(f32, f32)>>, shape: u64) {
        let key = (shape, self.mode.pairs(), self.cover, self.turn % 2 == 1);
        if self.lay.key == key {
            return;
        }
        let spot = self.started.then(|| self.spot());
        let n = sizes.len() as u32;
        let mut rows = vec![];
        if key.1 {
            let mut i = 0;
            if key.2 && n > 0 {
                rows.push([NONE, 0]);
                i = 1;
            }
            while i < n {
                rows.push([i, if i + 1 < n { i + 1 } else { NONE }]);
                i += 2;
            }
        } else {
            rows.extend((0..n).map(|i| [i, NONE]));
        }
        let size = |i: u32| {
            let (w, h) = sizes.get(i as usize).copied().unwrap_or((0., 0.));
            if key.3 { (h, w) } else { (w, h) }
        };
        let (mut w, mut y) = (Vec::with_capacity(rows.len()), Vec::with_capacity(rows.len() + 1));
        let mut top = 0f64;
        y.push(0.);
        for r in &rows {
            let (a, b) = (size(r[0]), size(r[1]));
            // Facing pages meet in the middle, so the wider one decides.
            w.push(if key.1 { a.0.max(b.0) * 2. } else { a.0 });
            top += a.1.max(b.1) as f64;
            y.push(top);
        }
        let widest = w.iter().fold(1f32, |a, b| a.max(*b)) as f64;
        self.lay = Layout { key, rows, w, y, widest, sizes };
        self.row = self.row.min(self.lay.rows.len().saturating_sub(1));
        if let Some(s) = spot {
            self.go(s, false);
        }
    }

    pub fn rows(&self) -> usize {
        self.lay.rows.len()
    }
    pub fn row_of(&self, page: usize) -> usize {
        if !self.lay.key.1 {
            page
        } else if self.lay.key.2 {
            page.div_ceil(2)
        } else {
            page / 2
        }
        .min(self.lay.rows.len().saturating_sub(1))
    }
    fn first_of(&self, row: usize) -> usize {
        self.lay.rows.get(row).map_or(0, |r| if r[0] == NONE { r[1] } else { r[0] } as usize)
    }
    fn row_height(&self, r: usize) -> f64 {
        self.lay.y.get(r + 1).map_or(1., |b| b - self.lay.y[r])
    }
    /// Size of a page as seen, in points.
    pub fn size_of(&self, page: usize) -> (f64, f64) {
        let (w, h) = self.lay.sizes.get(page).copied().unwrap_or((1., 1.));
        if self.lay.key.3 { (h as f64, w as f64) } else { (w as f64, h as f64) }
    }
    fn wide(&self) -> f64 {
        let w = if self.mode.flows() { self.lay.widest } else { self.lay.w.get(self.row).copied().unwrap_or(1.) as f64 };
        (w * self.scale + 2. * EDGE + if self.mode.pairs() { 2. * HALF } else { 0. }).max(self.area.width() as f64)
    }
    pub fn tall(&self) -> f64 {
        if self.mode.flows() {
            self.lay.y.last().copied().unwrap_or(0.) * self.scale + 2. * EDGE + self.rows().saturating_sub(1) as f64 * GAP
        } else {
            self.row_height(self.row) * self.scale + 2. * EDGE
        }
    }
    fn row_top(&self, r: usize) -> f64 {
        if self.mode.flows() { EDGE + self.lay.y.get(r).copied().unwrap_or(0.) * self.scale + r as f64 * GAP } else { EDGE }
    }
    /// The row at a height.
    fn row_at(&self, y: f64) -> usize {
        if !self.mode.flows() {
            return self.row;
        }
        let (mut a, mut b) = (0, self.rows());
        while a + 1 < b {
            let m = (a + b) / 2;
            if self.row_top(m) - GAP / 2. <= y { a = m } else { b = m }
        }
        a
    }
    /// Left edge and top of a page on the laid out sheet.
    pub fn origin(&self, page: usize) -> (f64, f64) {
        let r = self.row_of(page);
        let mid = self.wide() / 2.;
        let (w, _) = self.size_of(page);
        let x = if !self.mode.pairs() {
            mid - w * self.scale / 2.
        } else if self.lay.rows.get(r).is_some_and(|x| x[0] == page as u32) {
            mid - HALF - w * self.scale
        } else {
            mid + HALF
        };
        (x, self.row_top(r))
    }
    /// Pages shorter than the window stand in its middle.
    fn drop_down(&self) -> f64 {
        if self.mode.flows() && self.rows() > 1 { 0. } else { ((self.area.height() as f64 - self.tall()) / 2.).max(0.) }
    }
    fn clamp(&mut self) {
        self.pos.0 = self.pos.0.clamp(0., (self.wide() - self.area.width() as f64).max(0.));
        self.pos.1 = self.pos.1.clamp(0., (self.tall() - self.area.height() as f64).max(0.));
    }

    pub fn spot(&self) -> Spot {
        if let Some(p) = self.pending {
            return p;
        }
        let r = self.row_at(self.pos.1 + 1.);
        let page = self.first_of(r);
        let (x, y) = self.origin(page);
        Spot { page, off: ((self.pos.0 - x) / self.scale, (self.pos.1 - y) / self.scale), zoom: self.zoom }
    }
    /// The first page of a row, how many there are in it, and its height with the space below.
    fn in_row(&self, r: usize) -> (usize, usize, f64) {
        let n = self.lay.rows.get(r).map_or(1, |x| (x[0] != NONE) as usize + (x[1] != NONE) as usize).max(1);
        (self.first_of(r), n, (self.row_height(r) * self.scale + if self.mode.flows() { GAP } else { 0. }).max(1.))
    }
    pub fn place(&self) -> Option<Place> {
        if !self.started || self.pending.is_some() || self.rows() == 0 {
            return None;
        }
        let r = self.row_at(self.pos.1 + 1.);
        let (first, n, h) = self.in_row(r);
        Some(Place {
            at: first as f64 + (self.pos.1 - self.row_top(r)) / h * n as f64,
            side: (self.pos.0 + (self.area.width() as f64 - self.wide()) / 2.) / self.scale,
            zoom: self.zoom,
            mode: self.mode,
            cover: self.cover,
            turn: self.turn,
        })
    }
    /// Stand where another window does, some pages further.
    pub fn go_along(&mut self, o: &Place, by: f64) {
        (self.mode, self.cover, self.turn) = (o.mode, o.cover, o.turn);
        if self.zoom != o.zoom {
            self.zoom = o.zoom;
            self.scale = self.fit();
        }
        let at = o.at + by;
        let page = (at.max(0.) as usize).min(self.lay.sizes.len().saturating_sub(1));
        self.row = self.row_of(page);
        let (first, n, h) = self.in_row(self.row);
        self.pos = (
            o.side * self.scale - (self.area.width() as f64 - self.wide()) / 2.,
            self.row_top(self.row) + (at - first as f64) / n as f64 * h,
        );
        self.clamp();
        (self.glide, self.fling) = (None, Vec2::ZERO);
    }
    pub fn shows(&self, s: &Spot) -> bool {
        self.seen.iter().any(|p| p.index == s.page)
    }
    /// Show a place. With `note`, the way back is remembered.
    pub fn go(&mut self, s: Spot, note: bool) {
        if note {
            self.remember();
        }
        if !self.started || self.area.width() <= 0. {
            self.pending = Some(s);
            return;
        }
        self.pending = None;
        self.glide = None;
        self.fling = Vec2::ZERO;
        self.row = self.row_of(s.page);
        if s.zoom != self.zoom {
            self.zoom = s.zoom;
            self.scale = self.fit();
            self.zoomed = 0.;
        }
        let (x, y) = self.origin(s.page);
        self.pos = (x + s.off.0 * self.scale, y + s.off.1 * self.scale);
        self.clamp();
        self.page = s.page;
    }
    pub fn remember(&mut self) {
        if !self.started {
            return;
        }
        let s = self.spot();
        if self.back.last() != Some(&s) {
            self.back.push(s);
            self.ahead.clear();
        }
        if self.back.len() > 200 {
            self.back.remove(0);
        }
    }
    pub fn go_back(&mut self) {
        if let Some(s) = self.back.pop() {
            self.ahead.push(self.spot());
            self.go(s, false);
        }
    }
    pub fn go_ahead(&mut self) {
        if let Some(s) = self.ahead.pop() {
            self.back.push(self.spot());
            self.go(s, false);
        }
    }
    /// Top of a page.
    pub fn go_page(&mut self, page: usize, note: bool) {
        let page = page.min(self.lay.sizes.len().saturating_sub(1));
        let x = if self.started { (self.pos.0 - self.origin(page).0) / self.scale } else { 0. };
        self.go(Spot { page, off: (x, -EDGE / self.scale), zoom: self.zoom }, note);
        self.page = page;
    }
    pub fn step(&mut self, by: isize) {
        let r = self.row_of(self.page) as isize + by;
        if r >= 0 && (r as usize) < self.rows() {
            self.go_page(self.first_of(r as usize), false);
        }
    }

    /// The scale that the chosen zoom asks for.
    fn fit(&self) -> f64 {
        let r = self.row_of(self.page);
        let w = self.lay.w.get(r).copied().unwrap_or(1.).max(1.) as f64;
        let h = self.row_height(r).max(1.);
        let extra = if self.mode.pairs() { 2. * HALF } else { 0. };
        let (aw, ah) = ((self.area.width() as f64 - 2. * EDGE - extra).max(20.), (self.area.height() as f64 - 2. * EDGE).max(20.));
        match self.zoom {
            Zoom::Page => (aw / w).min(ah / h),
            Zoom::Width => aw / w,
            Zoom::Visible if self.visible.1 > self.visible.0 => aw / (self.visible.1 - self.visible.0),
            Zoom::Visible => aw / w,
            Zoom::At(z) => z * self.base,
        }
        .clamp(LEAST * self.base, MOST * self.base)
    }
    pub fn percent(&self) -> f64 {
        self.scale / self.base
    }

    /// Change the scale while one point of the window stays where it is.
    pub fn zoom_by(&mut self, scale: f64, at: Pos2, now: f64) {
        let scale = scale.clamp(LEAST * self.base, MOST * self.base);
        self.zoom = Zoom::At(scale / self.base);
        self.rescale(scale, at, now);
    }
    fn rescale(&mut self, scale: f64, at: Pos2, now: f64) {
        let d = ((at.x - self.area.min.x) as f64, (at.y - self.area.min.y) as f64);
        let y = self.pos.1 + d.1 - self.drop_down();
        let r = self.row_at(y);
        let fy = (y - self.row_top(r)) / self.scale;
        let fx = (self.pos.0 + d.0 - self.wide() / 2.) / self.scale;
        self.scale = scale;
        self.pos = (self.wide() / 2. + fx * scale - d.0, self.row_top(r) + fy * scale - d.1 + self.drop_down());
        self.clamp();
        self.glide = None;
        self.fling = Vec2::ZERO;
        self.zoomed = now;
    }
    pub fn set_zoom(&mut self, z: Zoom, now: f64) {
        self.zoom = z;
        if !self.started {
            return;
        }
        self.scale = self.fit();
        let keep = Spot { page: self.page, off: self.spot().off, zoom: z };
        match z {
            Zoom::At(_) => {
                // The middle stays the middle.
                let (s, z) = (self.scale, self.zoom);
                self.scale = keep_scale(self, s);
                self.rescale(s, self.area.center(), now);
                self.zoom = z;
            }
            Zoom::Page => self.go_page(self.page, false),
            Zoom::Visible => {
                let (x, _) = self.origin(self.page);
                self.pos.0 = x + self.visible.0 * self.scale - EDGE;
                self.clamp();
            }
            Zoom::Width => {
                let (_, y) = self.origin(self.page);
                let off = if keep.page == self.spot().page { keep.off.1 } else { 0. };
                self.pos = (0., y + off * self.scale);
                self.clamp();
            }
        }
        self.zoomed = 0.;
    }
    pub fn set_mode(&mut self, m: Mode) {
        self.mode = m;
        if !m.flows() {
            self.row = self.row_of(self.page);
        }
    }

    /// Fill the window with a part of a page, given in points as seen before the view was turned.
    pub fn show_box(&mut self, page: usize, r: kurbo::Rect) {
        self.remember();
        let r = self.seen_box(page, r);
        let s = ((self.area.width() as f64 - 8.) / r.width().max(1.)).min((self.area.height() as f64 - 8.) / r.height().max(1.));
        self.zoom = Zoom::At((s / self.base).clamp(LEAST, MOST));
        self.scale = self.fit();
        self.row = self.row_of(page);
        self.page = page;
        let (x, y) = self.origin(page);
        let c = r.center();
        self.pos = (
            x + c.x * self.scale - self.area.width() as f64 / 2.,
            y + c.y * self.scale - self.area.height() as f64 / 2.,
        );
        self.clamp();
        self.zoomed = 0.;
    }
    fn seen_box(&self, page: usize, r: kurbo::Rect) -> kurbo::Rect {
        let (w, h) = self.lay.sizes.get(page).copied().unwrap_or((1., 1.));
        turned(self.turn, w as f64, h as f64).transform_rect_bbox(r)
    }

    /// Follow a link or bookmark.
    pub fn show_dest(&mut self, doc: &papermoth_core::Doc, page: usize, d: &Dest) {
        self.remember();
        let m = doc.page_matrix(d.page);
        let crop = doc.crop_box(d.page);
        let at = |x: Option<f64>, y: Option<f64>| m * Point::new(x.unwrap_or(crop.x0), y.unwrap_or(crop.y1));
        match &d.view {
            outline::View::Fit => {
                self.page = page;
                self.set_zoom(Zoom::Page, 0.);
                self.go_page(page, false);
            }
            outline::View::Box(r) if self.started => {
                self.back.pop();
                self.show_box(page, m.transform_rect_bbox(*r));
            }
            v => {
                let (p, z, side) = match v {
                    outline::View::At(x, y, z) => (at(*x, *y), z.filter(|z| *z > 0.01).map(Zoom::At), x.is_some()),
                    outline::View::FitWidth(y) => (at(None, *y), Some(Zoom::Width), false),
                    outline::View::FitHeight(x) => (at(*x, None), Some(Zoom::Page), true),
                    _ => (at(None, None), None, false),
                };
                self.page = page;
                if let Some(z) = z {
                    self.zoom = z;
                    self.scale = self.fit();
                }
                let b = self.seen_box(page, kurbo::Rect::from_points(p, p));
                let keep = self.pos.0;
                // Before the window has a size the scale means nothing yet.
                let k = if self.started { self.scale } else { self.base };
                self.go(Spot { page, off: (b.x0 - 4. / k, b.y0 - 6. / k), zoom: self.zoom }, false);
                if !side {
                    self.pos.0 = keep;
                    self.clamp();
                }
            }
        }
    }

    /// Bring a part of a page into sight, moving as little as needed.
    pub fn reveal(&mut self, page: usize, r: kurbo::Rect) {
        let r = self.seen_box(page, r);
        if !self.mode.flows() && self.row != self.row_of(page) {
            self.row = self.row_of(page);
            self.pos = (0., 0.);
        }
        let (x, y) = self.origin(page);
        let (aw, ah) = (self.area.width() as f64, self.area.height() as f64);
        let (x0, x1) = (x + r.x0 * self.scale, x + r.x1 * self.scale);
        let (y0, y1) = (y + r.y0 * self.scale, y + r.y1 * self.scale);
        self.glide = None;
        if y0 < self.pos.1 + 24. || y1 > self.pos.1 + ah - 24. {
            self.pos.1 = (y0 + y1) / 2. - ah * 0.4;
        }
        if x0 < self.pos.0 || x1 > self.pos.0 + aw {
            self.pos.0 = if x1 - x0 < aw { (x0 + x1) / 2. - aw / 2. } else { x0 - 10. };
        }
        self.clamp();
    }

    /// Scroll by some window units. At the end of a page that stands alone, go to the next.
    pub fn scroll(&mut self, d: Vec2, now: f64) {
        self.glide = None;
        let before = self.pos;
        self.pos.0 -= d.x as f64;
        self.pos.1 -= d.y as f64;
        self.clamp();
        if self.mode.flows() || d.y == 0. {
            return;
        }
        if (self.pos.1 - before.1).abs() > 0.5 {
            self.pull = 0.;
            self.turned_at = now;
            return;
        }
        if now - self.turned_at > 0.28 {
            self.pull += d.y;
            if self.pull.abs() > 40. {
                let by = if self.pull < 0. { 1 } else { -1 };
                let r = self.row as isize + by;
                if r >= 0 && (r as usize) < self.rows() {
                    self.go_page(self.first_of(r as usize), false);
                    if by < 0 {
                        self.pos.1 = f64::MAX;
                        self.clamp();
                    }
                }
                self.pull = 0.;
                self.turned_at = now;
            }
        }
    }
    /// Whether more of the pages is hidden at the left and at the right.
    pub fn more_at_sides(&self) -> [bool; 2] {
        let x = self.glide.map_or(self.pos.0, |g| g.1.0);
        [x > EDGE, x + self.area.width() as f64 + EDGE < self.wide()]
    }
    /// Go on by whole windows, or back.
    pub fn go_on(&mut self, by: f64, smooth: bool, now: f64) {
        if self.zoom == Zoom::Page {
            self.step(by.round() as isize);
        } else {
            self.glide_by((0., by * self.area.height() as f64 * 0.9), smooth, now);
        }
    }
    /// Move smoothly by a part of the window.
    pub fn glide_by(&mut self, d: (f64, f64), smooth: bool, now: f64) {
        let from = self.glide.map_or(self.pos, |g| g.1);
        let mut to = (from.0 + d.0, from.1 + d.1);
        let keep = self.pos;
        self.pos = to;
        self.clamp();
        to = self.pos;
        self.pos = keep;
        if !self.mode.flows() && (to.1 - from.1).abs() < 1. && d.1 != 0. {
            let last = self.row;
            self.step(d.1.signum() as isize);
            if self.row < last {
                self.pos.1 = f64::MAX;
                self.clamp();
            }
            return;
        }
        if smooth {
            self.glide = Some((keep, to, now));
        } else {
            self.pos = to;
        }
    }

    /// Each time the window is drawn: size, movement, and the pages in sight.
    pub fn prepare(&mut self, area: Rect, sizes: Arc<Vec<(f32, f32)>>, shape: u64, ids: &[Id], doc: &papermoth_core::Doc, ctx: &egui::Context) {
        let ppp = ctx.pixels_per_point() as f64;
        let now = ctx.input(|i| i.time);
        self.lay_out(sizes, shape);
        if self.area != area {
            let first = !self.started;
            let s = self.spot();
            let (old, scale) = (self.area, self.scale);
            self.area = area;
            self.started = true;
            if first {
                self.page = self.page.min(ids.len().saturating_sub(1));
                self.scale = self.fit();
            } else if !matches!(self.zoom, Zoom::At(_)) {
                self.scale = self.fit();
            }
            // When a strip opens or closes above, the page stays where it is.
            let still = !first && self.scale == scale && self.pending.is_none() && old.max == area.max && old.min.x == area.min.x && self.drop_down() == 0.;
            if still {
                self.pos.1 += (area.min.y - old.min.y) as f64;
            } else {
                self.go(s, false);
            }
            self.clamp();
        }
        if let Some(p) = self.pending {
            self.pending = None;
            self.go(p, false);
        }
        if let Some((a, b, t)) = self.glide {
            let f = ((now - t) / 0.16).clamp(0., 1.);
            let e = 1. - (1. - f).powi(3);
            self.pos = (a.0 + (b.0 - a.0) * e, a.1 + (b.1 - a.1) * e);
            if f >= 1. {
                self.glide = None;
            }
            ctx.request_repaint();
        }
        if self.fling != Vec2::ZERO {
            let dt = ctx.input(|i| i.stable_dt).min(0.05);
            let d = self.fling * dt;
            let was = self.pos;
            self.pos = (self.pos.0 - d.x as f64, self.pos.1 - d.y as f64);
            self.clamp();
            self.fling *= (-4.2 * dt).exp();
            if self.fling.length() < 12. || self.pos == was {
                self.fling = Vec2::ZERO;
            }
            ctx.request_repaint();
        }

        self.seen.clear();
        if self.rows() == 0 {
            return;
        }
        let down = self.drop_down();
        let (r0, r1) = if self.mode.flows() {
            (self.row_at(self.pos.1), self.row_at(self.pos.1 + area.height() as f64) + 1)
        } else {
            (self.row, self.row + 1)
        };
        let mut best = (0., self.page);
        for r in r0..r1.min(self.rows()) {
            for p in self.lay.rows[r] {
                if p == NONE {
                    continue;
                }
                let i = p as usize;
                let (x, y) = self.origin(i);
                let (w, h) = self.size_of(i);
                // Whole pixels, so that what is drawn stays sharp.
                let snap = |v: f64| (v * ppp).round() / ppp;
                let min = (snap(area.min.x as f64 + x - self.pos.0), snap(area.min.y as f64 + y - self.pos.1 + down));
                let rect = Rect::from_min_size(pos2(min.0 as f32, min.1 as f32), vec2((w * self.scale) as f32, (h * self.scale) as f32));
                let (w0, h0) = self.lay.sizes[i];
                let m = Affine::translate(min) * Affine::scale(self.scale) * turned(self.turn, w0 as f64, h0 as f64) * doc.page_matrix(ids[i]);
                self.seen.push(PageAt { index: i, id: ids[i], rect, m, scale: self.scale });
                // The page that fills most of the window is the current one.
                let v = rect.intersect(area);
                let part = (v.height().max(0.) / rect.height().min(area.height()).max(1.)) * (v.width() > 0.) as u8 as f32;
                if part > best.0 + 0.02 {
                    best = (part, i);
                }
            }
        }
        // Stay with the page asked for while it can be seen well enough.
        let own = self.seen.iter().find(|p| p.index == self.page).map_or(0., |p| {
            let v = p.rect.intersect(area);
            v.height().max(0.) / p.rect.height().min(area.height()).max(1.)
        });
        if own < best.0 * 0.6 || own <= 0. || (self.mode.pairs() && self.row_of(best.1) != self.row_of(self.page)) {
            self.page = best.1;
        }
    }

    pub fn page_under(&self, p: Pos2) -> Option<&PageAt> {
        self.seen.iter().find(|s| s.rect.contains(p))
    }
    /// The page under or closest to a point.
    pub fn page_near(&self, p: Pos2) -> Option<&PageAt> {
        self.seen.iter().min_by(|a, b| a.rect.distance_sq_to_pos(p).total_cmp(&b.rect.distance_sq_to_pos(p)))
    }
    pub fn at(&self, index: usize) -> Option<&PageAt> {
        self.seen.iter().find(|p| p.index == index)
    }
    /// Zooming is still going on.
    pub fn settling(&self, now: f64) -> bool {
        now - self.zoomed < 0.07
    }
}

fn keep_scale(v: &View, new: f64) -> f64 {
    // The scale before this change can be told from the pages last shown.
    v.seen.first().map_or(new, |p| p.scale)
}

/// What to leave out while something is being moved or edited.
fn paint_of(tab: &Tab, hide: &Arc<FxHashSet<Id>>) -> Paint {
    Paint { notes: !tab.hide_notes, hide: hide.clone(), layers: tab.layers.clone(), ..Default::default() }
}

fn look_of(s: &Shared) -> u8 {
    s.prefs.dark_pages as u8 | s.prefs.text.min(2) << 1
}

fn extra(tab: &Tab, hide: &FxHashSet<Id>) -> u64 {
    let mut h = tab.hide_notes as u64;
    for i in hide {
        h = h.wrapping_add((i.num as u64 + 7).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    }
    h
}

/// Draw one page: paper, shadow, and the parts that are ready; ask for the others.
#[allow(clippy::too_many_arguments)]
pub fn draw_page(tab: &Tab, s: &mut Shared, p: &egui::Painter, at: &PageAt, turn: u8, ready: bool, hide: &Arc<FxHashSet<Id>>, prio: i32) -> bool {
    let r = at.rect;
    let clip = p.clip_rect();
    let shown = r.intersect(clip);
    let paper = if s.prefs.dark_pages { Color32::from_rgb(30, 30, 30) } else { Color32::WHITE };
    // What is only made ready for later is not drawn: it may be the very page in sight.
    if prio >= 0 && shown.is_positive() {
        p.rect_filled(r.translate(vec2(2., 2.)), 0., Color32::from_black_alpha(if s.look.dark { 90 } else { 60 }));
        p.rect_filled(r, 0., paper);
    }
    let ppp = p.pixels_per_point();
    let scale = (at.scale * ppp as f64) as f32;
    let (pw, ph) = (r.width() * ppp, r.height() * ppp);
    let (rev, doc) = tab.drawn(at.id);
    let base = TileKey {
        tab: tab.id,
        page: at.id,
        rev,
        scale: scale.to_bits(),
        turn,
        x: 0,
        y: 0,
        look: look_of(s),
        extra: extra(tab, hide),
    };
    // Which parts can be seen, and a little more below.
    let near = if prio >= 0 { clip } else { clip.expand2(vec2(0., clip.height())) }.intersect(r);
    if !near.is_positive() {
        return true;
    }
    let (nx, ny) = (((pw.ceil() as u32).max(1)).div_ceil(TW), ((ph.ceil() as u32).max(1)).div_ceil(TH));
    let part = |v: f32, size: u32, n: u32| (((v * ppp) / size as f32).floor().max(0.) as u32).min(n - 1);
    let (x0, x1) = (part(near.min.x - r.min.x, TW, nx), part(near.max.x - r.min.x, TW, nx));
    let (y0, y1) = (part(near.min.y - r.min.y, TH, ny), part(near.max.y - r.min.y, TH, ny));
    let mut have = vec![];
    let mut missing = false;
    let mid = clip.center();
    let paint = paint_of(tab, hide);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let k = TileKey { x: x as u16, y: y as u16, ..base };
            let min = r.min + vec2((x * TW) as f32 / ppp, (y * TH) as f32 / ppp);
            let w = ((pw.ceil() as u32).max(1) - x * TW).min(TW);
            let h = ((ph.ceil() as u32).max(1) - y * TH).min(TH);
            if let Some(t) = s.tiles.get(&k) {
                if prio >= 0 {
                    have.push((Rect::from_min_size(min, vec2(w as f32, h as f32) / ppp), t));
                }
            } else {
                missing = true;
                if ready {
                    let c = Rect::from_min_size(min, vec2(w as f32, h as f32) / ppp).center();
                    let d = (c - mid).length() as i32 / 8;
                    s.jobs.push((prio - d.min(900), Job::Tile(Box::new(TileJob {
                        key: k,
                        doc: doc.clone(),
                        scale: scale as f64,
                        at: ((x * TW) as f64, (y * TH) as f64),
                        size: (w as u16, h as u16),
                        paint: paint.clone(),
                    }))));
                }
            }
        }
    }
    if prio < 0 {
        return !missing;
    }
    let inside = p.with_clip_rect(clip.intersect(r));
    let uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
    if missing {
        // Something older or of another size until the sharp parts arrive.
        for (k, t) in s.tiles.stand_ins(&base) {
            let f = at.scale as f32 / f32::from_bits(k.scale);
            let min = r.min + vec2(k.x as f32 * TW as f32, k.y as f32 * TH as f32) * f;
            let [w, h] = t.resolution();
            inside.image(t.id(), Rect::from_min_size(min, vec2(w as f32, h as f32) * f), uv, Color32::WHITE);
        }
    }
    for (rect, t) in have {
        inside.image(t.id(), rect, uv, Color32::WHITE);
    }
    let edge = if s.look.dark { Color32::from_black_alpha(160) } else { Color32::from_rgb(84, 90, 98) };
    p.rect_stroke(r.expand(0.5), 0., egui::Stroke::new(1. / ppp.max(1.), edge), egui::StrokeKind::Outside);
    !missing
}

/// A small picture of a whole page.
pub fn draw_small(tab: &Tab, s: &mut Shared, p: &egui::Painter, index: usize, r: Rect, prio: i32) {
    let id = tab.page_id(index);
    let ppp = p.pixels_per_point();
    let (w, _) = tab.doc.page_size(id);
    // Sizes in steps, so that a slightly different width reuses what is there.
    let px = ((r.width() * ppp / 16.).ceil() * 16.).max(16.);
    let scale = px / w as f32;
    let none = Arc::default();
    let k = TileKey {
        tab: tab.id,
        page: id,
        rev: tab.rev(id),
        scale: scale.to_bits(),
        turn: 0,
        x: 0,
        y: 0,
        look: look_of(s),
        extra: extra(tab, &none),
    };
    p.rect_filled(r.translate(vec2(1., 1.)), 0., Color32::from_black_alpha(50));
    p.rect_filled(r, 0., if s.prefs.dark_pages { Color32::from_rgb(30, 30, 30) } else { Color32::WHITE });
    let uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
    if let Some(t) = s.tiles.get(&k) {
        p.image(t.id(), r, uv, Color32::WHITE);
    } else {
        let ph = (r.height() / r.width() * px).ceil().clamp(1., 8000.);
        for (o, t) in s.tiles.stand_ins(&k) {
            let f = r.width() / px * scale / f32::from_bits(o.scale);
            let min = r.min + vec2(o.x as f32 * TW as f32, o.y as f32 * TH as f32) * f;
            let [w, h] = t.resolution();
            p.with_clip_rect(p.clip_rect().intersect(r)).image(t.id(), Rect::from_min_size(min, vec2(w as f32, h as f32) * f), uv, Color32::WHITE);
        }
        s.jobs.push((prio, Job::Tile(Box::new(TileJob {
            key: k,
            doc: tab.doc.clone(),
            scale: scale as f64,
            at: (0., 0.),
            size: (px as u16, ph as u16),
            paint: paint_of(tab, &none),
        }))));
    }
    p.rect_stroke(r, 0., egui::Stroke::new(1., Color32::from_gray(if s.look.dark { 20 } else { 120 })), egui::StrokeKind::Outside);
}

/// One view of a document with its scrollbars.
pub fn show(ui: &mut Ui, tab: &mut Tab, s: &mut Shared, which: usize) {
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let ctx = ui.ctx().clone();
    let now = ctx.input(|i| i.time);
    ui.painter().rect_filled(full, 0., if s.full_screen { Color32::BLACK } else { s.look.desk });
    let plain = s.reading_mode || s.full_screen;
    let bar = if plain { 0. } else { BAR };
    let mut area = Rect::from_min_max(full.min, full.max - vec2(bar, 0.));
    let sizes = tab.sizes();
    let ids = tab.doc.page_ids();
    let shape = tab.shape;
    // A bar at the bottom only when the page is wider than the window.
    let sideways = {
        let v = &tab.views[which];
        v.started && !plain && v.wide() > v.area.width() as f64 + 0.5
    };
    if sideways {
        area.max.y -= bar;
    }
    let doc = tab.doc.clone();
    tab.views[which].prepare(area, sizes, shape, &ids, &doc, &ctx);

    let resp = ui.interact(area, ui.scope_id().with(("view", tab.id, which)), Sense::click_and_drag());
    if resp.is_pointer_button_down_on() || resp.clicked() || resp.secondary_clicked() {
        tab.focus = which;
    }
    let inside = resp.contains_pointer();
    if inside {
        let (mut d, z, p) = ctx.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.hover_pos()));
        if z != 1.
            && let Some(p) = p
        {
            let v = &mut tab.views[which];
            v.zoom_by(v.scale * z as f64, p, now);
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        } else if d != Vec2::ZERO {
            if ctx.input(|i| i.modifiers.shift) && d.x == 0. {
                d = vec2(d.y, 0.);
            }
            tab.views[which].fling = Vec2::ZERO;
            tab.views[which].scroll(d, now);
            ctx.request_repaint();
        }
    }

    let painter = ui.painter_at(area);
    let hide = Arc::new(tab.act.hidden(&tab.sel));
    let v = &tab.views[which];
    let (seen, turn, ready) = (v.seen.clone(), v.turn, !v.settling(now));
    if !ready {
        ctx.request_repaint_after(std::time::Duration::from_millis(80));
    }
    s.complete.clear();
    for p in &seen {
        if draw_page(tab, s, &painter, p, turn, ready, &hide, 10_000) {
            s.complete.insert(p.id);
        }
        if tab.has_text(p.id).is_none() {
            s.jobs.push((5_000, Job::Text { tab: tab.id, page: p.id, rev: tab.rev(p.id), doc: tab.doc.clone(), off: tab.off.clone() }));
        }
    }
    // The next pages, before they are needed.
    if ready && !seen.is_empty() {
        for (p, prio) in tab.views[which].next_to(&ids, &doc) {
            draw_page(tab, s, &painter, &p, turn, true, &hide, prio);
        }
    }
    crate::act::view(ui, tab, s, which, &resp, &painter);

    if !plain {
        let v = &tab.views[which];
        let marks: Vec<(f32, bool)> = if tab.find.open || tab.panel == Some(crate::command::Panel::Search) {
            tab.find.hits.iter().map(|(p, _)| (v.along(*p), tab.find.at.as_ref().is_some_and(|a| a.0 == *p))).collect()
        } else {
            vec![]
        };
        let name = {
            let i = tab.page();
            let n = tab.page_name(i);
            let all = ids.len();
            if n == (i + 1).to_string() { format!("Page {n} of {all}") } else { format!("Page {n} ({} of {all})", i + 1) }
        };
        let v = &mut tab.views[which];
        let track = Rect::from_min_max(pos2(area.max.x, full.min.y), pos2(full.max.x, area.max.y));
        if v.mode.flows() {
            let tall = v.tall();
            scrollbar(ui, s, track, true, tall, area.height() as f64, &mut v.pos.1, &marks, &name, ("v", tab.id, which));
        } else {
            // The bar runs over all pages, as each of them stands alone.
            let (rows, h) = (v.rows() as f64, area.height() as f64);
            let mut at = v.row as f64 * h + v.pos.1 / (v.tall() - h).max(1.) * h * 0.999;
            let was = at;
            scrollbar(ui, s, track, true, (rows * h).max(h), h, &mut at, &marks, &name, ("v", tab.id, which));
            if (at - was).abs() > 0.5 {
                let r = ((at / h).round() as usize).min(v.rows() - 1);
                if r != v.row {
                    let p = v.first_of(r);
                    v.go_page(p, false);
                }
            }
        }
        if sideways {
            let track = Rect::from_min_max(pos2(full.min.x, area.max.y), pos2(area.max.x, full.max.y));
            let wide = v.wide();
            scrollbar(ui, s, track, false, wide, area.width() as f64, &mut v.pos.0, &[], "", ("h", tab.id, which));
            ui.painter().rect_filled(Rect::from_min_max(area.max, full.max), 0., s.look.strip);
        }
        v.clamp();
    }
}

impl View {
    /// Pages just out of sight, in the direction of reading first.
    fn next_to(&self, ids: &[Id], doc: &papermoth_core::Doc) -> Vec<(PageAt, i32)> {
        let mut out = vec![];
        let (Some(a), Some(b)) = (self.seen.first(), self.seen.last()) else { return out };
        let mut add = |i: usize, prio: i32| {
            let (w, h) = self.size_of(i);
            let (w0, h0) = self.lay.sizes[i];
            // Placed where it will stand, or just below when pages stand alone.
            let (x, y) = self.origin(i);
            let y = if self.mode.flows() { self.area.min.y as f64 + y - self.pos.1 } else { self.area.min.y as f64 };
            let min = (self.area.min.x as f64 + x - self.pos.0, y);
            let rect = Rect::from_min_size(pos2(min.0 as f32, min.1 as f32), vec2((w * self.scale) as f32, (h * self.scale) as f32));
            let m = Affine::translate(min) * Affine::scale(self.scale) * turned(self.turn, w0 as f64, h0 as f64) * doc.page_matrix(ids[i]);
            out.push((PageAt { index: i, id: ids[i], rect, m, scale: self.scale }, prio));
        };
        let step = if self.mode.pairs() { 2 } else { 1 };
        for k in 1..=step {
            if b.index + k < ids.len() {
                add(b.index + k, -50 * k as i32);
            }
        }
        for k in 1..=step {
            if a.index >= k {
                add(a.index - k, -400 * k as i32);
            }
        }
        // The rest of a tall page that is partly in sight.
        out.push((*b, -20));
        out
    }
    /// How far down the whole document a page is, from 0 to 1.
    pub fn along(&self, page: usize) -> f32 {
        let r = self.row_of(page);
        if self.mode.flows() {
            ((self.row_top(r) + self.row_height(r) * self.scale * 0.5) / self.tall().max(1.)) as f32
        } else {
            (r as f32 + 0.5) / self.rows().max(1) as f32
        }
    }
}

/// A plain bar with a square handle. Marks show where words were found.
#[allow(clippy::too_many_arguments)]
fn scrollbar(
    ui: &mut Ui,
    s: &Shared,
    track: Rect,
    upright: bool,
    total: f64,
    window: f64,
    pos: &mut f64,
    marks: &[(f32, bool)],
    tip: &str,
    id: (&str, u64, usize),
) {
    let p = ui.painter().clone();
    let look = &s.look;
    p.rect_filled(track, 0., look.strip);
    if upright {
        theme::vline(&p, track.min.x, track.y_range(), look.edge.gamma_multiply(0.5));
    } else {
        theme::hline(&p, track.x_range(), track.min.y, look.edge.gamma_multiply(0.5));
    }
    let id = ui.scope_id().with(id);
    let r = ui.interact(track, id, Sense::click_and_drag());
    let len = if upright { track.height() } else { track.width() } as f64;
    let range = (total - window).max(0.);
    if range > 0.5 && len > 30. {
        let size = (window / total * len).clamp(26., len);
        let at = *pos / range * (len - size);
        let handle = |at: f64| {
            if upright {
                Rect::from_min_size(pos2(track.min.x + 2., track.min.y + at as f32), vec2(track.width() - 3., size as f32))
            } else {
                Rect::from_min_size(pos2(track.min.x + at as f32, track.min.y + 2.), vec2(size as f32, track.height() - 3.))
            }
        };
        let axis = |v: Pos2| if upright { v.y - track.min.y } else { v.x - track.min.x } as f64;
        let held = ui.data(|d| d.get_temp::<f64>(id));
        if let Some(m) = r.interact_pointer_pos() {
            if ui.input(|i| i.pointer.any_pressed()) && held.is_none() {
                if handle(at).expand(1.).contains(m) {
                    ui.data_mut(|d| d.insert_temp(id, axis(m) - at));
                } else if ui.input(|i| i.modifiers.alt || i.pointer.middle_down()) {
                    // Straight to that place.
                    *pos = ((axis(m) - size / 2.) / (len - size)).clamp(0., 1.) * range;
                    ui.data_mut(|d| d.insert_temp(id, size / 2.));
                } else {
                    *pos = (*pos + window * 0.9 * if axis(m) < at { -1. } else { 1. }).clamp(0., range);
                }
            } else if let Some(h) = held {
                *pos = ((axis(m) - h) / (len - size).max(1.)).clamp(0., 1.) * range;
                ui.ctx().request_repaint();
            }
        }
        if !ui.input(|i| i.pointer.any_down()) {
            ui.data_mut(|d| d.remove::<f64>(id));
        }
        let at = *pos / range * (len - size);
        let h = handle(at);
        let hot = held.is_some() || r.hover_pos().is_some_and(|m| h.contains(m));
        let mut last = f32::MIN;
        for (m, now) in marks {
            let y = track.min.y + m * track.height();
            // Thousands of them share a few hundred places.
            if !now && y - last < 1. {
                continue;
            }
            last = y;
            let c = if *now { Color32::from_rgb(220, 90, 0) } else { Color32::from_rgb(232, 178, 32) };
            p.rect_filled(Rect::from_min_size(pos2(track.min.x + 2., y - 1.), vec2(track.width() - 3., if *now { 3. } else { 2. })), 0., c);
        }
        let fill = if hot { look.hot } else { look.bar };
        let mesh = if upright {
            // Shaded across, like a round bar.
            let mut m = egui::Mesh::default();
            for (q, c) in [(h.left_top(), fill.0), (h.right_top(), fill.1), (h.right_bottom(), fill.1), (h.left_bottom(), fill.0)] {
                m.colored_vertex(q, c.gamma_multiply(if marks.is_empty() { 1. } else { 0.75 }));
            }
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            m
        } else {
            let mut m = egui::Mesh::default();
            for (q, c) in [(h.left_top(), fill.0), (h.right_top(), fill.0), (h.right_bottom(), fill.1), (h.left_bottom(), fill.1)] {
                m.colored_vertex(q, c);
            }
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            m
        };
        p.add(mesh);
        p.rect_stroke(h, 1., egui::Stroke::new(1., if hot { look.hot_edge } else { look.edge }), egui::StrokeKind::Inside);
        // Three small ridges to hold it by.
        let c = h.center();
        for d in [-3., 0., 3.] {
            if upright {
                theme::hline(&p, egui::Rangef::new(c.x - 2.5, c.x + 2.5), c.y + d, look.edge);
            } else {
                theme::vline(&p, c.x + d, egui::Rangef::new(c.y - 2.5, c.y + 2.5), look.edge);
            }
        }
        if held.is_some() && !tip.is_empty() {
            let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, id));
            let g = p.layout_no_wrap(tip.into(), egui::FontId::proportional(12.5), look.text);
            let r = Rect::from_min_size(pos2(track.min.x - g.size().x - 22., h.center().y - 12.), g.size() + vec2(14., 8.));
            p.rect(r, 2., look.panel, egui::Stroke::new(1., look.edge), egui::StrokeKind::Inside);
            p.galley(r.min + vec2(7., 4.), g, look.text);
        }
    }
}

/// Measures along the top and the left of the pages. Returns what is left for them.
pub fn rulers(ui: &mut Ui, s: &mut Shared, tab: &Tab, r: Rect) -> Rect {
    const W: f32 = 18.;
    let p = ui.painter_at(r);
    let look = &s.look;
    let v = &tab.views[tab.focus.min(tab.views.len() - 1)];
    let (top, left) = (Rect::from_min_size(r.min, vec2(r.width(), W)), Rect::from_min_size(r.min, vec2(W, r.height())));
    p.rect_filled(top, 0., look.field);
    p.rect_filled(left, 0., look.field);
    let m = ui.input(|i| i.pointer.hover_pos()).filter(|m| r.contains(*m));
    if let Some(at) = v.seen.iter().find(|a| a.index == v.page).or(v.seen.first()) {
        let u = s.prefs.unit;
        // Marks far enough apart to be told from each other.
        let one = u.points() * at.scale;
        let steps: &[f64] = match u {
            crate::prefs::Unit::Mm => &[1., 5., 10., 50., 100.],
            crate::prefs::Unit::Inch => &[0.125, 0.25, 0.5, 1., 2., 5.],
            crate::prefs::Unit::Point => &[1., 10., 50., 100., 500.],
        };
        let small = steps.iter().copied().find(|k| k * one >= 5.).unwrap_or(steps[steps.len() - 1]);
        let big = steps.iter().copied().find(|k| k * one >= 44.).unwrap_or(steps[steps.len() - 1]);
        for (across, start, len, band) in [(true, at.rect.min.x, at.rect.width(), top), (false, at.rect.min.y, at.rect.height(), left)] {
            let n = (len as f64 / one / small).ceil() as usize;
            for i in 0..=n.min(4000) {
                let k = i as f64 * small;
                let q = start + (k * one) as f32;
                let whole = (k / big - (k / big).round()).abs() < 1e-6;
                let l = if whole { W } else { 5. };
                if across {
                    if q > left.max.x && q < r.max.x {
                        vline(&p, q.round(), egui::Rangef::new(band.max.y - l, band.max.y), look.weak.gamma_multiply(0.6));
                        if whole {
                            p.text(pos2(q + 3., band.min.y + 1.), Align2::LEFT_TOP, trim(k), kit::font(9.), look.weak);
                        }
                    }
                } else if q > top.max.y && q < r.max.y {
                    hline(&p, egui::Rangef::new(band.max.x - l, band.max.x), q.round(), look.weak.gamma_multiply(0.6));
                    if whole {
                        p.text(pos2(band.min.x + 1., q + 2.), Align2::LEFT_TOP, trim(k), kit::font(9.), look.weak);
                    }
                }
            }
        }
        if let Some(m) = m {
            vline(&p, m.x, top.y_range(), look.accent);
            hline(&p, left.x_range(), m.y, look.accent);
        }
    }
    p.rect_filled(Rect::from_min_size(r.min, vec2(W, W)), 0., look.panel);
    hline(&p, r.x_range(), top.max.y, look.edge);
    vline(&p, left.max.x, r.y_range(), look.edge);
    Rect::from_min_max(r.min + vec2(W + 1., W + 1.), r.max)
}
fn trim(k: f64) -> String {
    let t = format!("{k:.3}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}
