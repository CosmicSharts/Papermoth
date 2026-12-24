//! Papermoth: simple fonts that are only named in the document, drawn with a font of the computer.

use crate::program::FontProgram;
use crate::standard_font::{StandardFont, StandardMatch, select_standard_font};
use crate::true_type::{Width, read_encoding, read_widths};
use crate::{
    Encoding, FallbackFontQuery, FontQuery, GlyphId, ProgramLoader, glyph_name_to_unicode,
    normalized_glyph_name, stretch_factor, strip_subset_prefix,
};
use hayro_cmap::{BfString, CMap};
use hayro_syntax::object::dict::keys::{BASE_FONT, FONT_DESC};
use hayro_syntax::object::{Dict, Name};
use rustc_hash::FxHashMap;

#[derive(Debug)]
pub(crate) struct NamedKind {
    pub(crate) program: FontProgram,
    encoding: Encoding,
    names: FxHashMap<u8, String>,
    widths: Vec<Width>,
    missing_width: f32,
    /// The codes stand for signs, not for letters.
    signs: bool,
    code_to_glyph: Box<[GlyphId; 256]>,
}

impl NamedKind {
    /// `None` when one of the standard fonts serves as well, or when there is nothing better.
    pub(crate) fn new(
        dict: &Dict<'_>,
        to_unicode: Option<&CMap>,
        loader: &ProgramLoader<'_>,
    ) -> Option<Self> {
        let name = dict.get::<Name<'_>>(BASE_FONT)?;
        let name = strip_subset_prefix(name.as_str()).to_ascii_lowercase();
        let descriptor = dict.get::<Dict<'_>>(FONT_DESC).unwrap_or_default();
        let mut query = FallbackFontQuery::new(dict, &descriptor);
        let (standard, known) = match select_standard_font(dict, &descriptor) {
            Some((StandardFont::Symbol | StandardFont::ZapfDingBats, _)) => return None,
            Some((font, kind)) => (font, kind != StandardMatch::Generic && is_plain(&name)),
            None => (query.pick_standard_font(), false),
        };
        let (encoding, names) = read_encoding(dict);
        if known && names.is_empty() && (to_unicode.is_none() || !matches!(encoding, Encoding::BuiltIn)) {
            return None;
        }

        let (widths, missing_width) = read_widths(dict, &descriptor)?;
        let mut kind = Self {
            program: loader.resolve(&FontQuery::Standard(standard))?,
            encoding,
            names,
            widths,
            missing_width,
            signs: name.contains("wingdings") || name.contains("webdings"),
            code_to_glyph: Box::new([GlyphId::NOTDEF; 256]),
        };
        if !kind.signs {
            // The letters of the base encodings are in every font.
            let mut missing: Vec<char> = (32..=255)
                .filter(|code| kind.names.contains_key(code) || matches!(kind.encoding, Encoding::BuiltIn))
                .filter_map(|code| kind.letter(code, to_unicode))
                .filter(|c| !c.is_whitespace() && !c.is_control())
                .filter(|c| !matches!(u32::from(*c), 0xAD | 0x200B..=0x200F | 0xE000..=0xF8FF | 0xFFF0..=0xFFFF))
                .filter(|c| kind.program.letter_glyph(*c).is_none())
                .collect();
            missing.sort_unstable();
            missing.dedup();
            if known && missing.is_empty() {
                return None;
            }
            query.letters = missing.into_iter().collect();
        }
        query.exact = query.letters.is_empty();
        kind.program = loader.resolve(&FontQuery::Fallback(query))?;
        kind.code_to_glyph =
            Box::new(std::array::from_fn(|code| kind.lookup_glyph(code as u8, to_unicode)));

        Some(kind)
    }

    fn name(&self, code: u8) -> Option<&str> {
        self.names
            .get(&code)
            .map(String::as_str)
            .or_else(|| self.encoding.map_code(code))
    }

    fn letter(&self, code: u8, to_unicode: Option<&CMap>) -> Option<char> {
        let one = |s: BfString| match s {
            BfString::Char(c) => Some(c),
            BfString::String(_) => None,
        };

        self.name(code)
            .and_then(|name| glyph_name_to_unicode(name, false))
            .or_else(|| to_unicode?.lookup_bf_string(u32::from(code)))
            .or_else(|| glyph_name_to_unicode(crate::generated::standard::get(code)?, false))
            .and_then(one)
    }

    fn lookup_glyph(&self, code: u8, to_unicode: Option<&CMap>) -> GlyphId {
        if self.signs || self.program.is_symbol() {
            return char::from_u32(0xF000 + u32::from(code))
                .and_then(|c| self.program.cmap_glyph(c))
                .unwrap_or(GlyphId::NOTDEF);
        }

        self.letter(code, to_unicode)
            .and_then(|c| self.program.letter_glyph(c))
            .or_else(|| self.program.glyph_by_name(self.name(code)?))
            .or_else(|| self.program.glyph_by_name(normalized_glyph_name(self.name(code)?)))
            .unwrap_or(GlyphId::NOTDEF)
    }

    pub(crate) fn map_code(&self, code: u8) -> GlyphId {
        self.code_to_glyph[code as usize]
    }

    pub(crate) fn glyph_stretch(&self, glyph: GlyphId, code: u8) -> f64 {
        match (self.widths.get(code as usize), self.program.advance_width(glyph)) {
            (Some(Width::Value(expected)), Some(actual)) => stretch_factor(*expected, actual),
            _ => 1.0,
        }
    }

    pub(crate) fn glyph_width(&self, code: u8) -> Option<f32> {
        match self.widths.get(code as usize) {
            Some(Width::Value(w)) => Some(*w),
            Some(Width::Missing) => Some(self.missing_width),
            None => self.program.advance_width(self.map_code(code)),
        }
    }

    pub(crate) fn char_code_to_unicode(&self, code: u8) -> Option<BfString> {
        if self.signs
            && let Some(sign) = wing_sign(code)
        {
            return Some(BfString::Char(sign));
        }

        self.name(code)
            .and_then(|name| glyph_name_to_unicode(name, false))
    }
}

/// Whether nothing but the family and the usual styles is in a name, so not `ArialNarrow` or
/// `HelveticaNeue-Light`.
fn is_plain(name: &str) -> bool {
    let mut rest: String = name.chars().filter(char::is_ascii_alphabetic).collect();
    for word in [
        "arial", "helvetica", "courier", "times", "roman", "regular", "normal", "bold", "italic",
        "oblique", "new", "std", "mt", "ps",
    ] {
        rest = rest.replace(word, "");
    }

    rest.is_empty()
}

/// The place in Zapf Dingbats of the signs most used of Wingdings: bullets, ticks and arrows.
pub(crate) fn wing_to_dingbats(code: u8) -> Option<u8> {
    Some(match code {
        // Pencil, scissors, telephone, envelope, pointing hand.
        0x21 => 0x2F,
        0x22 | 0x23 => 0x22,
        0x28 => 0x25,
        0x2A => 0x29,
        0x46 => 0x2B,
        // Disc, square, shadowed squares, diamonds: the same place in both.
        0x6C | 0x6E | 0x6F | 0x70 | 0x71 | 0x72 | 0x75 | 0x76 => code,
        0x9F => 0x6C,
        0xA7 => 0x6E,
        0xA8 => 0x6F,
        0xAB => 0x48,
        // Arrows.
        0xD8 => 0xE2,
        0xE0 | 0xE8 => 0xD5,
        0xF0 => 0xEE,
        // Crosses and ticks, also in a box.
        0xFB | 0xFD => 0x37,
        0xFC | 0xFE => 0x33,
        _ => return None,
    })
}

fn wing_sign(code: u8) -> Option<char> {
    Some(match code {
        0x4A => '\u{263A}',
        0x4C => '\u{2639}',
        0x9F => '\u{2022}',
        0xA7 => '\u{25AA}',
        0xA8 => '\u{25FB}',
        0xF0 => '\u{21E8}',
        0xFD => '\u{2612}',
        0xFE => '\u{2611}',
        _ => {
            let name = StandardFont::ZapfDingBats.code_to_name(wing_to_dingbats(code)?)?;
            match glyph_name_to_unicode(name, true)? {
                BfString::Char(c) => c,
                BfString::String(_) => return None,
            }
        }
    })
}
