//! PDF objects that can be changed: names, dictionaries, arrays, streams.

use hayro_syntax::PdfData;
use hayro_syntax::object::{MaybeRef, Object as HObject, ObjectIdentifier};
use smallvec::SmallVec;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

/// The number and generation of an object.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Id {
    pub num: u32,
    pub gen_: u16,
}

impl Id {
    pub const fn new(num: u32) -> Self {
        Self { num, gen_: 0 }
    }
    pub fn h(self) -> ObjectIdentifier {
        ObjectIdentifier::new(self.num, self.gen_ as i32)
    }
}

impl From<ObjectIdentifier> for Id {
    fn from(o: ObjectIdentifier) -> Self {
        Self { num: o.obj_number, gen_: o.gen_number.clamp(0, 65535) as u16 }
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} R", self.num, self.gen_)
    }
}

/// A PDF name, without its slash. Names are bytes; most are plain ASCII.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(pub SmallVec<[u8; 16]>);

impl Name {
    pub fn new(b: impl AsRef<[u8]>) -> Self {
        Self(SmallVec::from_slice(b.as_ref()))
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn text(&self) -> String {
        String::from_utf8(self.0.to_vec())
            .unwrap_or_else(|_| self.0.iter().map(|&b| b as char).collect())
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "/{}", self.text())
    }
}
impl From<&str> for Name {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}
impl PartialEq<str> for Name {
    fn eq(&self, o: &str) -> bool {
        self.0.as_slice() == o.as_bytes()
    }
}
impl PartialEq<&str> for Name {
    fn eq(&self, o: &&str) -> bool {
        self.0.as_slice() == o.as_bytes()
    }
}

/// A dictionary that keeps its order.
#[derive(Clone, PartialEq, Default)]
pub struct Dict(pub Vec<(Name, Obj)>);

impl fmt::Debug for Dict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.0.iter().map(|(k, v)| (k, v))).finish()
    }
}

impl Dict {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn get(&self, k: &str) -> Option<&Obj> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }
    pub fn get_name(&self, k: &Name) -> Option<&Obj> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }
    pub fn get_mut(&mut self, k: &str) -> Option<&mut Obj> {
        self.0.iter_mut().find(|(n, _)| n == k).map(|(_, v)| v)
    }
    pub fn has(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    pub fn set(&mut self, k: &str, v: impl Into<Obj>) -> &mut Self {
        self.set_name(Name::from(k), v)
    }
    pub fn set_name(&mut self, k: Name, v: impl Into<Obj>) -> &mut Self {
        let v = v.into();
        match self.0.iter_mut().find(|(n, _)| *n == k) {
            Some(e) => e.1 = v,
            None => self.0.push((k, v)),
        }
        self
    }
    pub fn with(mut self, k: &str, v: impl Into<Obj>) -> Self {
        self.set(k, v);
        self
    }
    pub fn remove(&mut self, k: &str) -> Option<Obj> {
        let i = self.0.iter().position(|(n, _)| n == k)?;
        Some(self.0.remove(i).1)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Obj)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
    pub fn keys(&self) -> impl Iterator<Item = &Name> {
        self.0.iter().map(|(k, _)| k)
    }
    /// Direct (not referenced) values.
    pub fn name(&self, k: &str) -> Option<&Name> {
        self.get(k)?.as_name()
    }
    pub fn id(&self, k: &str) -> Option<Id> {
        self.get(k)?.as_ref_id()
    }
    pub fn is(&self, k: &str, v: &str) -> bool {
        self.name(k).is_some_and(|n| n == v)
    }
}

/// The still encoded bytes of a stream: new data, or a stretch of the file.
#[derive(Clone)]
pub enum Data {
    Owned(Arc<[u8]>),
    File(PdfData, Range<usize>),
}

impl Data {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Owned(d) => d,
            Self::File(d, r) => d.as_ref().get(r.clone()).unwrap_or(&[]),
        }
    }
    pub fn len(&self) -> usize {
        self.bytes().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
impl From<Vec<u8>> for Data {
    fn from(v: Vec<u8>) -> Self {
        Self::Owned(v.into())
    }
}
impl PartialEq for Data {
    fn eq(&self, o: &Self) -> bool {
        self.bytes() == o.bytes()
    }
}

/// A stream: a dictionary and its data, still encoded as its `Filter` says.
#[derive(Clone, PartialEq)]
pub struct Stream {
    pub dict: Dict,
    pub data: Data,
}

impl Stream {
    /// A new stream, compressed when that helps.
    pub fn new(mut dict: Dict, data: &[u8]) -> Self {
        dict.remove("Filter");
        dict.remove("DecodeParms");
        if data.len() > 60 {
            let z = deflate(data);
            if z.len() + 20 < data.len() {
                dict.set("Filter", Name::from("FlateDecode"));
                return Self { dict, data: z.into() };
            }
        }
        Self { dict, data: data.to_vec().into() }
    }
    /// A stream whose data is already encoded as the dictionary says.
    pub fn raw(dict: Dict, data: Vec<u8>) -> Self {
        Self { dict, data: data.into() }
    }
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} stream({} bytes)", self.dict, self.data.len())
    }
}

pub fn deflate(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(
        Vec::with_capacity(data.len() / 3 + 64),
        flate2::Compression::new(6),
    );
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

pub fn inflate(data: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut out = vec![];
    let _ = flate2::read::ZlibDecoder::new(data).read_to_end(&mut out);
    out
}

/// Any PDF object.
#[derive(Clone, PartialEq, Default)]
pub enum Obj {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Str(Vec<u8>),
    Name(Name),
    Arr(Vec<Obj>),
    Dict(Dict),
    Stream(Arc<Stream>),
    Ref(Id),
}

impl fmt::Debug for Obj {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => write!(f, "null"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Int(i) => write!(f, "{i}"),
            Self::Real(r) => write!(f, "{r}"),
            Self::Str(s) => write!(f, "({})", String::from_utf8_lossy(s)),
            Self::Name(n) => write!(f, "{n:?}"),
            Self::Arr(a) => f.debug_list().entries(a).finish(),
            Self::Dict(d) => write!(f, "{d:?}"),
            Self::Stream(s) => write!(f, "{s:?}"),
            Self::Ref(i) => write!(f, "{i:?}"),
        }
    }
}

impl Obj {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(i) => Some(*i as f64),
            Self::Real(r) => Some(*r),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            Self::Real(r) => Some(r.round() as i64),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        if let Self::Bool(b) = self { Some(*b) } else { None }
    }
    pub fn as_name(&self) -> Option<&Name> {
        if let Self::Name(n) = self { Some(n) } else { None }
    }
    pub fn as_str(&self) -> Option<&[u8]> {
        if let Self::Str(s) = self { Some(s) } else { None }
    }
    pub fn as_arr(&self) -> Option<&[Obj]> {
        if let Self::Arr(a) = self { Some(a) } else { None }
    }
    /// The dictionary of a dictionary or a stream.
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Self::Dict(d) => Some(d),
            Self::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }
    pub fn as_dict_mut(&mut self) -> Option<&mut Dict> {
        match self {
            Self::Dict(d) => Some(d),
            Self::Stream(s) => Some(&mut Arc::make_mut(s).dict),
            _ => None,
        }
    }
    pub fn as_stream(&self) -> Option<&Arc<Stream>> {
        if let Self::Stream(s) = self { Some(s) } else { None }
    }
    pub fn as_ref_id(&self) -> Option<Id> {
        if let Self::Ref(i) = self { Some(*i) } else { None }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
    /// Text of a text string, whichever way it is encoded.
    pub fn text(&self) -> Option<String> {
        match self {
            Self::Str(s) => Some(decode_text(s)),
            Self::Name(n) => Some(n.text()),
            _ => None,
        }
    }
    /// Call `f` on every reference inside this object.
    pub fn refs(&self, f: &mut dyn FnMut(Id)) {
        match self {
            Self::Ref(i) => f(*i),
            Self::Arr(a) => a.iter().for_each(|o| o.refs(f)),
            Self::Dict(d) => d.0.iter().for_each(|(_, o)| o.refs(f)),
            Self::Stream(s) => s.dict.0.iter().for_each(|(_, o)| o.refs(f)),
            _ => {}
        }
    }
    /// The same object with every reference replaced by what `f` returns.
    pub fn map_refs(&self, f: &mut dyn FnMut(Id) -> Obj) -> Obj {
        match self {
            Self::Ref(i) => f(*i),
            Self::Arr(a) => Self::Arr(a.iter().map(|o| o.map_refs(f)).collect()),
            Self::Dict(d) => Self::Dict(Dict(
                d.0.iter().map(|(k, o)| (k.clone(), o.map_refs(f))).collect(),
            )),
            Self::Stream(s) => Self::Stream(Arc::new(Stream {
                dict: Dict(s.dict.0.iter().map(|(k, o)| (k.clone(), o.map_refs(f))).collect()),
                data: s.data.clone(),
            })),
            o => o.clone(),
        }
    }

    pub(crate) fn from_h(o: &HObject<'_>, file: &PdfData) -> Obj {
        match o {
            HObject::Null(_) => Self::Null,
            HObject::Boolean(b) => Self::Bool(*b),
            HObject::Number(n) => {
                let f = n.as_f64();
                if f.fract() == 0. && f.abs() < 9e15 { Self::Int(f as i64) } else { Self::Real(f) }
            }
            HObject::String(s) => Self::Str(s.as_bytes().to_vec()),
            HObject::Name(n) => Self::Name(Name::new(n.as_ref() as &[u8])),
            HObject::Dict(d) => Self::Dict(dict_from_h(d, file)),
            HObject::Array(a) => {
                Self::Arr(a.raw_iter().map(|o| maybe(o, file)).collect())
            }
            HObject::Stream(s) => {
                let mut dict = dict_from_h(s.dict(), file);
                dict.remove("Length");
                let raw = s.raw_data();
                let data = match raw {
                    std::borrow::Cow::Borrowed(b) => {
                        let base = file.as_ref();
                        let (a, p) = (base.as_ptr() as usize, b.as_ptr() as usize);
                        if p >= a && p + b.len() <= a + base.len() {
                            Data::File(file.clone(), p - a..p - a + b.len())
                        } else {
                            Data::Owned(b.into())
                        }
                    }
                    std::borrow::Cow::Owned(v) => {
                        // The data was encrypted and is not any more.
                        strip_crypt(&mut dict);
                        v.into()
                    }
                };
                Self::Stream(Arc::new(Stream { dict, data }))
            }
        }
    }
}

fn strip_crypt(d: &mut Dict) {
    if d.is("Filter", "Crypt") {
        d.remove("Filter");
        d.remove("DecodeParms");
    } else if let Some(Obj::Arr(a)) = d.get_mut("Filter")
        && a.first().and_then(Obj::as_name).is_some_and(|n| n == "Crypt")
    {
        a.remove(0);
        if let Some(Obj::Arr(p)) = d.get_mut("DecodeParms")
            && !p.is_empty()
        {
            p.remove(0);
        }
    }
}

fn maybe(o: MaybeRef<HObject<'_>>, file: &PdfData) -> Obj {
    match o {
        MaybeRef::Ref(r) => Obj::Ref(ObjectIdentifier::from(r).into()),
        MaybeRef::NotRef(o) => Obj::from_h(&o, file),
    }
}

fn dict_from_h(d: &hayro_syntax::object::Dict<'_>, file: &PdfData) -> Dict {
    Dict(d.entries().map(|(k, v)| (Name::new(k.as_ref() as &[u8]), maybe(v, file))).collect())
}

macro_rules! from {
    ($($t:ty => |$v:ident| $e:expr),* $(,)?) => {$(
        impl From<$t> for Obj { fn from($v: $t) -> Obj { $e } }
    )*};
}
from! {
    bool => |v| Obj::Bool(v),
    i64 => |v| Obj::Int(v),
    i32 => |v| Obj::Int(v as i64),
    u32 => |v| Obj::Int(v as i64),
    usize => |v| Obj::Int(v as i64),
    f64 => |v| if v.fract() == 0. && v.abs() < 9e15 { Obj::Int(v as i64) } else { Obj::Real(v) },
    f32 => |v| Obj::from(v as f64),
    Name => |v| Obj::Name(v),
    Dict => |v| Obj::Dict(v),
    Stream => |v| Obj::Stream(Arc::new(v)),
    Arc<Stream> => |v| Obj::Stream(v),
    Id => |v| Obj::Ref(v),
    Vec<Obj> => |v| Obj::Arr(v),
    Vec<u8> => |v| Obj::Str(v),
    kurbo::Rect => |r| Obj::Arr(vec![r.x0.into(), r.y0.into(), r.x1.into(), r.y1.into()]),
    kurbo::Affine => |m| nums(&m.as_coeffs()),
}

/// A name object.
pub fn name(s: &str) -> Obj {
    Obj::Name(Name::from(s))
}
/// An array of numbers.
pub fn nums(v: &[f64]) -> Obj {
    Obj::Arr(v.iter().map(|&f| f.into()).collect())
}
/// A text string: plain when it can be, otherwise UTF-16.
pub fn text(s: &str) -> Obj {
    Obj::Str(encode_text(s))
}

/// Build a dictionary: `dict!{"Type" => name("Page"), "Rotate" => 90}`.
#[macro_export]
macro_rules! dict {
    ($($k:expr => $v:expr),* $(,)?) => {{
        #[allow(unused_mut)]
        let mut d = $crate::obj::Dict::new();
        $( d.set($k, $v); )*
        d
    }};
}

const PDF_DOC_HIGH: [char; 33] = [
    '•', '†', '‡', '…', '—', '–', 'ƒ', '⁄', '‹', '›', '−', '‰', '„', '“', '”', '‘', '’', '‚', '™',
    'ﬁ', 'ﬂ', 'Ł', 'Œ', 'Š', 'Ÿ', 'Ž', 'ı', 'ł', 'œ', 'š', 'ž', '\u{fffd}', '€',
];
const PDF_DOC_LOW: [char; 8] = ['˘', 'ˇ', 'ˆ', '˙', '˝', '˛', '˚', '˜'];

/// Decode a PDF text string.
pub fn decode_text(b: &[u8]) -> String {
    let u16s = |b: &[u8], be: bool| {
        let v: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
            .collect();
        // Language marks (ESC .. ESC) are dropped.
        let mut out = vec![];
        let mut skip = false;
        for c in v {
            if c == 0x1b {
                skip = !skip;
            } else if !skip {
                out.push(c);
            }
        }
        String::from_utf16_lossy(&out)
    };
    if b.starts_with(&[0xfe, 0xff]) {
        u16s(&b[2..], true)
    } else if b.starts_with(&[0xff, 0xfe]) {
        u16s(&b[2..], false)
    } else if b.starts_with(&[0xef, 0xbb, 0xbf]) {
        String::from_utf8_lossy(&b[3..]).into_owned()
    } else {
        b.iter()
            .map(|&c| match c {
                0x18..=0x1f => PDF_DOC_LOW[(c - 0x18) as usize],
                0x80..=0xa0 => PDF_DOC_HIGH[(c - 0x80) as usize],
                c => c as char,
            })
            .collect()
    }
}

/// Encode a PDF text string.
pub fn encode_text(s: &str) -> Vec<u8> {
    let plain: Option<Vec<u8>> = s
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' | ' '..='~' | '\u{a1}'..='\u{ff}' => Some(c as u32 as u8),
            c => PDF_DOC_HIGH.iter().position(|&h| h == c && h != '\u{fffd}').map(|i| 0x80 + i as u8),
        })
        .collect();
    match plain {
        Some(p) if !p.starts_with(&[0xfe, 0xff]) && !p.starts_with(&[0xef, 0xbb, 0xbf]) => p,
        _ => {
            let mut v = vec![0xfe, 0xff];
            s.encode_utf16().for_each(|c| v.extend(c.to_be_bytes()));
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_strings() {
        for s in ["Hello", "Café £5", "Ünïcode • “quotes” €", "مرحبا", "日本語", "a\nb"] {
            assert_eq!(decode_text(&encode_text(s)), s);
        }
        assert_eq!(encode_text("Hello"), b"Hello");
    }
}
