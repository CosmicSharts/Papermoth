//! Making files smaller, and showing what takes up the space.

use crate::content::{Ins, ItemKind, Lexer, op};
use crate::crypt::sha256;
use crate::doc::Doc;
use crate::images::{self, Pixels, image_dict, pack};
use crate::obj::*;
use crate::render::Painter;
use rustc_hash::{FxHashMap, FxHashSet};

type Step<'a> = &'a (dyn Fn() -> bool + Sync);

/// How fine pictures stay.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// Pictures finer than this (dots per inch) are made coarser.
    pub dpi: f64,
    /// Quality of photos, 1 to 100.
    pub quality: u8,
    pub gray: bool,
    /// Leave pictures in printing colors alone.
    pub keep_cmyk: bool,
}
impl Level {
    pub fn new(dpi: f64, quality: u8) -> Self {
        Self { dpi, quality, gray: false, keep_cmyk: false }
    }
}

/// What may be done to make a file smaller.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// `None` leaves all pictures as they are.
    pub level: Option<Level>,
    /// Pack everything tighter, without any loss.
    pub pack: bool,
    /// Keep only one of things that are there several times.
    pub merge: bool,
    /// Small pictures of pages, private notes of other programs.
    pub extras: bool,
    /// Fonts and pictures that a page lists but does not show.
    pub unused: bool,
    /// Tags for screen readers.
    pub tags: bool,
}
impl Options {
    pub fn usual() -> Self {
        Self { level: Some(Level::new(150., 75)), ..Self::lossless() }
    }
    pub fn lossless() -> Self {
        Self { level: None, pack: true, merge: true, extras: true, unused: true, tags: false }
    }
}

/// A document with everything done but the pictures, and the pictures for each level.
pub struct Small {
    pub doc: Doc,
    /// For each level: the new objects of its pictures, and how large they are.
    pub levels: Vec<Vec<(Id, Obj)>>,
    /// Pictures and how large each one was.
    pub before: Vec<(Id, usize)>,
    /// Where the picture that changes most can be seen: its page and itself.
    pub show: Option<(Id, Id)>,
}
impl Small {
    pub fn at(&self, level: usize) -> Doc {
        let mut d = self.doc.clone();
        for (id, o) in self.levels.get(level).into_iter().flatten() {
            d.set(*id, o.clone());
        }
        d
    }
}

/// Make a document smaller in place.
pub fn optimize(doc: &mut Doc, _: &mut Painter, o: &Options, step: &mut dyn FnMut(usize) -> bool) {
    let levels: Vec<Level> = o.level.iter().cloned().collect();
    if let Some(s) = shrink(doc, &levels, o, &|| true) {
        *doc = s.at(0);
    }
    step(0);
}

/// How many steps the work will report.
pub fn steps(doc: &Doc) -> usize {
    doc.page_count() * 2
}

pub fn shrink(doc: &Doc, levels: &[Level], o: &Options, step: Step) -> Option<Small> {
    let mut d = doc.clone();
    let pages = d.page_ids();
    if o.extras {
        drop_extras(&mut d);
    }
    if o.tags {
        drop_tags(&mut d);
    }
    if o.unused {
        lean(&mut d, &pages);
    }
    // How large every picture is shown at most, and where.
    let mut placed: FxHashMap<Id, (f64, f64, Id)> = FxHashMap::default();
    let mut order = vec![];
    if !levels.is_empty() {
        let all = crate::par::each(&pages, step, |p, _, id| {
            let s = p.scene(&d, *id, true, &Default::default());
            let mut v = vec![];
            for i in &s.items {
                if let ItemKind::Image { id: Some(x), mask: false, .. } = i.kind {
                    let c = i.ctm.as_coeffs();
                    v.push((x, c[0].hypot(c[1]), c[2].hypot(c[3])));
                }
            }
            v
        })?;
        for (p, v) in pages.iter().zip(all) {
            for (x, w, h) in v {
                let e = placed.entry(x).or_insert_with(|| {
                    order.push(x);
                    (0., 0., *p)
                });
                if w * h > e.0 * e.1 {
                    e.2 = *p;
                }
                (e.0, e.1) = (e.0.max(w), e.1.max(h));
            }
        }
    }
    let known: FxHashSet<Id> = order.iter().copied().collect();
    let done = std::sync::atomic::AtomicUsize::new(0);
    // The second half of the steps is shared by the pictures.
    let half = pages.len().max(1);
    let some = |n: usize| {
        let k = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (a, b) = (k * half / n.max(1), (k + 1) * half / n.max(1));
        (a..b).all(|_| step())
    };
    let n = order.len();
    let new = crate::par::each(&order, &|| some(n), |p, _, id| {
        let (w, h, _) = placed[id];
        one(&d, p, *id, w, h, levels)
    })?;
    let mut out = Small { doc: Doc::blank(), levels: levels.iter().map(|_| vec![]).collect(), before: vec![], show: None };
    let mut most = 0;
    for (id, r) in order.iter().zip(new) {
        let Some((before, v)) = r else { continue };
        out.before.push((*id, before));
        for (k, objs) in v.into_iter().enumerate() {
            let len: usize = objs.iter().map(weight).sum();
            let mut it = objs.into_iter();
            let Some(mut main) = it.next() else { continue };
            // The opacity of a picture is a picture of its own.
            if let Some(mask) = it.next()
                && let Obj::Stream(s) = &main
            {
                let m = d.reserve();
                let mut s = (**s).clone();
                s.dict.set("SMask", m);
                main = s.into();
                out.levels[k].push((m, mask));
            }
            out.levels[k].push((*id, main));
            if before.saturating_sub(len) > most {
                most = before - len;
                out.show = Some((placed[id].2, *id));
            }
        }
    }
    if o.pack {
        tighter(&mut d, &known)?;
    }
    if o.merge {
        merge(&mut d, &known);
    }
    out.doc = d;
    Some(out)
}

fn weight(o: &Obj) -> usize {
    match o {
        Obj::Stream(s) => s.data.len() + 120,
        _ => 0,
    }
}

/// The picture for each level: the object itself, then its opacity if it has any. Empty where the old one is better.
#[allow(clippy::type_complexity)]
fn one(doc: &Doc, p: &mut Painter, id: Id, w: f64, h: f64, levels: &[Level]) -> Option<(usize, Vec<Vec<Obj>>)> {
    let o = doc.get(id);
    let s = o.as_stream()?;
    let d = &s.dict;
    let (iw, ih) = (doc.int(d, "Width")?, doc.int(d, "Height")?);
    let bits = doc.int(d, "BitsPerComponent").unwrap_or(8);
    let mask = doc.key(d, "SMask");
    let before = s.data.len() + mask.as_stream().map_or(0, |m| m.data.len());
    // Line art in two tones is small already, and small pictures are not worth it.
    if before < 3000 || bits == 1 || iw < 8 || ih < 8 || w < 0.5 || h < 0.5 {
        return None;
    }
    if doc.key(d, "Mask").as_arr().is_some() || mask.as_stream().is_some_and(|m| m.dict.has("Matte")) {
        return None;
    }
    let cmyk = {
        let c = doc.key(d, "ColorSpace");
        c.as_name().is_some_and(|n| n == "DeviceCMYK")
            || c.as_arr().and_then(|a| a.get(1)).is_some_and(|x| doc.res(x).as_stream().is_some_and(|s| doc.int(&s.dict, "N") == Some(4)))
    };
    // The picture without its opacity.
    let mut tmp = doc.clone();
    let mut bare: Stream = (**s).clone();
    bare.dict.remove("SMask");
    bare.dict.remove("Mask");
    tmp.set(id, bare);
    let full = p.image(&tmp, id)?;
    let alpha = match d.get("SMask").and_then(|m| m.as_ref_id()) {
        Some(m) => Some(images::gray(&p.image(doc, m)?)),
        None if !mask.is_null() => return None,
        None => None,
    };
    let is_jpeg = {
        let f = doc.key(d, "Filter");
        let hit = |n: &Name| n == "DCTDecode" || n == "JPXDecode";
        match &*f {
            Obj::Name(n) => hit(n),
            Obj::Arr(v) => v.last().and_then(Obj::as_name).is_some_and(hit),
            _ => false,
        }
    };
    let flat = few_colors(&full);
    let out = levels
        .iter()
        .map(|l| {
            if cmyk && l.keep_cmyk {
                return vec![];
            }
            // Only when it is clearly finer than wanted.
            let k = (iw as f64 / (w / 72.)).min(ih as f64 / (h / 72.)) / l.dpi;
            let k = if k > 1.25 { k } else { 1. };
            let size = |n: i64| ((n as f64 / k).round() as u32).max(1);
            let small = if k > 1. { images::shrink(&full, size(iw), size(ih)) } else { full.clone() };
            let small = if l.gray { images::gray(&small) } else { small };
            let mut v = vec![store(&small, l.quality, flat)];
            if let Some(a) = &alpha {
                let a = if k > 1. { images::shrink(a, size(iw).min(a.w), size(ih).min(a.h)) } else { a.clone() };
                v.push(store(&a, l.quality.max(80), few_colors(&a)));
            }
            let after: usize = v.iter().map(weight).sum();
            // Photos lose a little each time they are written, so it must be worth it.
            let enough = if k > 1. || l.gray { 0.9 } else if is_jpeg { 0.65 } else { 0.85 };
            if (after as f64) < before as f64 * enough { v } else { vec![] }
        })
        .collect();
    Some((before, out))
}

/// Drawings and pictures of screens have few colors; for those a photo format is wrong.
fn few_colors(p: &Pixels) -> bool {
    let n = p.n;
    let count = p.data.len() / n;
    let step = (count / 60_000).max(1);
    let mut seen: FxHashSet<[u8; 3]> = FxHashSet::default();
    let mut same = 0;
    let mut i = 0;
    let mut looked = 0;
    while i < count {
        let c = |i: usize| if n == 1 { [p.data[i]; 3] } else { [p.data[i * n], p.data[i * n + 1], p.data[i * n + 2]] };
        let a = c(i);
        // Areas of exactly one color never happen in photos.
        same += (i + 1 < count && c(i + 1) == a) as usize;
        looked += 1;
        if seen.len() < 5000 {
            seen.insert(a);
        }
        i += step;
    }
    seen.len() < 256 && n > 1 || same * 10 > looked * 8
}

/// Pixels as an object, in whichever way is smallest without looking worse.
fn store(p: &Pixels, quality: u8, flat: bool) -> Obj {
    let (w, h, n) = (p.w as usize, p.h as usize, p.n);
    let space = if n == 1 { "DeviceGray" } else { "DeviceRGB" };
    let photo = || {
        let j = images::to_jpeg(p, quality);
        Obj::from(Stream::raw(image_dict(w, h, space).with("Filter", name("DCTDecode")), j))
    };
    if !flat {
        return photo();
    }
    let exact = match palette(p) {
        Some(o) => o,
        None => {
            let (d, parms) = pack(&p.data, w, n);
            Obj::from(Stream::raw(image_dict(w, h, space).with("Filter", name("FlateDecode")).with("DecodeParms", parms), d))
        }
    };
    let j = photo();
    // Exact pixels are worth some room.
    if weight(&exact) < weight(&j) * 3 / 2 { exact } else { j }
}

/// Up to 256 colors are stored as a list and one number for each dot.
fn palette(p: &Pixels) -> Option<Obj> {
    if p.n != 3 {
        return None;
    }
    let mut at: FxHashMap<[u8; 3], u8> = FxHashMap::default();
    let mut list: Vec<u8> = vec![];
    let mut out = Vec::with_capacity(p.data.len() / 3);
    for c in p.data.chunks_exact(3) {
        let c = [c[0], c[1], c[2]];
        let i = match at.get(&c) {
            Some(i) => *i,
            None => {
                if at.len() == 256 {
                    return None;
                }
                let i = at.len() as u8;
                at.insert(c, i);
                list.extend(c);
                i
            }
        };
        out.push(i);
    }
    // Few colors fit into fewer bits.
    let (w, n) = (p.w as usize, at.len());
    let bits = if n <= 2 { 1 } else if n <= 4 { 2 } else if n <= 16 { 4 } else { 8 };
    let data: Vec<u8> = if bits == 8 {
        out
    } else {
        out.chunks(w).flat_map(|r| r.chunks(8 / bits).map(|c| c.iter().enumerate().fold(0u8, |b, (i, v)| b | v << (8 - bits * (i + 1)))).collect::<Vec<_>>()).collect()
    };
    let hi = (list.len() / 3) as i64 - 1;
    let dict = image_dict(w, p.h as usize, "DeviceRGB")
        .with("ColorSpace", vec![Obj::from(name("Indexed")), name("DeviceRGB").into(), hi.into(), Obj::Str(list)])
        .with("BitsPerComponent", bits as i64)
        .with("Filter", name("FlateDecode"));
    Some(Stream::raw(dict, deflate_best(&data)).into())
}

// ---- Without any loss --------------------------------------------------------------------

/// Pack streams that are not packed, or not well.
fn tighter(d: &mut Doc, skip: &FxHashSet<Id>) -> Option<()> {
    let ids: Vec<Id> = d.used_objects().into_iter().filter(|i| !skip.contains(i) && d.get(*i).as_stream().is_some_and(|s| s.data.len() > 80)).collect();
    let new = crate::par::each(&ids, &|| true, |_, _, id| {
        let o = d.get(*id);
        let s = o.as_stream()?;
        let f = d.key(&s.dict, "Filter");
        let names: Vec<Name> = match &*f {
            Obj::Name(n) => vec![n.clone()],
            Obj::Arr(v) => v.iter().filter_map(|n| d.res(n).as_name().cloned()).collect(),
            _ => vec![],
        };
        // The text that programs look for stays readable.
        if s.dict.name("Type").is_some_and(|t| t == "Metadata") {
            return None;
        }
        let old = s.data.len();
        if names.len() == 1 && names[0] == "FlateDecode" {
            let plain = inflate(s.data.bytes());
            if plain.is_empty() || plain.len() > 200 << 20 {
                return None;
            }
            let z = deflate_best(&plain);
            return (z.len() + old / 50 < old).then(|| Obj::from(Stream::raw(s.dict.clone(), z)));
        }
        const PLAIN: [&str; 5] = ["FlateDecode", "LZWDecode", "ASCII85Decode", "ASCIIHexDecode", "RunLengthDecode"];
        if !names.iter().all(|n| PLAIN.iter().any(|p| n == p)) {
            return None;
        }
        let plain = d.stream_data(s)?;
        let z = deflate_best(&plain);
        let mut dict = s.dict.clone();
        dict.remove("DecodeParms");
        dict.set("Filter", name("FlateDecode"));
        (z.len() + 20 < old).then(|| Obj::from(Stream::raw(dict, z)))
    })?;
    for (id, o) in ids.into_iter().zip(new) {
        if let Some(o) = o {
            d.set(id, o);
        }
    }
    Some(())
}

fn deflate_best(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(Vec::with_capacity(data.len() / 3 + 64), flate2::Compression::best());
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// Things without a place of their own in the document, so that one can stand for many.
fn alike(d: &Doc, o: &Obj) -> bool {
    match o {
        Obj::Stream(s) => {
            let t = s.dict.name("Type");
            let not = t.is_some_and(|t| t == "Metadata" || t == "EmbeddedFile" || t == "ObjStm" || t == "XRef");
            !not && !s.dict.has("StructParent") && !s.dict.has("StructParents") && !s.dict.has("OC")
        }
        Obj::Dict(x) => {
            let t = x.name("Type");
            let known = t.is_some_and(|t| ["Font", "FontDescriptor", "ExtGState", "Encoding"].iter().any(|n| t == n));
            const RES: [&str; 8] = ["Font", "XObject", "ExtGState", "ColorSpace", "Pattern", "Shading", "ProcSet", "Properties"];
            known || !x.is_empty() && x.keys().all(|k| RES.iter().any(|r| k == r))
        }
        Obj::Arr(v) => {
            const SPACES: [&str; 6] = ["ICCBased", "Separation", "Indexed", "DeviceN", "CalRGB", "Lab"];
            v.first().and_then(|n| d.res(n).as_name().cloned()).is_some_and(|n| SPACES.iter().any(|s| n == *s)) || !v.is_empty() && v.iter().all(|x| x.as_f64().is_some())
        }
        _ => false,
    }
}

/// Keep one of everything that is there several times.
fn merge(d: &mut Doc, skip: &FxHashSet<Id>) -> usize {
    let mut n = 0;
    // Fonts are the same only after their files are, so this takes a few rounds.
    for _ in 0..5 {
        let ids = d.used_objects();
        let mut first: FxHashMap<[u8; 32], Id> = FxHashMap::default();
        let mut to: FxHashMap<Id, Id> = FxHashMap::default();
        for id in &ids {
            let o = d.get(*id);
            if skip.contains(id) || !alike(d, &o) {
                continue;
            }
            let mut b = vec![];
            match &*o {
                Obj::Stream(s) => {
                    let mut x = s.dict.clone();
                    x.remove("Length");
                    crate::write::write_obj(&mut b, &Obj::Dict(x), None);
                    b.extend(s.data.bytes());
                }
                o => crate::write::write_obj(&mut b, o, None),
            }
            match first.entry(sha256(&[&b])) {
                std::collections::hash_map::Entry::Occupied(e) => {
                    to.insert(*id, *e.get());
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(*id);
                }
            }
        }
        if to.is_empty() {
            break;
        }
        n += to.len();
        for id in &ids {
            if to.contains_key(id) {
                continue;
            }
            let o = d.get(*id);
            let mut hit = false;
            o.refs(&mut |r| hit |= to.contains_key(&r));
            if hit {
                let new = o.map_refs(&mut |r| Obj::Ref(*to.get(&r).unwrap_or(&r)));
                d.set(*id, new);
            }
        }
        to.keys().for_each(|id| d.delete(*id));
    }
    n
}

/// Small pictures of pages, and notes that programs keep for themselves.
fn drop_extras(d: &mut Doc) {
    for id in d.used_objects() {
        let o = d.get(id);
        let x = match &*o {
            Obj::Dict(x) => x,
            Obj::Stream(s) => &s.dict,
            _ => continue,
        };
        let page = x.name("Type").is_some_and(|t| t == "Page");
        let picture = x.name("Subtype").is_some_and(|t| t == "Image" || t == "Form");
        let hit = x.has("PieceInfo") || page && x.has("Thumb") || picture && (x.has("Metadata") || x.has("Alternates") || x.has("OPI"));
        if hit {
            d.edit(id, |x| {
                x.remove("PieceInfo");
                if page {
                    x.remove("Thumb");
                }
                if picture {
                    ["Metadata", "Alternates", "OPI"].iter().for_each(|k| {
                        x.remove(k);
                    });
                }
            });
        }
    }
}

fn drop_tags(d: &mut Doc) {
    let c = d.root();
    d.edit(c, |x| {
        x.remove("StructTreeRoot");
        x.remove("MarkInfo");
    });
    for p in d.page_ids().iter() {
        d.edit(*p, |x| {
            x.remove("StructParents");
        });
    }
}

// ---- What pages do not use ---------------------------------------------------------------

const KINDS: [&str; 7] = ["Font", "XObject", "ExtGState", "ColorSpace", "Pattern", "Shading", "Properties"];

/// The names that some content uses, with the kind of each.
fn names(data: &[u8], out: &mut FxHashSet<(u8, Name)>) {
    let mut l = Lexer::new(data);
    let mut i = Ins::default();
    while l.next(&mut i) {
        let at = |k: usize| i.args.get(k).and_then(Obj::as_name).cloned();
        let last = i.args.last().and_then(Obj::as_name).cloned();
        let hit = match i.op {
            op::Tf => at(0).map(|n| (0, n)),
            op::Do => last.map(|n| (1, n)),
            op::gs => last.map(|n| (2, n)),
            op::cs | op::CS => last.map(|n| (3, n)),
            op::scn | op::SCN => last.map(|n| (4, n)),
            op::sh => last.map(|n| (5, n)),
            op::BDC | op::DP => at(1).map(|n| (6, n)),
            _ => None,
        };
        if let Some(h) = hit {
            out.insert(h);
        }
        if i.inline.is_some()
            && let Some(d) = i.args.first().and_then(Obj::as_dict)
        {
            for k in ["CS", "ColorSpace"] {
                if let Some(n) = d.get(k).and_then(Obj::as_name) {
                    out.insert((3, n.clone()));
                }
            }
        }
    }
}

/// Take from the list of fonts, pictures and so on of each page what it does not use. Many programs
/// give every page the list of the whole document, so that a single page would carry all of it.
pub fn lean(d: &mut Doc, pages: &[Id]) {
    let mut made: FxHashMap<(Vec<u8>, Vec<(u8, Name)>), Option<Id>> = FxHashMap::default();
    for p in pages {
        let res = d.page_attr(*p, "Resources");
        let from = match &res {
            Obj::Ref(i) => {
                let mut b = i.num.to_le_bytes().to_vec();
                b.push(0);
                b
            }
            o => {
                let mut b = vec![];
                crate::write::write_obj(&mut b, o, None);
                b
            }
        };
        let r = d.res(&res);
        let Some(r) = r.as_dict().cloned() else { continue };
        let content = d.page_content(*p);
        let mut used = FxHashSet::default();
        names(&content, &mut used);
        // Groups without a list of their own use that of the page.
        let forms = d.dict_of(&r, "XObject");
        let mut todo: Vec<Name> = used.iter().filter(|u| u.0 == 1).map(|u| u.1.clone()).collect();
        let mut seen: FxHashSet<Id> = FxHashSet::default();
        while let Some(n) = todo.pop() {
            let Some(id) = forms.get_name(&n).and_then(Obj::as_ref_id) else { continue };
            let o = d.get(id);
            let Some(s) = o.as_stream() else { continue };
            if !s.dict.name("Subtype").is_some_and(|t| t == "Form") || s.dict.has("Resources") || !seen.insert(id) {
                continue;
            }
            let mut more = FxHashSet::default();
            if let Some(b) = d.data(id) {
                names(&b, &mut more);
            }
            todo.extend(more.iter().filter(|u| u.0 == 1).map(|u| u.1.clone()));
            used.extend(more);
        }
        let mut key: Vec<(u8, Name)> = used.iter().cloned().collect();
        key.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.as_bytes().cmp(b.1.as_bytes())));
        let k = (from, key);
        let new = match made.get(&k) {
            Some(n) => *n,
            None => {
                let mut out = Dict::new();
                let mut less = false;
                for (name, v) in r.iter() {
                    let Some(kind) = KINDS.iter().position(|k| name == k) else {
                        out.set_name(name.clone(), v.clone());
                        continue;
                    };
                    let all = d.res(v);
                    let Some(all) = all.as_dict() else { continue };
                    let mut keep = Dict::new();
                    for (n, v) in all.iter() {
                        // These stand in for colors without being named.
                        let always = kind == 3 && n.as_bytes().starts_with(b"Default");
                        if always || used.contains(&(kind as u8, n.clone())) {
                            keep.set_name(n.clone(), v.clone());
                        }
                    }
                    less |= keep.len() < all.len();
                    if !keep.is_empty() {
                        out.set_name(name.clone(), keep);
                    }
                }
                let n = less.then(|| d.add(out));
                made.insert(k, n);
                n
            }
        };
        if let Some(n) = new {
            d.edit(*p, |x| {
                x.set("Resources", n);
            });
        }
    }
}

// ---- What takes up the space -------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Part {
    Pictures,
    Fonts,
    Content,
    Notes,
    Tags,
    Files,
    Outline,
    Colors,
    Meta,
    Rest,
}
impl Part {
    pub const ALL: [Part; 10] = [Part::Pictures, Part::Fonts, Part::Content, Part::Notes, Part::Tags, Part::Files, Part::Outline, Part::Colors, Part::Meta, Part::Rest];
    pub fn title(self) -> &'static str {
        match self {
            Self::Pictures => "Pictures",
            Self::Fonts => "Fonts",
            Self::Content => "Text and drawings",
            Self::Notes => "Comments and form fields",
            Self::Tags => "Tags for screen readers",
            Self::Files => "Attached files",
            Self::Outline => "Bookmarks and links",
            Self::Colors => "Color profiles",
            Self::Meta => "Notes about the document",
            Self::Rest => "Everything else",
        }
    }
}

/// How the size of the file is made up: bytes and number of things of each kind.
pub fn audit(d: &Doc) -> Vec<(Part, usize, usize)> {
    let mut sum: FxHashMap<Part, (usize, usize, usize)> = FxHashMap::default();
    let mut seen: FxHashSet<Id> = FxHashSet::default();
    let mut todo: Vec<(Id, Part)> = vec![];
    for (k, o) in d.trailer().iter() {
        if k != "Encrypt" {
            o.refs(&mut |i| todo.push((i, Part::Rest)));
        }
    }
    let kind = |o: &Obj, from: Part| -> Part {
        let x = match o {
            Obj::Dict(x) => x,
            Obj::Stream(s) => &s.dict,
            Obj::Arr(v) if v.first().and_then(Obj::as_name).is_some_and(|n| n == "ICCBased") => return Part::Colors,
            _ => return from,
        };
        let t = x.name("Type");
        let is = |n: &str| t.is_some_and(|t| t == n);
        let sub = |n: &str| x.name("Subtype").is_some_and(|t| t == n);
        if is("Metadata") || x.has("PieceInfo") && from == Part::Meta {
            Part::Meta
        } else if is("EmbeddedFile") || is("Filespec") {
            Part::Files
        } else if sub("Image") {
            Part::Pictures
        } else if is("Font") || is("FontDescriptor") || from == Part::Fonts {
            Part::Fonts
        } else if is("Annot") || x.has("FT") || from == Part::Notes && !is("Page") {
            Part::Notes
        } else if is("StructTreeRoot") || is("StructElem") {
            Part::Tags
        } else if is("Outlines") || from == Part::Outline && !is("Page") {
            Part::Outline
        } else if is("Page") || is("Pages") || is("Catalog") {
            Part::Rest
        } else if matches!(o, Obj::Stream(_)) && matches!(from, Part::Rest | Part::Content) {
            Part::Content
        } else {
            from
        }
    };
    while let Some((id, from)) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let o = d.get(id);
        let k = kind(&o, from);
        let mut b = vec![];
        let data = match &*o {
            Obj::Stream(s) => {
                crate::write::write_obj(&mut b, &Obj::Dict(s.dict.clone()), None);
                s.data.len()
            }
            o => {
                crate::write::write_obj(&mut b, o, None);
                0
            }
        };
        let e = sum.entry(k).or_default();
        e.0 += data;
        e.1 += b.len() + 20;
        e.2 += 1;
        let child = match &*o {
            Obj::Dict(x) if x.name("Type").is_some_and(|t| t == "Catalog") => {
                for (n, v) in x.iter() {
                    let to = match n.text().as_ref() {
                        "StructTreeRoot" => Part::Tags,
                        "Outlines" | "Names" | "Dests" => Part::Outline,
                        "AcroForm" => Part::Notes,
                        "Metadata" | "PieceInfo" => Part::Meta,
                        "OutputIntents" => Part::Colors,
                        _ => Part::Rest,
                    };
                    v.refs(&mut |i| todo.push((i, to)));
                }
                continue;
            }
            Obj::Stream(_) if k == Part::Pictures => Part::Colors,
            _ => k,
        };
        o.refs(&mut |i| todo.push((i, child)));
    }
    // Small things are kept packed together, so they take a share of what the large ones leave.
    let data: usize = sum.values().map(|s| s.0).sum();
    let small: usize = sum.values().map(|s| s.1).sum();
    let file = d.file().as_ref().len();
    let share = if !d.is_changed() && file > data { (file - data) as f64 / small.max(1) as f64 } else { 1. };
    let mut out: Vec<(Part, usize, usize)> = sum.into_iter().map(|(k, s)| (k, s.0 + (s.1 as f64 * share) as usize, s.2)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::SaveOptions;

    fn noise(w: u32, h: u32) -> Pixels {
        // A soft picture with some grain, like a photo.
        let mut s = 7u32;
        let data = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let g = (s >> 28) as i32;
                let a = (128. + 90. * (x as f64 / 40.).sin()) as i32 + g;
                let b = (128. + 90. * (y as f64 / 55.).cos()) as i32 + g;
                [a.clamp(0, 255) as u8, b.clamp(0, 255) as u8, ((a + b) / 2).clamp(0, 255) as u8]
            })
            .collect();
        Pixels { w, h, n: 3, data }
    }
    fn with(p: &Pixels, times: usize) -> Doc {
        let mut d = Doc::blank();
        for i in 0..times {
            let page = d.insert_blank(i, 300., 300.);
            let id = d.add_pixels(p);
            d.edit(page, |x| {
                x.set("Resources", dict! {"XObject" => dict!{"P" => id}});
            });
            d.set_page_content(page, b"q 200 0 0 200 20 20 cm /P Do Q");
        }
        d
    }

    #[test]
    fn pixels_are_read_exactly() {
        let p = noise(90, 70);
        let mut d = Doc::blank();
        let id = d.add_pixels(&p);
        let q = Painter::new().image(&d, id).unwrap();
        assert_eq!((q.w, q.h, q.n), (90, 70, 3));
        let worst = p.data.iter().zip(&q.data).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(worst <= Some(1), "{worst:?}");
    }

    #[test]
    fn photos_shrink_and_copies_go() {
        let d = with(&noise(1200, 1200), 2);
        let before = d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() }).len();
        let s = shrink(&d, &[Level::new(150., 75), Level::new(100., 50)], &Options::lossless(), &|| true).unwrap();
        let size = |k: usize| {
            let e = s.at(k);
            let b = e.to_bytes(&SaveOptions { rewrite: true, ..Default::default() });
            let e = Doc::open(b.clone(), "").unwrap_or_else(|_| panic!("does not open"));
            let mut p = Painter::new();
            let t = p.whole(&e, e.page_ids()[0], 1., &Default::default());
            // The picture still stands where it stood.
            let i = (150 * t.w + 120) * 4;
            assert!(t.rgba[i] < 250);
            b.len()
        };
        let (a, b) = (size(0), size(1));
        assert!(a * 5 < before && b < a, "{before} {a} {b}");
        assert!(s.show.is_some());
    }

    #[test]
    fn drawings_stay_exact() {
        let mut p = Pixels { w: 400, h: 400, n: 3, data: vec![255; 480_000] };
        for i in 0..400 {
            let k = (i * 400 + i) * 3;
            p.data[k..k + 3].copy_from_slice(&[200, 10, 20]);
        }
        let Obj::Stream(s) = store(&p, 60, few_colors(&p)) else { panic!() };
        assert!(s.data.len() < 3000);
        let mut d = Doc::blank();
        let id = d.add(Obj::Stream(s));
        assert_eq!(Painter::new().image(&d, id).unwrap().data, p.data);
    }

    #[test]
    fn pages_carry_only_their_own() {
        let mut d = Doc::blank();
        let (a, b) = (d.add_pixels(&noise(200, 200)), d.add_pixels(&noise(210, 210)));
        let res = d.add(dict! {"XObject" => dict!{"A" => a, "B" => b}});
        for (i, c) in ["/A Do", "/B Do"].iter().enumerate() {
            let p = d.insert_blank(i, 100., 100.);
            d.edit(p, |x| {
                x.set("Resources", res);
            });
            d.set_page_content(p, c.as_bytes());
        }
        let ids = d.page_ids();
        let whole = d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() }).len();
        let one = d.extract(&ids[..1]).to_bytes(&SaveOptions { rewrite: true, ..Default::default() }).len();
        assert!(one * 10 < whole * 6, "{one} of {whole}");
        let v = audit(&d);
        assert_eq!(v[0].0, Part::Pictures);
    }
}
