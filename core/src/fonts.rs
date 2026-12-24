//! Fonts to write with: the ones every reader knows, those of the computer, and those already
//! in the document. Shaping, mixing directions and breaking lines.

use crate::doc::Doc;
use crate::obj::*;
use hayro_font::{FontData, StandardFont};
use rustc_hash::{FxHashMap, FxHashSet};
use skrifa::GlyphId;
use smallvec::SmallVec;
use std::io::Write;
use std::ops::Range;
use std::sync::{Arc, OnceLock, RwLock};
use subsetter::GlyphRemapper;

type ModelFont = harfrust::Font;

/// The fourteen fonts that need not be in the file.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Std {
    Sans,
    Serif,
    Mono,
    Symbol,
    Dingbats,
}

/// One of the standard fonts in one of its styles.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct StdFont {
    pub family: Std,
    pub bold: bool,
    pub italic: bool,
}

impl StdFont {
    pub fn hayro(self) -> StandardFont {
        use StandardFont as F;
        match (self.family, self.bold, self.italic) {
            (Std::Sans, false, false) => F::Helvetica,
            (Std::Sans, true, false) => F::HelveticaBold,
            (Std::Sans, false, true) => F::HelveticaOblique,
            (Std::Sans, true, true) => F::HelveticaBoldOblique,
            (Std::Serif, false, false) => F::TimesRoman,
            (Std::Serif, true, false) => F::TimesBold,
            (Std::Serif, false, true) => F::TimesItalic,
            (Std::Serif, true, true) => F::TimesBoldItalic,
            (Std::Mono, false, false) => F::Courier,
            (Std::Mono, true, false) => F::CourierBold,
            (Std::Mono, false, true) => F::CourierOblique,
            (Std::Mono, true, true) => F::CourierBoldOblique,
            (Std::Symbol, ..) => F::Symbol,
            (Std::Dingbats, ..) => F::ZapfDingBats,
        }
    }
    pub fn post_script(self) -> &'static str {
        self.hayro().postscript_name()
    }
    fn code(self, c: char) -> Option<u8> {
        match self.family {
            Std::Symbol | Std::Dingbats => (c as u32).try_into().ok(),
            _ => win_ansi(c),
        }
    }
    fn advance(self, code: u8) -> f64 {
        static W: OnceLock<RwLock<FxHashMap<StdFont, Arc<Vec<f32>>>>> = OnceLock::new();
        let w = W.get_or_init(Default::default);
        if let Some(v) = w.read().unwrap().get(&self) {
            return v[code as usize] as f64;
        }
        let f = self.hayro();
        let v: Vec<f32> = (0..=255).map(|c| f.width_of(c).unwrap_or(0.) / 1000.).collect();
        let r = v[code as usize] as f64;
        w.write().unwrap().insert(self, Arc::new(v));
        r
    }
    pub fn ascent(self) -> f64 {
        match self.family {
            Std::Serif => 0.683,
            Std::Mono => 0.629,
            _ => 0.718,
        }
    }
    pub fn descent(self) -> f64 {
        match self.family {
            Std::Serif => -0.217,
            Std::Mono => -0.157,
            _ => -0.207,
        }
    }
}

/// The Windows encoding used with the standard fonts.
pub fn win_ansi(c: char) -> Option<u8> {
    Some(match c {
        ' '..='~' | '\u{a1}'..='\u{ff}' => c as u32 as u8,
        '\u{a0}' => 0xa0,
        '€' => 0x80, '‚' => 0x82, 'ƒ' => 0x83, '„' => 0x84, '…' => 0x85, '†' => 0x86, '‡' => 0x87,
        'ˆ' => 0x88, '‰' => 0x89, 'Š' => 0x8a, '‹' => 0x8b, 'Œ' => 0x8c, 'Ž' => 0x8e, '‘' => 0x91,
        '’' => 0x92, '“' => 0x93, '”' => 0x94, '•' => 0x95, '–' => 0x96, '—' => 0x97, '˜' => 0x98,
        '™' => 0x99, 'š' => 0x9a, '›' => 0x9b, 'œ' => 0x9c, 'ž' => 0x9e, 'Ÿ' => 0x9f,
        '\u{2010}' | '\u{2011}' => b'-',
        '\u{2002}'..='\u{200a}' | '\u{202f}' => b' ',
        _ => return None,
    })
}

/// A font of the computer.
pub struct Face {
    pub family: String,
    pub post_script: String,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub ascent: f64,
    pub descent: f64,
    pub cap: f64,
    /// Whether its maker allows putting it into documents.
    pub may_embed: bool,
    pub key: u64,
    upem: f64,
    data: FontData,
    index: u32,
    font: ModelFont,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.post_script)
    }
}

impl Face {
    fn load(data: FontData, index: u32, info: Option<&fontdb::FaceInfo>) -> Option<Self> {
        let font = ModelFont::new(data.clone(), index)?;
        let m = font.metrics().clone();
        let upem = f64::from(font.units_per_em().max(1));
        let line = m.h_line();
        let (a, d) = line.map_or((0.8, -0.2), |l| (l.ascender.to_f64() / upem, l.descender.to_f64() / upem));
        let bytes: &[u8] = (*data).as_ref();
        let kind = table(bytes, index, b"OS/2").and_then(|t| t.get(8..10)).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
        let post_script = info.map(|i| i.post_script_name.clone()).unwrap_or_default();
        let mut h = rustc_hash::FxHasher::default();
        std::hash::Hash::hash(&(&post_script, index, bytes.len()), &mut h);
        Some(Self {
            family: info.and_then(|i| i.families.first().map(|f| f.0.clone())).unwrap_or_default(),
            bold: info.is_some_and(|i| i.weight.0 >= 600),
            italic: info.is_some_and(|i| i.style != fontdb::Style::Normal),
            mono: info.is_some_and(|i| i.monospaced),
            ascent: a.clamp(0.4, 1.4),
            descent: d.clamp(-0.8, -0.05),
            cap: m.cap_height.map_or(0.7, |c| c.to_f64() / upem),
            may_embed: kind & 0x0f != 2,
            key: std::hash::Hasher::finish(&h),
            upem,
            post_script,
            data,
            index,
            font,
        })
    }
    pub fn has(&self, c: char) -> bool {
        self.gid(c).is_some()
    }
    pub fn gid(&self, c: char) -> Option<u16> {
        let g = self.font.charmap().map_unicode(c as u32)?.to_u32();
        (g != 0).then_some(g as u16)
    }
    pub fn advance(&self, gid: u16) -> f64 {
        self.font.glyph_metrics().h_advance(GlyphId::new(gid as u32)) as f64 / self.upem
    }
    /// Some fonts of the system keep their shapes in a form that only it can draw.
    fn has_shapes(&self) -> bool {
        [b"glyf", b"CFF ", b"CFF2"].iter().any(|t| table((*self.data).as_ref(), self.index, t).is_some())
    }
    /// The outlines are PostScript, not TrueType.
    fn is_cff(&self) -> bool {
        table((*self.data).as_ref(), self.index, b"CFF ").is_some()
    }
}

/// Find a table of a font file (or of a font in a collection).
fn table<'a>(d: &'a [u8], index: u32, tag: &[u8; 4]) -> Option<&'a [u8]> {
    let u32_at = |i: usize| d.get(i..i + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let base = if d.starts_with(b"ttcf") { u32_at(12 + 4 * index as usize)? } else { 0 };
    let n = d.get(base + 4..base + 6).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)?;
    for i in 0..n {
        let r = base + 12 + 16 * i;
        if d.get(r..r + 4)? == tag {
            let (o, l) = (u32_at(r + 8)?, u32_at(r + 12)?);
            return d.get(o..o + l);
        }
    }
    None
}

/// The fonts of the computer.
pub struct Library {
    db: fontdb::Database,
    by_name: FxHashMap<String, Vec<fontdb::ID>>,
    faces: RwLock<FxHashMap<fontdb::ID, Option<Arc<Face>>>>,
    stand_in: RwLock<FxHashMap<(char, bool, bool), Option<Arc<Face>>>>,
}

static LIBRARY: OnceLock<Library> = OnceLock::new();

/// The fonts of the computer, read on first use (which takes a moment).
pub fn library() -> &'static Library {
    LIBRARY.get_or_init(|| {
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut db = fontdb::Database::new();
        #[cfg(not(target_arch = "wasm32"))]
        db.load_system_fonts();
        Library::new(db)
    })
}

/// Start reading the fonts, so that they are ready when they are needed.
pub fn library_start() {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(|| {
        library();
    });
}

/// Whether the fonts have been read already.
pub fn library_ready() -> bool {
    LIBRARY.get().is_some()
}

/// Use these font files instead of those of the computer (in the browser).
pub fn set_library(files: Vec<Vec<u8>>) {
    let mut db = fontdb::Database::new();
    for f in files {
        db.load_font_data(f);
    }
    let _ = LIBRARY.set(Library::new(db));
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

impl Library {
    fn new(db: fontdb::Database) -> Self {
        let mut by_name: FxHashMap<String, Vec<fontdb::ID>> = FxHashMap::default();
        for f in db.faces() {
            let mut names: Vec<String> = f.families.iter().map(|n| squash(&n.0)).collect();
            names.push(squash(&f.post_script_name));
            names.sort();
            names.dedup();
            for n in names {
                by_name.entry(n).or_default().push(f.id);
            }
        }
        Self { db, by_name, faces: Default::default(), stand_in: Default::default() }
    }
    /// The names to offer in a menu.
    pub fn families(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .db
            .faces()
            .filter_map(|f| f.families.first().map(|n| n.0.clone()))
            .filter(|n| !n.starts_with('.') && !n.is_empty())
            .collect();
        v.sort_by_key(|n| n.to_lowercase());
        v.dedup();
        v
    }
    fn face(&self, id: fontdb::ID) -> Option<Arc<Face>> {
        if let Some(f) = self.faces.read().unwrap().get(&id) {
            return f.clone();
        }
        let info = self.db.face(id)?;
        let data: Option<FontData> = match &info.source {
            fontdb::Source::Binary(d) => Some(d.clone()),
            #[cfg(not(target_arch = "wasm32"))]
            fontdb::Source::File(p) => std::fs::File::open(p).ok().and_then(|f| {
                // SAFETY: fonts of the system are not rewritten while in use.
                let m = unsafe { memmap2::Mmap::map(&f).ok()? };
                Some(Arc::new(m) as FontData)
            }),
            #[cfg(not(target_arch = "wasm32"))]
            fontdb::Source::SharedFile(_, d) => Some(d.clone()),
        };
        let f = data.and_then(|d| Face::load(d, info.index, Some(info))).map(Arc::new);
        self.faces.write().unwrap().insert(id, f.clone());
        f
    }
    /// The face of a family that is nearest to the wanted style.
    pub fn find(&self, family: &str, bold: bool, italic: bool) -> Option<Arc<Face>> {
        let ids = self.by_name.get(&squash(family))?;
        let want = if bold { 700i32 } else { 400 };
        let id = ids.iter().min_by_key(|i| {
            let f = self.db.face(**i).expect("listed face");
            (f.weight.0 as i32 - want).abs()
                + if (f.style != fontdb::Style::Normal) == italic { 0 } else { 1000 }
                + (f.stretch.to_number() as i32 - 5).abs() * 300
        })?;
        self.face(*id)
    }
    /// A face for a font named in a document, such as `ArialMT` or `TimesNewRomanPS-BoldMT`.
    pub fn named(&self, name: &str, bold: bool, italic: bool) -> Option<Arc<Face>> {
        if let Some(id) = self.by_name.get(&squash(name)).and_then(|v| v.first()) {
            let f = self.db.face(*id)?;
            // A family name says nothing about the style.
            if squash(&f.post_script_name) == squash(name) {
                return self.face(*id);
            }
            return self.find(name, bold, italic);
        }
        let base = name.split(['-', ',']).next().unwrap_or(name);
        let base = base.trim_end_matches("MT").trim_end_matches("PS").trim_end_matches("Std").trim_end_matches("Pro");
        if let Some(f) = self.find(base, bold, italic) {
            return Some(f);
        }
        let low = squash(base);
        let alias: &[&str] = if low.contains("arial") || low.contains("helvetica") {
            &["Arial", "Helvetica", "Liberation Sans", "Arimo"]
        } else if low.contains("times") {
            &["Times New Roman", "Times", "Liberation Serif", "Tinos"]
        } else if low.contains("courier") {
            &["Courier New", "Courier", "Liberation Mono", "Cousine"]
        } else {
            &[]
        };
        alias.iter().find_map(|a| self.find(a, bold, italic))
    }
    /// A face that has this letter.
    pub fn with(&self, c: char, bold: bool, italic: bool) -> Option<Arc<Face>> {
        if let Some(f) = self.stand_in.read().unwrap().get(&(c, bold, italic)) {
            return f.clone();
        }
        let first: &[&str] = match c as u32 {
            0x0590..=0x05ff => &["Arial", "Arial Hebrew", "Segoe UI", "Noto Sans Hebrew", "DejaVu Sans"],
            0x0600..=0x08ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff => &[
                "Geeza Pro", "Arial", "Segoe UI", "Tahoma", "Noto Naskh Arabic", "Noto Sans Arabic", "DejaVu Sans",
            ],
            0x0900..=0x0dff => &["Kohinoor Devanagari", "Nirmala UI", "Noto Sans Devanagari", "Arial Unicode MS"],
            0x0e00..=0x0e7f => &["Thonburi", "Leelawadee UI", "Tahoma", "Noto Sans Thai"],
            0x3040..=0x30ff => &["Hiragino Sans", "Yu Gothic", "Meiryo", "Noto Sans CJK JP", "Arial Unicode MS"],
            0x1100..=0x11ff | 0xac00..=0xd7af => &["Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans CJK KR"],
            0x2e80..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef => &[
                "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "SimSun", "Noto Sans CJK SC", "Arial Unicode MS",
            ],
            _ => &["Arial", "Helvetica Neue", "Segoe UI", "DejaVu Sans", "Noto Sans", "Liberation Sans", "Arial Unicode MS",
                "Segoe UI Symbol", "Apple Symbols"],
        };
        let ok = |f: &Arc<Face>| f.may_embed && f.has(c) && f.has_shapes();
        let found = first
            .iter()
            .filter_map(|n| self.find(n, bold, italic))
            .find(ok)
            .or_else(|| {
                let ids: Vec<fontdb::ID> = self
                    .db
                    .faces()
                    .filter(|f| {
                        // The colored pictures of a computer cannot be printed; the browser version brings plain ones.
                        let odd = |n: &str| n.starts_with('.') || n.contains("Emoji") && !cfg!(target_arch = "wasm32");
                        f.weight.0 <= 700 && !f.families.first().is_some_and(|n| odd(&n.0))
                    })
                    .map(|f| f.id)
                    .collect();
                ids.into_iter().filter_map(|i| self.face(i)).find(ok)
            });
        self.stand_in.write().unwrap().insert((c, bold, italic), found.clone());
        found
    }
    /// A face for East Asian writing whose own font is not here.
    pub fn east(&self, land: East, serif: bool, bold: bool) -> Option<Arc<Face>> {
        [serif, !serif]
            .iter()
            .flat_map(|s| land.names(*s))
            .chain(&["Arial Unicode MS", "Droid Sans Fallback"])
            .filter_map(|n| self.find(n, bold, false))
            .find(|f| f.has(land.sign()) && f.has_shapes())
            .or_else(|| self.with(land.sign(), bold, false))
    }
    /// A face that has all of these letters, or else the first of them.
    fn holding(&self, letters: &str, serif: bool, bold: bool, italic: bool) -> Option<Arc<Face>> {
        let names: &[&str] = if serif {
            &["Times New Roman", "Georgia", "Noto Serif", "Liberation Serif", "DejaVu Serif"]
        } else {
            &["Arial", "Helvetica Neue", "Segoe UI", "Noto Sans", "Liberation Sans", "DejaVu Sans", "Arial Unicode MS"]
        };
        names
            .iter()
            .filter_map(|n| self.find(n, bold, italic))
            .find(|f| letters.chars().all(|c| f.has(c)) && f.has_shapes())
            .or_else(|| self.with(letters.chars().next()?, bold, italic))
    }
}

/// The lands whose writing needs thousands of signs, each with fonts of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum East {
    Japan,
    China,
    Taiwan,
    Korea,
}

impl East {
    /// A sign that every font for this writing has.
    fn sign(self) -> char {
        match self {
            Self::Japan => 'あ',
            Self::China | Self::Taiwan => '的',
            Self::Korea => '가',
        }
    }
    fn names(self, serif: bool) -> &'static [&'static str] {
        match (self, serif) {
            (Self::Japan, true) => &[
                "Hiragino Mincho ProN", "Yu Mincho", "MS PMincho", "MS Mincho", "Noto Serif CJK JP", "Noto Serif JP",
                "IPAexMincho", "IPAMincho",
            ],
            (Self::Japan, false) => &[
                "Hiragino Sans", "Hiragino Kaku Gothic ProN", "Yu Gothic", "Meiryo", "MS PGothic", "MS Gothic",
                "Noto Sans CJK JP", "Noto Sans JP", "IPAexGothic", "IPAGothic",
            ],
            (Self::China, true) => &[
                "Songti SC", "STSong", "SimSun", "NSimSun", "Noto Serif CJK SC", "Noto Serif SC", "AR PL UMing CN",
            ],
            (Self::China, false) => &[
                "PingFang SC", "Hiragino Sans GB", "Heiti SC", "Microsoft YaHei", "SimHei", "DengXian",
                "Noto Sans CJK SC", "Noto Sans SC", "WenQuanYi Zen Hei", "WenQuanYi Micro Hei",
            ],
            (Self::Taiwan, true) => &[
                "Songti TC", "PMingLiU", "MingLiU", "Noto Serif CJK TC", "Noto Serif TC", "AR PL UMing TW",
            ],
            (Self::Taiwan, false) => &[
                "PingFang TC", "Heiti TC", "Microsoft JhengHei", "Noto Sans CJK TC", "Noto Sans TC", "WenQuanYi Zen Hei",
            ],
            (Self::Korea, true) => &["AppleMyungjo", "Batang", "Nanum Myeongjo", "Noto Serif CJK KR", "Noto Serif KR"],
            (Self::Korea, false) => &[
                "Apple SD Gothic Neo", "Malgun Gothic", "AppleGothic", "Gulim", "Dotum", "Noto Sans CJK KR",
                "Noto Sans KR", "Nanum Gothic",
            ],
        }
    }
}

/// Gives the drawing engine the computer's own fonts for text whose font is not in the file.
pub fn resolver() -> hayro_interpret::FontResolverFn {
    static ONE: OnceLock<hayro_interpret::FontResolverFn> = OnceLock::new();
    ONE.get_or_init(|| Arc::new(resolve)).clone()
}

fn resolve(q: &hayro_font::FontQuery) -> Option<(FontData, u32)> {
    use hayro_font::FontQuery;
    use hayro_interpret::hayro_cmap::CidFamily;
    let f = match q {
        FontQuery::Standard(s) => return Some(s.get_font_data()),
        FontQuery::Fallback(f) => f,
    };
    // The first time this waits until the fonts of the computer have been read.
    let lib = library();
    let give = |x: Arc<Face>| Some((x.data.clone(), x.index));
    let name = f.post_script_name.as_ref().or(f.font_name.as_ref());
    let own = name.and_then(|n| lib.named(n, f.is_bold, f.is_italic));
    let land = f.character_collection.as_ref().and_then(|c| match c.family {
        CidFamily::AdobeJapan1 => Some(East::Japan),
        CidFamily::AdobeGB1 => Some(East::China),
        CidFamily::AdobeCNS1 => Some(East::Taiwan),
        CidFamily::AdobeKorea1 => Some(East::Korea),
        _ => None,
    });
    if let Some(land) = land {
        if let Some(x) = own.filter(|x| x.has(land.sign())) {
            return give(x);
        }
        let low = name.map(|n| n.to_lowercase()).unwrap_or_default();
        let serif = f.is_serif
            || ["min", "song", "sung", "kai", "myungjo", "myeongjo", "batang"].iter().any(|w| low.contains(w));
        if !f.exact
            && let Some(x) = lib.east(land, serif, f.is_bold)
        {
            return give(x);
        }
    } else if let Some(x) = own.filter(|x| f.letters.chars().all(|c| x.has(c))) {
        return give(x);
    }
    if !f.letters.is_empty()
        && let Some(x) = lib.holding(&f.letters, f.is_serif, f.is_bold, f.is_italic)
    {
        return give(x);
    }
    (!f.exact).then(|| f.pick_standard_font().get_font_data())
}

/// A font that is already in the document, with the letters it is known to hold.
pub struct Own {
    pub id: Option<Id>,
    /// The font as the page names it.
    pub key: Name,
    pub name: String,
    pub obj: Obj,
    pub codes: FxHashMap<char, (u32, u8, f64)>,
    pub ascent: f64,
    pub descent: f64,
    /// A font to use for letters it does not have.
    pub like: Option<Font>,
}

/// Any font text can be written in.
#[derive(Clone)]
pub enum Font {
    Std(StdFont),
    Face(Arc<Face>),
    Own(Arc<Own>),
}

impl PartialEq for Font {
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (Self::Std(a), Self::Std(b)) => a == b,
            (Self::Face(a), Self::Face(b)) => a.key == b.key,
            (Self::Own(a), Self::Own(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl std::fmt::Debug for Font {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name())
    }
}

impl Font {
    pub const SANS: Font = Font::Std(StdFont { family: Std::Sans, bold: false, italic: false });

    /// The font for a name chosen from a menu.
    pub fn pick(family: &str, bold: bool, italic: bool) -> Font {
        let std = |family| Font::Std(StdFont { family, bold, italic });
        match family {
            "Helvetica" | "" => std(Std::Sans),
            "Times" => std(Std::Serif),
            "Courier" => std(Std::Mono),
            f => match library().find(f, bold, italic) {
                Some(f) if f.may_embed => Font::Face(f),
                _ => std(Std::Sans),
            },
        }
    }
    pub fn name(&self) -> String {
        match self {
            Self::Std(s) => match s.family {
                Std::Sans => "Helvetica",
                Std::Serif => "Times",
                Std::Mono => "Courier",
                Std::Symbol => "Symbol",
                Std::Dingbats => "Zapf Dingbats",
            }
            .to_string(),
            Self::Face(f) => f.family.clone(),
            Self::Own(o) => o.name.clone(),
        }
    }
    pub fn ascent(&self) -> f64 {
        match self {
            Self::Std(s) => s.ascent(),
            Self::Face(f) => f.ascent,
            Self::Own(o) => o.ascent,
        }
    }
    pub fn descent(&self) -> f64 {
        match self {
            Self::Std(s) => s.descent(),
            Self::Face(f) => f.descent,
            Self::Own(o) => o.descent,
        }
    }
    fn style(&self) -> (bool, bool) {
        match self {
            Self::Std(s) => (s.bold, s.italic),
            Self::Face(f) => (f.bold, f.italic),
            Self::Own(o) => {
                let l = o.name.to_lowercase();
                (l.contains("bold"), l.contains("italic") || l.contains("oblique"))
            }
        }
    }
    pub fn has(&self, c: char) -> bool {
        match self {
            Self::Std(s) => s.code(c).is_some(),
            Self::Face(f) => f.has(c),
            Self::Own(o) => o.codes.contains_key(&c),
        }
    }
}

/// A letter ready to be written.
#[derive(Clone, Debug)]
pub struct Shape {
    /// Glyph number of a face, otherwise the character code.
    pub code: u32,
    pub len: u8,
    /// Step and shift, for a size of 1.
    pub adv: f64,
    pub dx: f64,
    pub dy: f64,
    /// Its text, as a range of the shaped string. Empty for the second and later parts.
    pub text: Range<u32>,
}

#[derive(Clone, Debug)]
pub struct Stretch {
    pub font: Font,
    pub shapes: Vec<Shape>,
}

impl Stretch {
    pub fn width(&self) -> f64 {
        self.shapes.iter().map(|s| s.adv).sum()
    }
}

/// A line of text, from left to right as seen.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub parts: Vec<Stretch>,
    /// The part of the text it holds.
    pub text: Range<usize>,
    /// For a size of 1.
    pub width: f64,
    pub rtl: bool,
    /// It ends a paragraph.
    pub last: bool,
}

fn joins(c: char) -> bool {
    crate::script::is_mark(c) || matches!(c, '\u{200c}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}')
}

/// Shape a piece of text that runs in one direction.
pub(crate) fn shape_piece(text: &str, at: usize, font: &Font, rtl: bool, out: &mut Vec<Stretch>) {
    let mut parts: Vec<(Font, Range<usize>)> = vec![];
    let (bold, italic) = font.style();
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        let blank = c.is_whitespace() || c.is_control();
        if let Some(p) = parts.last_mut()
            && ((blank && !matches!(p.0, Font::Own(_)))
                || p.0.has(c) && (p.0 == *font || !font.has(c) || joins(c))
                || joins(c) && !font.has(c) && !matches!(p.0, Font::Std(_)))
        {
            p.1.end = end;
            continue;
        }
        let f = if font.has(c) || blank {
            font.clone()
        } else if let Font::Own(o) = font
            && let Some(l) = o.like.as_ref().filter(|l| l.has(c))
        {
            l.clone()
        } else {
            library().with(c, bold, italic).map_or_else(|| font.clone(), Font::Face)
        };
        match parts.last_mut() {
            Some(p) if p.0 == f => p.1.end = end,
            _ => parts.push((f, i..end)),
        }
    }
    if rtl {
        parts.reverse();
    }
    let seen = |c| if rtl { crate::script::mirror(c) } else { c };
    for (f, r) in parts {
        let t = &text[r.clone()];
        let base = at + r.start;
        let mut shapes = vec![];
        match &f {
            Font::Std(s) => {
                for (i, c) in t.char_indices() {
                    if c.is_control() {
                        continue;
                    }
                    let code = s.code(seen(c)).unwrap_or(b'?');
                    let a = (base + i) as u32;
                    shapes.push(Shape { code: code as u32, len: 1, adv: s.advance(code), dx: 0., dy: 0., text: a..a + c.len_utf8() as u32 });
                }
                if rtl {
                    shapes.reverse();
                }
            }
            Font::Own(o) => {
                for (i, c) in t.char_indices() {
                    if c.is_control() {
                        continue;
                    }
                    let a = (base + i) as u32;
                    let text = a..a + c.len_utf8() as u32;
                    match o.codes.get(&seen(c)).or_else(|| o.codes.get(&c)).or_else(|| o.codes.get(&' ')) {
                        Some((code, len, adv)) => {
                            shapes.push(Shape { code: *code, len: *len, adv: *adv, dx: 0., dy: 0., text });
                        }
                        // The font has no space of its own: leave a gap.
                        None => shapes.push(Shape { code: 0, len: 0, adv: 0.26, dx: 0., dy: 0., text }),
                    }
                }
                if rtl {
                    shapes.reverse();
                }
            }
            Font::Face(face) => {
                let sf = harfrust::ShaperFont::new(&face.font);
                let mut b = harfrust::Buffer::new();
                for (i, c) in t.char_indices() {
                    if !c.is_control() {
                        b.push(c as u32, i as u32);
                    }
                }
                b.guess_segment_properties();
                b.set_direction(if rtl { harfrust::Direction::RightToLeft } else { harfrust::Direction::LeftToRight });
                if harfrust::shape(&sf, &mut b, harfrust::ShapeOptions::new()).is_err() {
                    continue;
                }
                let u = face.upem;
                let infos = b.glyph_infos();
                let mut starts: Vec<u32> = infos.iter().map(|g| g.cluster).collect();
                starts.sort_unstable();
                starts.dedup();
                let mut seen = FxHashSet::default();
                for (g, p) in infos.iter().zip(b.glyph_positions()) {
                    let end = starts.iter().find(|s| **s > g.cluster).copied().unwrap_or(t.len() as u32);
                    let first = seen.insert(g.cluster);
                    let a = base as u32 + g.cluster;
                    shapes.push(Shape {
                        code: g.glyph_id,
                        len: 2,
                        adv: p.x_advance as f64 / u,
                        dx: p.x_offset as f64 / u,
                        dy: p.y_offset as f64 / u,
                        text: if first { a..base as u32 + end } else { a..a },
                    });
                }
            }
        }
        match out.last_mut() {
            Some(l) if l.font == f => l.shapes.extend(shapes),
            _ => out.push(Stretch { font: f, shapes }),
        }
    }
}

/// Shape one line (without line breaks), with its parts in the order they are seen.
pub fn shape_line(text: &str, range: Range<usize>, font: &Font) -> Row {
    let t = &text[range.clone()];
    let plain = t.is_ascii() || !t.chars().any(crate::script::is_rtl);
    let mut parts = vec![];
    let mut rtl = false;
    if plain {
        shape_piece(t, range.start, font, false, &mut parts);
    } else {
        let info = unicode_bidi::BidiInfo::new(t, None);
        for p in &info.paragraphs {
            rtl |= p.level.is_rtl();
            let (levels, runs) = info.visual_runs(p, p.range.clone());
            for r in runs {
                let l = levels[r.start];
                shape_piece(&t[r.clone()], range.start + r.start, font, l.is_rtl(), &mut parts);
            }
        }
    }
    let width = parts.iter().map(Stretch::width).sum();
    Row { parts, text: range, width, rtl, last: true }
}

/// Break text into lines no wider than `width` (for a size of 1), at line ends and between words.
pub fn wrap(text: &str, font: &Font, width: f64) -> Vec<Row> {
    let mut out = vec![];
    let mut start = 0;
    for para in text.split_inclusive('\n') {
        let body = para.trim_end_matches(['\n', '\r']);
        let from = start;
        start += para.len();
        let whole = shape_line(text, from..from + body.len(), font);
        if whole.width <= width || body.is_empty() {
            out.push(whole);
            continue;
        }
        // The step of every letter, to find where lines must end.
        let mut adv = vec![0f64; body.len() + 1];
        for p in &whole.parts {
            let mut at = 0;
            for s in &p.shapes {
                if !s.text.is_empty() {
                    at = s.text.start as usize - from;
                }
                adv[at] += s.adv;
            }
        }
        let mut line = 0;
        let mut brk = 0;
        let mut sum = 0.;
        let mut since = 0.;
        let chars: Vec<(usize, char)> = body.char_indices().collect();
        for (k, (i, c)) in chars.iter().enumerate() {
            let a = adv[*i];
            if sum + a > width + 1e-6 && !c.is_whitespace() && *i > line {
                let cut = if brk > line { brk } else { *i };
                let mut r = shape_line(text, from + line..from + line + body[line..cut].trim_end().len(), font);
                r.last = false;
                out.push(r);
                sum = if brk > line { sum - since } else { 0. };
                line = cut;
                brk = cut;
            }
            sum += a;
            let next = chars.get(k + 1).map(|n| n.1);
            let can = c.is_whitespace()
                || matches!(c, '-' | '–' | '—' | '/') && next.is_some_and(char::is_alphabetic) && *i > line
                || crate::script::is_cjk(*c) && next.is_some_and(|n| !"、。，．」』）！？".contains(n));
            if can {
                brk = i + c.len_utf8();
                since = sum;
            }
        }
        out.push(shape_line(text, from + line..from + body.len(), font));
    }
    if text.is_empty() || text.ends_with('\n') {
        out.push(Row { text: text.len()..text.len(), last: true, ..Default::default() });
    }
    out
}

/// A font put into a document, growing as more letters are used.
#[derive(Clone)]
pub(crate) struct Embedded {
    font: Id,
    parts: Vec<Id>,
    map: GlyphRemapper,
    text: Vec<String>,
}

/// Fonts used by one set of instructions, with the names they go by there.
#[derive(Default, Clone)]
pub struct Shelf {
    pub fonts: Vec<(Name, Obj)>,
}

impl Shelf {
    pub fn key(&mut self, font: Obj, taken: &Dict) -> Name {
        if let Some((n, _)) = self.fonts.iter().find(|f| f.1 == font) {
            return n.clone();
        }
        if let Some((n, _)) = taken.iter().find(|f| *f.1 == font) {
            return n.clone();
        }
        let mut i = self.fonts.len() + 1;
        let n = loop {
            let n = Name::from(format!("RF{i}").as_str());
            if taken.get_name(&n).is_none() && !self.fonts.iter().any(|f| f.0 == n) {
                break n;
            }
            i += 1;
        };
        self.fonts.push((n.clone(), font));
        n
    }
    pub fn dict(&self) -> Dict {
        Dict(self.fonts.clone())
    }
}

impl Doc {
    /// One of the standard fonts as an object of this document.
    pub fn std_font(&mut self, f: StdFont) -> Id {
        let mut h = rustc_hash::FxHasher::default();
        std::hash::Hash::hash(&f, &mut h);
        let key = std::hash::Hasher::finish(&h);
        if let Some(e) = self.embedded.get(&key).filter(|e| self.exists(e.font)) {
            return e.font;
        }
        let mut d = dict! {
            "Type" => name("Font"), "Subtype" => name("Type1"), "BaseFont" => name(f.post_script()),
        };
        if !matches!(f.family, Std::Symbol | Std::Dingbats) {
            d.set("Encoding", name("WinAnsiEncoding"));
        }
        let id = self.add(d);
        Arc::make_mut(&mut self.embedded)
            .insert(key, Embedded { font: id, parts: vec![], map: GlyphRemapper::new(), text: vec![] });
        id
    }

    /// Put the letters of a face into the document. Returns the font and the code of each letter.
    pub fn embed(&mut self, face: &Arc<Face>, glyphs: &[(u16, &str)]) -> (Id, Vec<u16>) {
        let old = self.embedded.get(&face.key).filter(|e| self.exists(e.font)).cloned();
        let mut e = old.unwrap_or_else(|| Embedded {
            font: self.reserve(),
            parts: vec![],
            map: GlyphRemapper::new(),
            text: vec![String::new()],
        });
        let before = e.map.num_gids();
        let fresh = e.parts.is_empty();
        let codes: Vec<u16> = glyphs
            .iter()
            .map(|(g, t)| {
                let n = e.map.remap(*g);
                if e.text.len() <= n as usize {
                    e.text.resize(n as usize + 1, String::new());
                }
                if e.text[n as usize].is_empty() {
                    // In writing from the right a bracket is drawn as its partner. It is named after what
                    // is seen, as in every other PDF; readers turn it round again.
                    let mut c = t.chars();
                    e.text[n as usize] = match (c.next().map(|c| (c, crate::script::mirror(c))), c.next()) {
                        (Some((c, m)), None) if c != m && face.gid(c) != Some(*g) && face.gid(m) == Some(*g) => m.to_string(),
                        _ => (*t).to_string(),
                    };
                }
                n
            })
            .collect();
        if fresh || e.map.num_gids() != before {
            self.write_face(face, &mut e);
        }
        let id = e.font;
        Arc::make_mut(&mut self.embedded).insert(face.key, e);
        (id, codes)
    }

    fn write_face(&mut self, face: &Face, e: &mut Embedded) {
        // The parts get new numbers, so that nothing remembers the smaller font.
        for p in e.parts.drain(..) {
            self.delete(p);
        }
        let bytes: &[u8] = (*face.data).as_ref();
        let program = subsetter::subset(bytes, face.index, &e.map).unwrap_or_default();
        let cff = face.is_cff();
        let file = if cff {
            let t = table(&program, 0, b"CFF ").unwrap_or(&program).to_vec();
            Stream::new(dict! {"Subtype" => name("CIDFontType0C")}, &t)
        } else {
            let n = program.len();
            Stream::new(dict! {"Length1" => n}, &program)
        };
        let file = self.add(file);
        // Six letters that stand for this selection of glyphs.
        let mut h = rustc_hash::FxHasher::default();
        std::hash::Hash::hash(&(face.key, e.map.num_gids(), e.font.num), &mut h);
        let mut v = std::hash::Hasher::finish(&h);
        let tag: String = (0..6)
            .map(|_| {
                let c = (b'A' + (v % 26) as u8) as char;
                v /= 26;
                c
            })
            .collect();
        let ps = if face.post_script.is_empty() { "Font".to_string() } else { face.post_script.replace(' ', "") };
        let base = format!("{tag}+{ps}");
        let k = |v: f64| (v * 1000.).round();
        let b = face.font.metrics().bounds;
        let bb = |v: skrifa::raw::types::F48Dot16| k(v.to_f64() / face.upem);
        let flags = 4 | i64::from(face.mono) | i64::from(face.italic) << 6 | i64::from(face.bold) << 18;
        let desc = dict! {
            "Type" => name("FontDescriptor"), "FontName" => name(&base), "Flags" => flags,
            "FontBBox" => nums(&[bb(b.x_min), bb(b.y_min), bb(b.x_max), bb(b.y_max)]),
            "ItalicAngle" => if face.italic { -12 } else { 0 },
            "Ascent" => k(face.ascent), "Descent" => k(face.descent), "CapHeight" => k(face.cap),
            "StemV" => if face.bold { 140 } else { 80 },
            if cff { "FontFile3" } else { "FontFile2" } => file,
        };
        let desc = self.add(desc);
        let w: Vec<Obj> = e.map.remapped_gids().map(|g| Obj::from((face.advance(g) * 10000.).round() / 10.)).collect();
        let mut cid = dict! {
            "Type" => name("Font"),
            "Subtype" => name(if cff { "CIDFontType0" } else { "CIDFontType2" }),
            "BaseFont" => name(&base),
            "CIDSystemInfo" => dict! {"Registry" => text("Adobe"), "Ordering" => text("Identity"), "Supplement" => 0},
            "FontDescriptor" => desc, "DW" => 0,
            "W" => vec![Obj::Int(0), Obj::Arr(w)],
        };
        if !cff {
            cid.set("CIDToGIDMap", name("Identity"));
        }
        let cid = self.add(cid);
        let uni = self.add(Stream::new(Dict::new(), &to_unicode(&e.text)));
        self.set(e.font, dict! {
            "Type" => name("Font"), "Subtype" => name("Type0"), "BaseFont" => name(&base),
            "Encoding" => name("Identity-H"), "DescendantFonts" => vec![Obj::Ref(cid)], "ToUnicode" => uni,
        });
        e.parts = vec![file, desc, cid, uni];
    }

    /// Write one shaped line at the current text position, in instructions.
    ///
    /// `extra` widens each space (for justified text), for a size of 1.
    pub fn write_row(&mut self, out: &mut Vec<u8>, shelf: &mut Shelf, taken: &Dict, text: &str, row: &Row, size: f64, extra: f64) {
        for p in &row.parts {
            if p.shapes.is_empty() {
                continue;
            }
            let (font, codes): (Obj, Vec<SmallVec<[u8; 4]>>) = match &p.font {
                Font::Std(s) => {
                    (self.std_font(*s).into(), p.shapes.iter().map(|g| SmallVec::from_slice(&[g.code as u8])).collect())
                }
                Font::Own(o) => (
                    o.obj.clone(),
                    p.shapes
                        .iter()
                        .map(|g| SmallVec::from_slice(&g.code.to_be_bytes()[4 - (g.len as usize).min(4)..]))
                        .collect(),
                ),
                Font::Face(f) => {
                    let g: Vec<(u16, &str)> = p
                        .shapes
                        .iter()
                        .map(|g| (g.code as u16, &text[g.text.start as usize..g.text.end as usize]))
                        .collect();
                    let (id, codes) = self.embed(f, &g);
                    (id.into(), codes.iter().map(|c| SmallVec::from_slice(&c.to_be_bytes())).collect())
                }
            };
            let key = match &p.font {
                Font::Own(o) if taken.get_name(&o.key) == Some(&o.obj) => o.key.clone(),
                _ => shelf.key(font, taken),
            };
            crate::write::write_name(out, &key);
            out.push(b' ');
            num(out, size);
            out.extend(b" Tf ");
            let mut open = false; // inside the array
            let mut inside = false; // inside a string
            let mut rise = 0.;
            let mut adjust = 0.; // to be moved right before the next letter
            for (g, c) in p.shapes.iter().zip(&codes) {
                let natural = match &p.font {
                    Font::Face(f) => f.advance(g.code as u16),
                    _ if c.is_empty() => 0.,
                    _ => g.adv,
                };
                if (g.dy - rise).abs() > 1e-4 {
                    if open {
                        if inside {
                            out.push(b'>');
                            inside = false;
                        }
                        out.extend(b"]TJ ");
                        open = false;
                    }
                    rise = g.dy;
                    num(out, rise * size);
                    out.extend(b" Ts ");
                }
                if !open {
                    out.push(b'[');
                    open = true;
                }
                adjust += g.dx;
                if adjust.abs() > 0.0005 {
                    if inside {
                        out.push(b'>');
                        inside = false;
                    }
                    num(out, -adjust * 1000.);
                    adjust = 0.;
                }
                if !c.is_empty() {
                    if !inside {
                        out.push(b'<');
                        inside = true;
                    }
                    for b in c {
                        let _ = write!(out, "{b:02X}");
                    }
                }
                let blank = extra != 0. && text.get(g.text.start as usize..g.text.end as usize) == Some(" ");
                adjust += g.adv - natural - g.dx + if blank { extra } else { 0. };
            }
            if open {
                if inside {
                    out.push(b'>');
                }
                if adjust.abs() > 0.0005 {
                    num(out, -adjust * 1000.);
                }
                out.extend(b"]TJ ");
            }
            if rise != 0. {
                out.extend(b"0 Ts ");
            }
        }
    }
}

/// Write a number as instructions want it.
pub fn num(o: &mut Vec<u8>, f: f64) {
    let f = if f.is_finite() { f } else { 0. };
    let r = (f * 10000.).round() / 10000.;
    if r.fract() == 0. {
        let _ = write!(o, "{}", r as i64);
    } else {
        let _ = write!(o, "{r}");
    }
}

/// Write `a b c op` with a line end.
pub fn ins(o: &mut Vec<u8>, v: &[f64], op: &str) {
    for f in v {
        num(o, *f);
        o.push(b' ');
    }
    o.extend(op.as_bytes());
    o.push(b'\n');
}

fn to_unicode(text: &[String]) -> Vec<u8> {
    let mut o = b"/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo <</Registry (Adobe) /Ordering (UCS) /Supplement 0>> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000><FFFF>\nendcodespacerange\n".to_vec();
    let v: Vec<(usize, &String)> = text.iter().enumerate().filter(|(_, t)| !t.is_empty()).collect();
    for c in v.chunks(100) {
        let _ = write!(o, "{} beginbfchar\n", c.len());
        for (i, t) in c {
            let _ = write!(o, "<{i:04X}><");
            for u in t.encode_utf16() {
                let _ = write!(o, "{u:04X}");
            }
            o.extend(b">\n");
        }
        o.extend(b"endbfchar\n");
    }
    o.extend(b"endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    o
}

/// How lines stand between left and right.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// Text laid out in a box, ready to be written.
pub struct Laid {
    pub rows: Vec<Row>,
    pub size: f64,
    /// Distance between base lines.
    pub lead: f64,
    pub align: Align,
    pub width: f64,
}

impl Laid {
    pub fn new(text: &str, font: &Font, size: f64, width: f64, align: Align, spacing: f64) -> Self {
        let rows = wrap(text, font, if width.is_finite() { width / size } else { f64::INFINITY });
        Self { rows, size, lead: size * spacing, align, width }
    }
    pub fn height(&self) -> f64 {
        self.lead * self.rows.len() as f64
    }
    pub fn widest(&self) -> f64 {
        self.rows.iter().map(|r| r.width * self.size).fold(0., f64::max)
    }
    /// Left edge of a row, counted from the left of the box, and what to add to its spaces.
    pub fn place(&self, i: usize, text: &str) -> (f64, f64) {
        let r = &self.rows[i];
        let w = r.width * self.size;
        let free = if self.width.is_finite() { self.width - w } else { 0. };
        match self.align {
            Align::Left if !r.rtl => (0., 0.),
            Align::Left | Align::Right => (free, 0.),
            Align::Center => (free / 2., 0.),
            Align::Justify => {
                let n = text[r.text.clone()].chars().filter(|c| *c == ' ').count();
                if r.last || n == 0 || free <= 0. {
                    (if r.rtl { free } else { 0. }, 0.)
                } else {
                    (0., free / self.size / n as f64)
                }
            }
        }
    }
    /// Where the caret stands for a position in the text: distance from the left, and row.
    pub fn caret(&self, text: &str, pos: usize) -> (f64, usize) {
        let last = self.rows.len().saturating_sub(1);
        // At the end of a broken line the caret belongs to the start of the next.
        let row = self
            .rows
            .iter()
            .enumerate()
            .position(|(i, r)| pos <= r.text.end && (i == last || pos < self.rows[i + 1].text.start))
            .unwrap_or(last);
        let Some(r) = self.rows.get(row) else { return (0., 0) };
        let (x, extra) = self.place(row, text);
        let mut at = x;
        let mut edge = None;
        for p in &r.parts {
            for s in &p.shapes {
                let w = s.adv + if text.get(s.text.start as usize..s.text.end as usize) == Some(" ") { extra } else { 0. };
                let next = at + w * self.size;
                let (a, b) = (s.text.start as usize, s.text.end as usize);
                if a < b {
                    let rtl = text[a..b].chars().next().is_some_and(crate::script::is_rtl);
                    if pos == a {
                        return (if rtl { next } else { at }, row);
                    }
                    if pos == b {
                        edge = Some(if rtl { at } else { next });
                    } else if pos > a && pos < b {
                        // Inside a joined pair of letters.
                        let f = (pos - a) as f64 / (b - a) as f64;
                        return (if rtl { next - (next - at) * f } else { at + (next - at) * f }, row);
                    }
                }
                at = next;
            }
        }
        (edge.unwrap_or(if r.rtl { x } else { at }), row)
    }
    /// The position in the text nearest to a point, counted from the top left of the box.
    pub fn hit(&self, text: &str, x: f64, y: f64) -> usize {
        let row = ((y / self.lead).floor().max(0.) as usize).min(self.rows.len().saturating_sub(1));
        let Some(r) = self.rows.get(row) else { return 0 };
        let mut best = (f64::MAX, r.text.start);
        for i in text[r.text.clone()].char_indices().map(|c| c.0 + r.text.start).chain([r.text.end]) {
            let (cx, cr) = self.caret(text, i);
            if cr == row && (cx - x).abs() < best.0 {
                best = ((cx - x).abs(), i);
            }
        }
        best.1
    }
    /// Boxes behind a stretch of text: left, right and row.
    pub fn spans(&self, text: &str, range: Range<usize>) -> Vec<(f64, f64, usize)> {
        let mut out: Vec<(f64, f64, usize)> = vec![];
        for (row, r) in self.rows.iter().enumerate() {
            let (mut at, extra) = self.place(row, text);
            for s in r.parts.iter().flat_map(|p| &p.shapes) {
                let w = s.adv + if text.get(s.text.start as usize..s.text.end as usize) == Some(" ") { extra } else { 0. };
                let next = at + w * self.size;
                if (s.text.start as usize) < range.end && s.text.end as usize > range.start {
                    match out.last_mut() {
                        Some(l) if l.2 == row && (l.1 - at).abs() < 0.01 => l.1 = next,
                        _ => out.push((at, next, row)),
                    }
                }
                at = next;
            }
            // A line end that is part of the selection.
            if range.start <= r.text.end && range.end > r.text.end && row + 1 < self.rows.len() {
                match out.last_mut() {
                    Some(l) if l.2 == row => l.1 += self.size * 0.25,
                    _ => out.push((at, at + self.size * 0.25, row)),
                }
            }
        }
        out
    }
    /// Write all rows; the first base line starts at (`x`, `y`) and rows go down.
    pub fn write(&self, doc: &mut Doc, out: &mut Vec<u8>, shelf: &mut Shelf, taken: &Dict, text: &str, x: f64, y: f64) {
        let (mut px, mut py) = (0., 0.);
        for (i, r) in self.rows.iter().enumerate() {
            if r.parts.is_empty() {
                continue;
            }
            let (dx, extra) = self.place(i, text);
            let (nx, ny) = (x + dx, y - self.lead * i as f64);
            ins(out, &[nx - px, ny - py], "Td");
            (px, py) = (nx, ny);
            doc.write_row(out, shelf, taken, text, r, self.size, extra);
            out.push(b'\n');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Painter;
    #[test]
    fn write_and_read_back() {
        let mut d = Doc::blank();
        let mut out = b"BT\n".to_vec();
        let mut shelf = Shelf::default();
        let t = "Total: 1,250 AED – paid in full by the café on Monday.\nالمبلغ الإجمالي 1250 درهم";
        let f = Font::SANS;
        let l = Laid::new(t, &f, 14., 260., Align::Left, 1.3);
        assert!(l.rows.len() >= 3, "{}", l.rows.len());
        l.write(&mut d, &mut out, &mut shelf, &Dict::new(), t, 20., 160.);
        out.extend(b"ET\n");
        let c = d.add(Stream::new(Dict::new(), &out));
        let p = d.insert_page(0, dict! {
            "MediaBox" => kurbo::Rect::new(0., 0., 300., 200.),
            "Resources" => dict! {"Font" => shelf.dict()}, "Contents" => c,
        });
        let (txt, _) = Painter::new().text(&d, p, &Default::default());
        let s = txt.plain();
        assert!(s.contains("Total: 1,250 AED – paid in full by the café"), "{s}");
        if library().with('م', false, false).is_some() {
            assert!(s.contains("المبلغ الإجمالي"), "{s}");
        }
    }
    /// A page with these codes in a font that is only named in the file, and how it looks.
    fn only_named(font: Dict, codes: &[u8]) -> (String, Vec<u8>) {
        let mut d = Doc::blank();
        let f = d.add(font);
        let mut out = b"BT /F1 40 Tf 20 40 Td <".to_vec();
        for b in codes {
            write!(out, "{b:02x}").unwrap();
        }
        out.extend(b"> Tj ET");
        let c = d.add(Stream::new(Dict::new(), &out));
        let p = d.insert_page(0, dict! {
            "MediaBox" => kurbo::Rect::new(0., 0., 300., 100.),
            "Resources" => dict! {"Font" => dict! {"F1" => f}}, "Contents" => c,
        });
        let mut painter = Painter::new();
        // Reading first: drawing has to come out the same afterwards.
        let s = painter.text(&d, p, &Default::default()).0.plain();
        (s, painter.whole(&d, p, 1., &Default::default()).rgba)
    }
    fn dark(v: &[u8]) -> usize {
        v.chunks_exact(4).filter(|c| c[0] < 128).count()
    }
    fn simple(base: &str, encoding: impl Into<Obj>) -> Dict {
        dict! {"Type" => name("Font"), "Subtype" => name("TrueType"), "BaseFont" => name(base), "Encoding" => encoding.into()}
    }
    #[test]
    fn east_asian_letters_of_a_font_that_is_only_named() {
        for (land, order, encoding, base, codes, says) in [
            (East::China, "GB1", "UniGB-UCS2-H", "AdobeSongStd-Light", [0x76u8, 0x84, 0x56, 0xfd], "的国"),
            (East::Taiwan, "CNS1", "UniCNS-UCS2-H", "AdobeMingStd-Light", [0x76, 0x84, 0x57, 0x0b], "的國"),
            (East::Japan, "Japan1", "UniJIS-UCS2-H", "KozMinPro-Regular", [0x30, 0x42, 0x65, 0xe5], "あ日"),
            (East::Korea, "Korea1", "UniKS-UCS2-H", "HYSMyeongJo-Medium", [0xac, 0x00, 0xd5, 0x5c], "가한"),
        ] {
            if library().east(land, true, false).is_none() {
                continue;
            }
            let low = dict! {
                "Type" => name("Font"), "Subtype" => name("CIDFontType0"), "BaseFont" => name(base),
                "CIDSystemInfo" => dict! {"Registry" => text("Adobe"), "Ordering" => text(order), "Supplement" => 2},
                "FontDescriptor" => dict! {"Type" => name("FontDescriptor"), "FontName" => name(base), "Flags" => 6},
            };
            let (s, picture) = only_named(
                dict! {
                    "Type" => name("Font"), "Subtype" => name("Type0"), "BaseFont" => name(base),
                    "Encoding" => name(encoding), "DescendantFonts" => vec![Obj::from(low)],
                },
                &codes,
            );
            assert_eq!(s.trim(), says);
            assert!(dark(&picture) > 200, "{order}: {}", dark(&picture));
        }
    }
    #[test]
    fn fonts_of_the_computer_for_those_only_named() {
        let words = b"Hamburg 12";
        let (_, plain) = only_named(simple("Helvetica", name("WinAnsiEncoding")), words);
        assert!(dark(&plain) > 200);
        for n in ["Verdana", "Georgia-Bold", "Courier New", "Trebuchet MS"] {
            let low = n.replace(' ', "");
            let here = library().named(&low, n.contains("Bold"), false).is_some();
            let (s, picture) = only_named(simple(&low, name("WinAnsiEncoding")), words);
            assert_eq!(s.trim(), "Hamburg 12");
            assert_eq!(here, picture != plain, "{n}");
        }
        // Nobody has this one, so it looks like Helvetica.
        let (_, other) = only_named(simple("Nosuchfontanywhere", name("WinAnsiEncoding")), words);
        assert!(dark(&other).abs_diff(dark(&plain)) < 20);
    }
    #[test]
    fn letters_the_standard_fonts_lack() {
        let names = |v: &[&str]| -> Obj {
            let mut a = vec![Obj::Int(65)];
            a.extend(v.iter().map(|n| Obj::from(name(n))));
            dict! {"Type" => name("Encoding"), "BaseEncoding" => name("WinAnsiEncoding"), "Differences" => a}.into()
        };
        if library().with('Ж', false, false).is_none() {
            return;
        }
        for base in ["ArialMT", "TimesNewRomanPSMT", "Helvetica"] {
            // Three letters of Russian, by their old and by their new names.
            let (s, picture) = only_named(simple(base, names(&["afii10024", "uni0418", "afii10049"])), b"ABC");
            assert_eq!(s.trim(), "ЖИЯ");
            assert!(dark(&picture) > 200, "{base}: {}", dark(&picture));
        }
    }
    #[test]
    fn signs_of_wingdings() {
        // A tick and a small square, with the font or with what stands in for it.
        let (s, picture) = only_named(simple("Wingdings-Regular", name("WinAnsiEncoding")), &[0xfc, 0xa7]);
        assert!(dark(&picture) > 80, "{}", dark(&picture));
        assert!(s.contains('✓'), "{s}");
    }
}
