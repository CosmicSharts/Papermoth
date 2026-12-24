//! Writing and showing words in any script, also from right to left. The window toolkit cannot
//! do that, so the words are laid out and drawn by the document engine.

use crate::kit;
use egui::{Color32, Event, ImeEvent, Key, Pos2, Rect, Vec2, pos2, vec2};
use kurbo::Affine;
use papermoth_core::draw::{Pen, Rgb};
use papermoth_core::fonts::{Align, Font, Laid};
use papermoth_core::render::{Paint, Painter, Tile};
use papermoth_core::script::{is_mark, is_rtl};
use papermoth_core::{Doc, Id};
use rustc_hash::{FxHashMap, FxHasher};
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// Pictures of words, kept while they are in use.
pub struct Words {
    painter: Painter,
    doc: Doc,
    page: Id,
    map: FxHashMap<u64, (egui::TextureHandle, Vec2, u64)>,
    clock: u64,
}

impl Default for Words {
    fn default() -> Self {
        let mut doc = Doc::blank();
        let page = doc.insert_blank(0, 100., 100.);
        Self { painter: Painter::new(), doc, page, map: Default::default(), clock: 0 }
    }
}

impl Words {
    /// Draw laid out words. `m` leads from the top left of the words, y going down, to pixels.
    pub fn picture(&mut self, l: &Laid, text: &str, color: Rgb, ascent: f64, m: Affine, w: u16, h: u16) -> Tile {
        let d = &mut self.doc;
        let mut pen = Pen::new();
        // Letters may reach out of their box; the page is bigger so that nothing is lost.
        const M: f64 = 40.;
        let (pw, ph) = (if l.width.is_finite() { l.width } else { l.widest() } + 2. * M, l.height() + 2. * M);
        pen.fill(color);
        pen.text(d, l, text, M, ph - M - l.size * ascent);
        let res = pen.resources();
        d.edit(self.page, |x| {
            x.set("Resources", res);
            x.set("MediaBox", kurbo::Rect::new(0., 0., pw, ph));
            x.remove("CropBox");
        });
        d.set_page_content(self.page, &pen.out);
        let paint = Paint { page: true, notes: false, paper: false, ..Default::default() };
        self.painter.draw(d, self.page, m * Affine::translate((-M, -M)), w, h, &paint)
    }

    /// Words on one or more lines as a texture in window units. A single line is as wide as its
    /// words and ends in dots when they need more than `width`; of several lines, those that run
    /// from right to left begin at the right.
    #[allow(clippy::too_many_arguments)]
    pub fn get(&mut self, ctx: &egui::Context, text: &str, bold: bool, size: f32, width: f32, rows: usize, color: Color32) -> (egui::TextureId, Vec2) {
        let ppp = ctx.pixels_per_point();
        let mut h = FxHasher::default();
        (text, bold, size.to_bits(), width.to_bits(), rows, color, ppp.to_bits()).hash(&mut h);
        let k = h.finish();
        self.clock += 1;
        let clock = self.clock;
        if let Some(t) = self.map.get_mut(&k) {
            t.2 = clock;
            return (t.0.id(), t.1);
        }
        let font = Font::pick(FACE, bold, false);
        let set = |t: &str, w: f64| Laid::new(t, &font, size as f64, w, Align::Left, 1.25);
        let mut line: String;
        let mut text = text;
        let mut l = if rows <= 1 {
            if text.contains(['\n', '\r']) {
                line = text.replace(['\n', '\r'], " ");
                text = &line;
            }
            let mut l = set(text, f64::INFINITY);
            if l.widest() > width as f64 {
                // The longest beginning that leaves room for the dots.
                let ends: Vec<usize> = text.char_indices().map(|c| c.0).collect();
                let cut = |n: usize| format!("{}…", text[..ends[n]].trim_end());
                let n = ends.iter().enumerate().skip(1).map(|e| e.0).collect::<Vec<_>>().partition_point(|n| set(&cut(*n), f64::INFINITY).widest() <= width as f64);
                line = cut(n.min(ends.len().saturating_sub(1)));
                text = &line;
                l = set(text, f64::INFINITY);
            }
            l
        } else {
            set(text, width as f64)
        };
        l.rows.truncate(rows.max(1));
        let right = rows > 1 && l.rows.iter().any(|r| r.rtl);
        let sz = vec2(if right { width } else { (l.widest() as f32 + 2.).min(width) }, l.height() as f32 + 2.);
        let px = |v: f32| (v * ppp).ceil().clamp(1., 8000.) as u16;
        let c = [color.r(), color.g(), color.b()].map(|v| v as f32 / 255.);
        let t = self.picture(&l, text, c, font.ascent().min(1.), Affine::scale(ppp as f64), px(sz.x), px(sz.y));
        let img = crate::service::image(t, false);
        let tex = ctx.load_texture("words", img, egui::TextureOptions::LINEAR);
        if self.map.len() > 600 {
            let old = clock.saturating_sub(400);
            self.map.retain(|_, v| v.2 > old);
        }
        let id = tex.id();
        self.map.insert(k, (tex, sz, clock));
        (id, sz)
    }
}

/// The face for words in the window, when they are drawn by the document engine.
pub const FACE: &str = if cfg!(target_os = "macos") {
    "Lucida Grande"
} else if cfg!(windows) {
    "Segoe UI"
} else {
    "DejaVu Sans"
};

/// Whether the toolkit would show these words in the wrong order.
pub fn needs_us(t: &str) -> bool {
    t.chars().any(is_rtl)
}

/// Words being written: text, caret, what is chosen, and the way back.
#[derive(Clone, Default, Debug)]
pub struct Writing {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
    goal: Option<f64>,
    past: Vec<(String, usize)>,
    ahead: Vec<(String, usize)>,
    /// Letters typed in a row make one step.
    run: bool,
    /// What an input method shows before it is final.
    pre: Option<Range<usize>>,
    /// Since when the caret has been shown, so that it blinks from the last key press.
    pub since: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Out {
    Nothing,
    Changed,
    /// Enter in a single line, or Cmd+Enter.
    Done,
    Cancel,
    Next,
    Back,
}

/// What may be written.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub multi: bool,
    pub max: Option<usize>,
}

/// Words set in lines, whoever sets them.
pub trait Lines {
    /// Where the caret stands: from the left, and the line.
    fn caret(&self, text: &str, at: usize) -> (f64, usize);
    fn hit_row(&self, text: &str, x: f64, row: usize) -> usize;
    fn count(&self) -> usize;
    /// The words of a line, and whether they run from right to left.
    fn row(&self, row: usize) -> Option<(Range<usize>, bool)>;
}
impl Lines for Laid {
    fn caret(&self, text: &str, at: usize) -> (f64, usize) {
        Laid::caret(self, text, at)
    }
    fn hit_row(&self, text: &str, x: f64, row: usize) -> usize {
        self.hit(text, x, (row as f64 + 0.5) * self.lead)
    }
    fn count(&self) -> usize {
        self.rows.len()
    }
    fn row(&self, row: usize) -> Option<(Range<usize>, bool)> {
        self.rows.get(row).map(|r| (r.text.clone(), r.rtl))
    }
}

impl Writing {
    pub fn new(text: &str) -> Self {
        let n = text.len();
        Self { text: text.into(), caret: n, anchor: n, ..Default::default() }
    }
    pub fn chosen(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }
    /// The next place a caret can stand: signs that sit on a letter go with it.
    fn step(&self, at: usize, on: bool) -> usize {
        if on {
            let mut it = self.text[at..].char_indices();
            it.next();
            it.find(|c| !joined(c.1)).map_or(self.text.len(), |c| at + c.0)
        } else {
            let mut p = at;
            while p > 0 {
                let c = self.text[..p].chars().next_back().unwrap();
                p -= c.len_utf8();
                if !joined(c) {
                    break;
                }
            }
            p
        }
    }
    fn word(&self, at: usize, on: bool) -> usize {
        let is = |c: char| c.is_alphanumeric() || is_mark(c) || c == '\'' || c == '’';
        let mut p = at;
        if on {
            let mut it = self.text[at..].chars().peekable();
            while it.peek().is_some_and(|c| !is(*c)) {
                p += it.next().unwrap().len_utf8();
            }
            while it.peek().is_some_and(|c| is(*c)) {
                p += it.next().unwrap().len_utf8();
            }
        } else {
            let mut it = self.text[..at].chars().rev().peekable();
            while it.peek().is_some_and(|c| !is(*c)) {
                p -= it.next().unwrap().len_utf8();
            }
            while it.peek().is_some_and(|c| is(*c)) {
                p -= it.next().unwrap().len_utf8();
            }
        }
        p
    }
    pub fn choose_word(&mut self, at: usize) {
        let a = self.word(self.step_in(at), false);
        let b = self.word(a, true);
        self.anchor = a;
        self.caret = b.max(a);
    }
    fn step_in(&self, at: usize) -> usize {
        // Clicking in front of a word means that word.
        self.text[at..].chars().next().filter(|c| c.is_alphanumeric()).map_or(at, |c| at + c.len_utf8())
    }
    fn mark(&mut self, run: bool) {
        if !(run && self.run) {
            self.past.push((self.text.clone(), self.caret));
            if self.past.len() > 300 {
                self.past.remove(0);
            }
            self.ahead.clear();
        }
        self.run = run;
    }
    pub fn put(&mut self, new: &str) {
        let r = self.chosen();
        self.text.replace_range(r.clone(), new);
        self.caret = r.start + new.len();
        self.anchor = self.caret;
    }

    /// Take the keys pressed since the last picture of the window.
    pub fn keys(&mut self, ui: &egui::Ui, l: &dyn Lines, rules: Rules) -> Out {
        let events = ui.input(|i| i.events.clone());
        let now = ui.input(|i| i.time);
        let mac = cfg!(target_os = "macos");
        let mut out = Out::Nothing;
        let before = self.text.clone();
        for e in events {
            match e {
                Event::Text(t) if !ui.input(|i| i.modifiers.command) || !mac => {
                    let t: String = t.chars().filter(|c| !c.is_control()).collect();
                    if !t.is_empty() {
                        self.mark(!t.contains(' '));
                        self.pre = None;
                        self.insert(&t, rules);
                    }
                }
                Event::Paste(t) => {
                    self.mark(false);
                    let t = t.replace("\r\n", "\n").replace('\r', "\n");
                    let t = if rules.multi { t } else { t.replace('\n', " ") };
                    self.insert(&t, rules);
                }
                Event::Copy | Event::Cut => {
                    let r = self.chosen();
                    if !r.is_empty() {
                        ui.ctx().copy_text(self.text[r].to_string());
                        if matches!(e, Event::Cut) {
                            self.mark(false);
                            self.put("");
                        }
                    }
                }
                Event::Ime(ImeEvent::Preedit { text, .. }) => {
                    if let Some(r) = self.pre.take() {
                        self.anchor = r.start.min(self.text.len());
                        self.caret = r.end.min(self.text.len());
                    } else if !text.is_empty() {
                        self.mark(false);
                    }
                    if !text.is_empty() || self.caret != self.anchor {
                        let a = self.chosen().start;
                        self.put(&text);
                        self.pre = (!text.is_empty()).then_some(a..a + text.len());
                    }
                }
                Event::Ime(ImeEvent::Commit(t)) => {
                    if let Some(r) = self.pre.take() {
                        self.anchor = r.start.min(self.text.len());
                        self.caret = r.end.min(self.text.len());
                    } else {
                        self.mark(false);
                    }
                    self.insert(&t, rules);
                }
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    self.since = now;
                    let by_word = if mac { m.alt } else { m.command };
                    let to_end = mac && m.command;
                    let row = l.caret(&self.text, self.caret).1;
                    let (line, rtl) = l.row(row).unwrap_or((0..self.text.len(), false));
                    let mut go = None;
                    match key {
                        Key::ArrowLeft | Key::ArrowRight => {
                            let on = (key == Key::ArrowRight) != rtl;
                            let r = self.chosen();
                            go = Some(if to_end {
                                if on { line.end } else { line.start }
                            } else if by_word {
                                self.word(self.caret, on)
                            } else if !r.is_empty() && !m.shift {
                                if on { r.end } else { r.start }
                            } else {
                                self.step(self.caret, on)
                            });
                        }
                        Key::ArrowUp | Key::ArrowDown if to_end => {
                            go = Some(if key == Key::ArrowUp { 0 } else { self.text.len() });
                        }
                        Key::ArrowUp | Key::ArrowDown => {
                            let (x, row) = l.caret(&self.text, self.caret);
                            let x = self.goal.unwrap_or(x);
                            let to = if key == Key::ArrowUp { row as isize - 1 } else { row as isize + 1 };
                            go = Some(if to < 0 {
                                0
                            } else if to as usize >= l.count() {
                                self.text.len()
                            } else {
                                l.hit_row(&self.text, x, to as usize)
                            });
                            self.caret = go.unwrap();
                            if !m.shift {
                                self.anchor = self.caret;
                            }
                            self.goal = Some(x);
                            self.run = false;
                            continue;
                        }
                        Key::Home => go = Some(if m.command { 0 } else { line.start }),
                        Key::End => go = Some(if m.command { self.text.len() } else { line.end }),
                        Key::A if m.command => self.select_all(),
                        Key::Z if m.command && m.shift => self.back_or_on(false),
                        Key::Z if m.command => self.back_or_on(true),
                        Key::Y if m.command && !mac => self.back_or_on(false),
                        Key::Backspace | Key::Delete => {
                            self.mark(true);
                            if self.chosen().is_empty() {
                                let on = key == Key::Delete;
                                self.anchor = if to_end && !on {
                                    line.start
                                } else if by_word {
                                    self.word(self.caret, on)
                                } else if on {
                                    self.step(self.caret, true)
                                } else {
                                    // Going back takes one sign at a time, also those above letters.
                                    self.text[..self.caret].char_indices().next_back().map_or(0, |c| c.0)
                                };
                            }
                            self.put("");
                        }
                        Key::Enter if rules.multi && !m.command => {
                            self.mark(false);
                            self.insert("\n", rules);
                        }
                        Key::Enter => out = Out::Done,
                        Key::Escape => out = Out::Cancel,
                        Key::Tab => out = if m.shift { Out::Back } else { Out::Next },
                        _ => {}
                    }
                    if let Some(g) = go {
                        self.caret = g;
                        if !m.shift {
                            self.anchor = g;
                        }
                        self.run = false;
                    }
                    self.goal = None;
                }
                _ => {}
            }
        }
        if out == Out::Nothing && self.text != before {
            self.since = now;
            self.goal = None;
            out = Out::Changed;
        }
        out
    }
    fn back_or_on(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.past, &mut self.ahead) } else { (&mut self.ahead, &mut self.past) };
        if let Some((t, c)) = from.pop() {
            to.push((std::mem::replace(&mut self.text, t), self.caret));
            self.caret = c.min(self.text.len());
            self.anchor = self.caret;
        }
        self.run = false;
    }
    fn insert(&mut self, t: &str, rules: Rules) {
        let mut t = t.to_string();
        if let Some(m) = rules.max {
            let have = self.text.chars().count() - self.text[self.chosen()].chars().count();
            t = t.chars().take(m.saturating_sub(have)).collect();
        }
        self.put(&t);
    }
    /// Choose with the pointer.
    pub fn point(&mut self, at: usize, more: bool, now: f64) {
        self.caret = at;
        if !more {
            self.anchor = at;
        }
        self.since = now;
        self.goal = None;
        self.run = false;
    }
    /// Whether the caret is shown at this moment of its blinking.
    pub fn blink(&self, ctx: &egui::Context) -> bool {
        let t = ctx.input(|i| i.time) - self.since;
        ctx.request_repaint_after(std::time::Duration::from_millis(265));
        (t * 1.9) as i64 % 2 == 0
    }
}

fn joined(c: char) -> bool {
    is_mark(c) || matches!(c, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}')
}

/// Tell the system where words are being written, so that input methods open there.
pub fn writing_at(ui: &egui::Ui, area: Rect, caret: Rect) {
    ui.output_mut(|o| {
        o.ime = Some(egui::output::IMEOutput {
            purpose: Default::default(),
            rect: area,
            cursor_rect: caret,
            should_interrupt_composition: false,
        });
        o.mutable_text_under_cursor = true;
    });
}

/// Keep keys such as Tab and the arrows for the place where words are written.
pub fn hold_keys(ui: &egui::Ui, id: egui::Id) {
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
    });
}

/// A field in a dialog or panel for words in any script. Returns the response, whether the
/// words changed, and what ended the writing.
#[allow(clippy::too_many_arguments)]
pub fn field(ui: &mut egui::Ui, s: &mut crate::app::Shared, id: egui::Id, text: &mut String, width: f32, rows: usize, hint: &str, bold: bool) -> (egui::Response, Out) {
    let size = 12.5f64;
    let font = Font::pick(FACE, bold, false);
    let mut w = ui.data_mut(|d| d.get_temp::<Writing>(id)).unwrap_or_else(|| Writing::new(text));
    if w.text != *text {
        w = Writing::new(text);
    }
    let pad = vec2(5., 3.);
    let multi = rows > 1;
    let room = if multi { (width - 2. * pad.x - if rows > 1 { 2. } else { 0. }) as f64 } else { f64::INFINITY };
    let mut l = Laid::new(&w.text, &font, size, room, Align::Left, 1.25);
    let n = if multi { l.rows.len().max(rows) } else { 1 };
    let h = (n as f64 * l.lead) as f32 + 2. * pad.y;
    let (rect, _) = ui.allocate_exact_size(vec2(width, h), egui::Sense::hover());
    let r = ui.interact(rect, id, egui::Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Text);
    let now = ui.input(|i| i.time);
    if r.is_pointer_button_down_on() && !r.has_focus() {
        r.request_focus();
    }
    let on = r.has_focus();
    let mut out = Out::Nothing;
    if on {
        hold_keys(ui, id);
        if r.gained_focus() && !ui.input(|i| i.pointer.any_down()) {
            w.select_all();
        }
        out = w.keys(ui, &l, Rules { multi, max: None });
        if *text != w.text {
            *text = w.text.clone();
            l = Laid::new(&w.text, &font, size, room, Align::Left, 1.25);
        }
    }
    // Long single lines slide so that the caret stays in sight.
    let (cx, crow) = l.caret(&w.text, w.caret);
    let inner = rect.shrink2(pad);
    let slide = if multi { 0. } else { (cx as f32 - inner.width() + 2.).max(0.) };
    let wide = l.widest() as f32;
    let start = if !multi && l.rows.iter().any(|r| r.rtl) && wide < inner.width() { inner.width() - wide } else { -slide };
    let origin = inner.min + vec2(start, 0.);
    if let Some(m) = r.interact_pointer_pos() {
        let p = m - origin;
        let at = l.hit(&w.text, p.x as f64, p.y as f64);
        if ui.input(|i| i.pointer.primary_pressed()) {
            w.point(at, ui.input(|i| i.modifiers.shift), now);
        } else if r.dragged() {
            w.point(at, true, now);
        }
        if r.double_clicked() {
            w.choose_word(at);
        } else if r.triple_clicked() {
            w.select_all();
        }
    }
    let v = ui.visuals();
    let stroke = if on { v.widgets.active.bg_stroke } else { v.widgets.inactive.bg_stroke };
    let p = ui.painter_at(rect);
    p.rect(rect, 2., v.extreme_bg_color, stroke, egui::StrokeKind::Inside);
    let p = ui.painter_at(rect.shrink(1.));
    if on {
        for (a, b, row) in l.spans(&w.text, w.chosen()) {
            let y = row as f64 * l.lead;
            let q = Rect::from_min_max(origin + vec2(a as f32, y as f32), origin + vec2(b as f32, (y + l.lead) as f32));
            p.rect_filled(q, 0., s.look.pick);
        }
    }
    if w.text.is_empty() {
        p.text(inner.left_top(), egui::Align2::LEFT_TOP, hint, kit::font(12.5), s.look.weak);
    } else {
        let ppp = ui.ctx().pixels_per_point();
        let mut h = FxHasher::default();
        (&w.text, width.to_bits(), bold, s.look.dark, ppp.to_bits(), slide.to_bits(), start.to_bits()).hash(&mut h);
        let key = h.finish();
        let have = ui.data(|d| d.get_temp::<(u64, egui::TextureHandle)>(id));
        let tex = match have {
            Some((k, t)) if k == key => t,
            _ => {
                let c = [s.look.text.r(), s.look.text.g(), s.look.text.b()].map(|v| v as f32 / 255.);
                let px = |v: f32| (v * ppp).round().clamp(1., 8000.) as u16;
                let m = Affine::scale(ppp as f64) * Affine::translate((start as f64, 0.));
                let (tw, th) = (px(inner.width()), px(inner.height() + 2.));
                let t = s.words.borrow_mut().picture(&l, &w.text, c, font.ascent().min(1.), m, tw, th);
                let t = ui.ctx().load_texture("field", crate::service::image(t, false), egui::TextureOptions::LINEAR);
                ui.data_mut(|d| d.insert_temp(id, (key, t.clone())));
                t
            }
        };
        let q = Rect::from_min_size(inner.min, tex.resolution_vec2() / ppp);
        p.image(tex.id(), q, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), Color32::WHITE);
    }
    if on {
        let c = origin + vec2(cx as f32, (crow as f64 * l.lead) as f32);
        let bar = Rect::from_min_size(c, vec2(1.2, l.lead as f32));
        if w.blink(ui.ctx()) {
            p.rect_filled(bar, 0., s.look.text);
        }
        writing_at(ui, rect, bar);
    }
    ui.data_mut(|d| d.insert_temp(id, w));
    (r, out)
}
