//! Turning pages into pixels.

use crate::content::{self, Scene, Wanted};
use crate::doc::Doc;
use crate::obj::Id;
use crate::text::PageText;
use hayro::vello_cpu::{self, Pixmap, RasterizerSettings, RenderContext, TargetInit};
use hayro::pictures::Pictures;
use hayro::{RenderCache, RenderSettings, render_into};
use hayro_font::{CharCode, FontCache, FontGlyph};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::{InterpreterSettings, RenderContent};
use hayro_syntax::object::ObjectIdentifier;
use hayro_syntax::page::Page;
use hayro_syntax::xref::XRef;
use kurbo::Affine;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::{Arc, LazyLock};

/// A picture of part of a page: premultiplied RGBA, rows from the top.
#[derive(Clone)]
pub struct Tile {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

/// What to draw.
#[derive(Clone)]
pub struct Paint {
    pub page: bool,
    pub notes: bool,
    /// Annotations left out (while they are being dragged, for example).
    pub hide: Arc<FxHashSet<Id>>,
    /// Draw only this annotation.
    pub only: Option<Id>,
    /// Layers switched on or off by hand.
    pub layers: Arc<FxHashMap<Id, bool>>,
    /// White paper, or nothing behind the page.
    pub paper: bool,
    /// Light and dark of the picture will be swapped: photos are drawn so that they come out as
    /// they are.
    pub keep_photos: bool,
    /// How much stronger than their shapes letters are drawn, from 0 to 1: for screens.
    pub weight: f32,
}

impl Default for Paint {
    fn default() -> Self {
        Self {
            page: true,
            notes: true,
            hide: Default::default(),
            only: None,
            layers: Default::default(),
            paper: true,
            keep_photos: false,
            weight: 0.,
        }
    }
}

/// Text whose font is not in the file is drawn with a font of the computer. Drawing and reading
/// share what they remember about fonts, so both have to ask in the same way.
fn settings() -> InterpreterSettings {
    InterpreterSettings { font_resolver: crate::fonts::resolver(), ..Default::default() }
}

/// What is remembered about one file.
struct Memory {
    file: usize,
    // Order matters: the first two borrow from the documents in `keep`.
    pages: FxHashMap<(u64, Id), Box<Page<'static>>>,
    cache: RenderCache<'static>,
    fonts: FontCache<'static>,
    keep: Vec<Doc>,
}

/// Unpacked pictures of all open files, for all threads.
pub(crate) static PICTURES: LazyLock<Arc<Pictures>> = LazyLock::new(|| Arc::new(Pictures::new(if cfg!(target_arch = "wasm32") { 128 << 20 } else { 384 << 20 })));

/// Draws pages, remembering fonts and glyphs between calls. One per thread.
///
/// Objects are remembered by number, so each file has a memory of its own.
#[derive(Default)]
pub struct Painter {
    files: Vec<Memory>,
    /// Pictures as files of their own, by the state of the document and their number. A logo is on
    /// every page, and packing it anew each time would take long.
    packed: Vec<((u64, Id), Arc<Vec<u8>>)>,
}

impl Painter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget everything remembered.
    pub fn clear(&mut self) {
        self.files.clear();
        self.packed.clear();
    }

    /// A picture as a file of its own. The last ones are remembered.
    pub fn kept_file(&mut self, doc: &Doc, id: Id) -> Option<Arc<Vec<u8>>> {
        let key = (doc.rev(), id);
        if let Some(i) = self.packed.iter().position(|p| p.0 == key) {
            let p = self.packed.remove(i);
            self.packed.push(p);
            return self.packed.last().map(|p| p.1.clone());
        }
        let b = Arc::new(crate::layout::picture_file(doc, self, id)?);
        self.packed.push((key, b.clone()));
        while self.packed.len() > 24 || self.packed.len() > 1 && self.packed.iter().map(|p| p.1.len()).sum::<usize>() > 48 << 20 {
            self.packed.remove(0);
        }
        Some(b)
    }

    /// The memory for this document's file, and the page to draw.
    fn page(&mut self, doc: &Doc, id: Id) -> Option<(&'static Page<'static>, &RenderCache<'static>, &FontCache<'static>)> {
        let file = Arc::as_ptr(&doc.base) as usize;
        match self.files.iter().position(|m| m.file == file) {
            Some(i) => {
                let m = self.files.remove(i);
                if m.keep.len() <= 60 && m.pages.len() <= 300 {
                    self.files.push(m);
                }
            }
            None if self.files.len() >= 6 => {
                self.files.remove(0);
            }
            None => {}
        }
        if self.files.last().is_none_or(|m| m.file != file) {
            self.files.push(Memory {
                file,
                pages: Default::default(),
                cache: RenderCache::new().with_pictures(doc.base.nr, PICTURES.clone()),
                fonts: FontCache::new(),
                keep: vec![],
            });
        }
        let m = self.files.last_mut()?;
        if !m.keep.iter().any(|d| d.rev() == doc.rev()) {
            // Clones share the table of a document only once it exists.
            doc.xref();
            m.keep.push(doc.clone());
        }
        let key = (doc.rev(), id);
        if !m.pages.contains_key(&key) {
            let doc = m.keep.iter().find(|d| d.rev() == doc.rev())?;
            // SAFETY: the table lives behind an `Arc` held by the clone in `keep`. Nothing that
            // borrows from it outlives that clone: `keep` only grows, and it is dropped after
            // `pages` and `cache`, being the last field.
            let xref: &'static XRef = unsafe { std::mem::transmute::<&XRef, &'static XRef>(doc.xref()) };
            m.pages.insert(key, Box::new(Page::load(xref, id.h())?));
        }
        let p: &Page<'static> = m.pages.get(&key)?;
        // SAFETY: the cache wants pages that live as long as what it holds. The page is boxed, so
        // it stays put, and it is only dropped together with the cache.
        let p = unsafe { std::mem::transmute::<&Page<'static>, &'static Page<'static>>(p) };
        Some((p, &m.cache, &m.fonts))
    }

    /// Draw the part of the page starting at pixel (`x`, `y`) when a point is `scale` pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn tile(
        &mut self,
        doc: &Doc,
        page: Id,
        scale: f64,
        x: f64,
        y: f64,
        w: u16,
        h: u16,
        paint: &Paint,
    ) -> Tile {
        self.draw(doc, page, Affine::translate((-x, -y)) * Affine::scale(scale), w, h, paint)
    }

    /// Draw with any transform from the page as seen (points, y down) to pixels.
    pub fn draw(&mut self, doc: &Doc, page: Id, m: Affine, w: u16, h: u16, paint: &Paint) -> Tile {
        let (w, h) = (w.max(1), h.max(1));
        let clear = if paint.paper {
            vello_cpu::color::palette::css::WHITE
        } else {
            vello_cpu::color::palette::css::TRANSPARENT
        };
        let mut pix = Pixmap::new(w, h);
        let mut ctx = RenderContext::new(w, h);
        if let Some((p, cache, _)) = self.page(doc, page) {
            let mut st = settings();
            st.render_content = RenderContent::empty();
            st.render_content.set(RenderContent::PAGE, paint.page && paint.only.is_none());
            st.render_content.set(RenderContent::ANNOTATIONS, paint.notes || paint.only.is_some());
            if let Some(o) = paint.only {
                st.annotation_filter = Some(Arc::new(move |i| i == Some(o.h())));
            } else if !paint.hide.is_empty() {
                let hide = paint.hide.clone();
                st.annotation_filter =
                    Some(Arc::new(move |i: Option<ObjectIdentifier>| i.is_none_or(|i| !hide.contains(&i.into()))));
            }
            if !paint.layers.is_empty() {
                st.layers = Some(Arc::new(paint.layers.iter().map(|(i, on)| (i.h(), *on)).collect()));
            }
            let t = m * doc.page_matrix(page);
            let turn_photos = paint.keep_photos.then(|| {
                let (w, h) = doc.page_size(page);
                m.determinant().abs() * w * h * 0.5
            });
            render_into(p, cache, &st, &RenderSettings { turn_photos, text_weight: paint.weight, ..Default::default() }, &mut ctx, t);
        }
        ctx.flush();
        ctx.render_with(
            &mut pix,
            &mut vello_cpu::Resources::default(),
            RasterizerSettings { target_init: TargetInit::Clear(clear), ..Default::default() },
        );
        Tile { w: w as usize, h: h as usize, rgba: pix.data_as_u8_slice().to_vec() }
    }

    /// The whole page at a scale.
    pub fn whole(&mut self, doc: &Doc, page: Id, scale: f64, paint: &Paint) -> Tile {
        let (w, h) = doc.page_size(page);
        let px = |v: f64| (v * scale).round().clamp(1., 32000.) as u16;
        self.tile(doc, page, scale, 0., 0., px(w), px(h), paint)
    }

    /// Everything the page draws: letters, and with `items` pictures and shapes too.
    pub fn scene(&mut self, doc: &Doc, page: Id, items: bool, off: &FxHashSet<Id>) -> Scene {
        let want = Wanted { items, off: off.iter().map(|i| i.h()).collect() };
        match self.page(doc, page) {
            Some((p, _, fonts)) => content::read_page(p, fonts, &settings(), &want),
            None => Scene::default(),
        }
    }

    /// The letters a font of the document can write, with the code and width of each.
    pub(crate) fn font_letters(&mut self, doc: &Doc, page: Id, font: Id) -> Vec<(char, (u32, u8, f64))> {
        let Some((p, _, fonts)) = self.page(doc, page) else { return vec![] };
        let st = settings();
        let Some(d) = p.xref().get::<hayro_syntax::object::Dict<'_>>(font.h()) else { return vec![] };
        let Some(f) = fonts.font(&d, &st.font_resolver, &st.cmap_resolver) else { return vec![] };
        let one = |c: CharCode| -> Option<char> {
            let u = f.unicode(c)?;
            match u {
                BfString::Char(c) => Some(c),
                BfString::String(s) => {
                    let mut i = s.chars();
                    i.next().filter(|_| i.next().is_none())
                }
            }
        };
        let mut v: Vec<(char, CharCode)> = vec![];
        if f.is_composite() {
            for n in 0..=0xffffu32 {
                let c = f.read_code(&[(n >> 8) as u8, n as u8], 0);
                if c.len == 2
                    && c.value == n
                    && let Some(u) = one(c)
                {
                    v.push((u, c));
                }
            }
        } else {
            v.extend((0..=255u32).filter_map(|n| {
                let c = CharCode { value: n, len: 1 };
                Some((one(c)?, c))
            }));
        }
        // Subsets name letters that they do not hold.
        let many = v.len() > 4000;
        v.retain(|(u, c)| {
            if u.is_control() || *u == '\u{fffd}' {
                return false;
            }
            many || match f.glyph(f.map_code(*c), *c) {
                FontGlyph::Outline(o) => *u == ' ' || *u == '\u{a0}' || !o.outline().elements().is_empty(),
                FontGlyph::Type3(t) => t.program().is_some(),
            }
        });
        v.into_iter().map(|(u, c)| (u, (c.value, c.len.max(1), f.code_advance(c).x / 1000.))).collect()
    }

    /// The text of a page in reading order, with what it was read from.
    pub fn text(&mut self, doc: &Doc, page: Id, off: &FxHashSet<Id>) -> (PageText, Scene) {
        let s = self.scene(doc, page, false, off);
        (PageText::new(&s, doc.crop_box(page)), s)
    }
}
