//! An open document: the file as it was, with the changes laid over it.
//!
//! A `Doc` is cheap to clone. Undo is a list of clones.

use crate::obj::*;
use hayro_syntax::object::{FromBytes, Object as HObject, Stream as HStream};
use hayro_syntax::xref::{CryptInfo, Overlay, OverlayEntry, XRef};
use hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData, PdfVersion};
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

static REV: AtomicU64 = AtomicU64::new(1);
fn next_rev() -> u64 {
    REV.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// It needs a password, or the one given is wrong.
    Password,
    /// It is locked in a way Papermoth does not know.
    UnknownSecurity,
    /// It is not a PDF, or too damaged to read.
    NotPdf,
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Password => "This file needs a password.",
            Self::UnknownSecurity => "This file is locked with a kind of security Papermoth cannot open.",
            Self::NotPdf => "This is not a PDF file, or it is too damaged to read.",
        })
    }
}
impl std::error::Error for OpenError {}

pub(crate) struct Base {
    pub data: PdfData,
    pub xref: XRef,
    pub version: PdfVersion,
    pub crypt: Option<CryptInfo>,
    ids: OnceLock<FxHashSet<Id>>,
    cache: RwLock<FxHashMap<Id, Arc<Obj>>>,
    /// Different for every file opened.
    pub nr: u64,
}
impl Drop for Base {
    fn drop(&mut self) {
        crate::render::PICTURES.forget(self.nr);
    }
}

#[derive(Clone)]
pub(crate) struct Edit {
    pub obj: Arc<Obj>,
    pub rev: u64,
    bytes: Arc<OnceLock<Arc<[u8]>>>,
}

impl Edit {
    fn new(obj: Obj) -> Self {
        Self { obj: Arc::new(obj), rev: next_rev(), bytes: Default::default() }
    }
    pub fn bytes(&self) -> &Arc<[u8]> {
        self.bytes.get_or_init(|| {
            let mut v = vec![];
            crate::write::write_obj(&mut v, &self.obj, None);
            v.into()
        })
    }
}

/// Either a borrowed object or one fetched from the document.
pub enum Res<'a> {
    Here(&'a Obj),
    Far(Arc<Obj>),
}
impl Deref for Res<'_> {
    type Target = Obj;
    fn deref(&self) -> &Obj {
        match self {
            Self::Here(o) => o,
            Self::Far(o) => o,
        }
    }
}
static NULL: Obj = Obj::Null;

#[derive(Clone)]
pub struct Doc {
    pub(crate) base: Arc<Base>,
    pub(crate) edits: imbl::HashMap<Id, Option<Edit>>,
    pub(crate) trailer: Arc<Dict>,
    next: u32,
    rev: u64,
    xref: Arc<OnceLock<XRef>>,
    pages: Arc<OnceLock<Arc<Vec<Id>>>>,
    names: Arc<OnceLock<crate::outline::Named>>,
    /// Fonts put into the document since it was opened.
    pub(crate) embedded: Arc<FxHashMap<u64, crate::fonts::Embedded>>,
    /// Something was taken out for good: saving must not leave the old file inside the new one.
    whole: bool,
}

impl Doc {
    pub fn open(data: impl Into<PdfData>, password: &str) -> Result<Self, OpenError> {
        let data: PdfData = data.into();
        let (xref, version) = Pdf::open_xref(data.clone(), password).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => OpenError::Password,
            LoadPdfError::Decryption(_) => OpenError::UnknownSecurity,
            LoadPdfError::Invalid => OpenError::NotPdf,
        })?;
        let mut trailer = hayro_syntax::object::Dict::from_bytes(xref.trailer_bytes())
            .map(|d| Obj::from_h(&HObject::Dict(d), &data))
            .and_then(|o| if let Obj::Dict(d) = o { Some(d) } else { None })
            .unwrap_or_default();
        let id = trailer.get("ID").cloned();
        trailer.0.retain(|(k, _)| k == "Root" || k == "Info" || k == "Encrypt");
        if let Some(id) = id {
            trailer.set("ID", id);
        }
        trailer.set("Root", Id::from(xref.root_id()));
        let next = xref.ids().last().map_or(1, |i| i.obj_number + 1);
        let crypt = xref.crypt_info();
        let mut doc = Self {
            base: Arc::new(Base {
                data,
                xref,
                version,
                crypt,
                ids: OnceLock::new(),
                cache: Default::default(),
                nr: next_rev(),
            }),
            edits: Default::default(),
            trailer: Arc::new(trailer),
            next,
            rev: next_rev(),
            xref: Default::default(),
            pages: Default::default(),
            names: Default::default(),
            embedded: Default::default(),
            whole: false,
        };
        if doc.page_ids().is_empty() {
            return Err(OpenError::NotPdf);
        }
        if !doc.has_page_list() {
            doc.list_pages_anew();
        }
        Ok(doc)
    }

    /// Does the list of pages lead to any page, or were they found by looking through the whole file?
    fn has_page_list(&self) -> bool {
        self.walk_list().is_some_and(|v| !v.is_empty())
    }
    /// The list of pages in a damaged file leads nowhere. Make a new one, or what is saved could not be opened
    /// again. The file is then written in one piece.
    fn list_pages_anew(&mut self) {
        let pages = self.page_ids();
        let list = self.add(Dict::new());
        for p in pages.iter() {
            self.settle(*p);
            self.edit(*p, |d| {
                d.set("Parent", list);
            });
        }
        let kids: Vec<Obj> = pages.iter().map(|p| Obj::Ref(*p)).collect();
        self.set(list, dict! {"Type" => name("Pages"), "Count" => kids.len(), "Kids" => kids});
        let mut top = self.catalog().as_dict().cloned().unwrap_or_default();
        top.set("Type", name("Catalog"));
        top.set("Pages", list);
        self.set(self.root(), top);
        self.whole = true;
        self.put_pages(pages.to_vec());
    }

    /// A document with no pages.
    pub fn blank() -> Self {
        let b = b"%PDF-1.7\n1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n2 0 obj\n<</Type/Pages/Kids[]/Count 0>>\nendobj\nxref\n0 3\n0000000000 65535 f \n0000000009 00000 n \n0000000054 00000 n \ntrailer\n<</Size 3/Root 1 0 R>>\nstartxref\n100\n%%EOF\n".to_vec();
        let data: PdfData = b.into();
        let (xref, version) = Pdf::open_xref(data.clone(), "").expect("blank document");
        Self {
            base: Arc::new(Base {
                data,
                xref,
                version,
                crypt: None,
                ids: OnceLock::new(),
                cache: Default::default(),
                nr: next_rev(),
            }),
            edits: Default::default(),
            trailer: Arc::new(dict! {"Root" => Id::new(1)}),
            next: 3,
            rev: next_rev(),
            xref: Default::default(),
            pages: Default::default(),
            names: Default::default(),
            embedded: Default::default(),
            // There is no file yet that something could be added to.
            whole: true,
        }
    }

    /// Different for every state of every document.
    pub fn rev(&self) -> u64 {
        self.rev
    }
    /// The bytes of the file as opened.
    pub fn file(&self) -> &PdfData {
        &self.base.data
    }
    /// From now on this document is always written anew, without what the file held before.
    pub fn forget_file(&mut self) {
        self.whole = true;
    }
    pub(crate) fn is_whole(&self) -> bool {
        self.whole
    }
    pub fn is_changed(&self) -> bool {
        !self.edits.is_empty()
    }
    pub fn was_repaired(&self) -> bool {
        self.base.xref.repaired()
    }
    pub fn crypt(&self) -> Option<&CryptInfo> {
        self.base.crypt.as_ref()
    }
    /// Is this the password that lifts all limits?
    pub fn owner_password(&self, p: &str) -> bool {
        Doc::open(self.base.data.clone(), p).is_ok_and(|d| d.crypt().is_none_or(|c| c.owner))
    }
    /// The version of the format the file follows, such as 1.7.
    pub fn version(&self) -> String {
        let b = self.base.data.as_ref();
        let at = b[..b.len().min(1024)].windows(5).position(|w| w == b"%PDF-");
        let head = at.map(|i| b[i + 5..].iter().take(3).map(|c| *c as char).collect::<String>()).unwrap_or_default();
        let newer = self.key(&self.catalog_dict(), "Version").as_name().map(|n| n.text()).unwrap_or_default();
        if newer > head { newer } else { head }
    }
    /// Does the document carry a signature that seals it?
    pub fn is_signed(&self) -> bool {
        let form = self.dict_of(&self.catalog_dict(), "AcroForm");
        if self.int(&form, "SigFlags").unwrap_or(0) & 1 == 0 && !self.catalog_dict().has("Perms") {
            return false;
        }
        self.form().fields.iter().any(|f| {
            f.kind == crate::forms::FieldKind::Sign && self.get(f.id).as_dict().is_some_and(|d| !self.key(d, "V").is_null())
        })
    }
    pub fn trailer(&self) -> &Dict {
        &self.trailer
    }
    pub fn set_trailer(&mut self, k: &str, v: impl Into<Obj>) {
        Arc::make_mut(&mut self.trailer).set(k, v);
        self.names = Default::default();
        self.touched();
    }

    fn touched(&mut self) {
        self.rev = next_rev();
        self.xref = Default::default();
    }

    /// The document for the drawing engine, with the changes in place.
    pub fn xref(&self) -> &XRef {
        if self.edits.is_empty() {
            return &self.base.xref;
        }
        self.xref.get_or_init(|| {
            let mut objects = FxHashMap::default();
            objects.reserve(self.edits.len());
            for (id, e) in &self.edits {
                objects.insert(
                    id.h(),
                    match e {
                        Some(e) => OverlayEntry::Set(e.bytes().clone(), e.rev),
                        None => OverlayEntry::Deleted,
                    },
                );
            }
            self.base.xref.with_overlay(Arc::new(Overlay {
                objects,
                root: self.trailer.id("Root").map(Id::h),
            }))
        })
    }

    pub fn exists(&self, id: Id) -> bool {
        match self.edits.get(&id) {
            Some(e) => e.is_some(),
            None => self.in_file(id),
        }
    }
    pub(crate) fn in_file(&self, id: Id) -> bool {
        self.base
            .ids
            .get_or_init(|| self.base.xref.ids().into_iter().map(Id::from).collect())
            .contains(&id)
    }

    /// Fetch an object. Missing objects are null, as the standard says.
    pub fn get(&self, id: Id) -> Arc<Obj> {
        match self.edits.get(&id) {
            Some(Some(e)) => return e.obj.clone(),
            Some(None) => return Arc::new(Obj::Null),
            None => {}
        }
        if let Some(o) = self.base.cache.read().unwrap().get(&id) {
            return o.clone();
        }
        let o = Arc::new(self.load(id));
        self.base.cache.write().unwrap().entry(id).or_insert(o).clone()
    }
    /// Fetch without remembering, for passes over the whole file.
    pub(crate) fn get_once(&self, id: Id) -> Arc<Obj> {
        match self.edits.get(&id) {
            Some(Some(e)) => e.obj.clone(),
            Some(None) => Arc::new(Obj::Null),
            None => self
                .base
                .cache
                .read()
                .unwrap()
                .get(&id)
                .cloned()
                .unwrap_or_else(|| Arc::new(self.load(id))),
        }
    }
    fn load(&self, id: Id) -> Obj {
        self.base
            .xref
            .get::<HObject<'_>>(id.h())
            .map_or(Obj::Null, |o| Obj::from_h(&o, &self.base.data))
    }

    /// Follow a reference, if it is one.
    pub fn res<'a>(&self, o: &'a Obj) -> Res<'a> {
        let Obj::Ref(id) = o else { return Res::Here(o) };
        let mut cur = self.get(*id);
        for _ in 0..16 {
            let Obj::Ref(id) = &*cur else { break };
            cur = self.get(*id);
        }
        Res::Far(cur)
    }
    /// The value of a key with references followed; null if missing.
    pub fn key<'a>(&self, d: &'a Dict, k: &str) -> Res<'a> {
        d.get(k).map_or(Res::Here(&NULL), |o| self.res(o))
    }
    pub fn dict_of(&self, d: &Dict, k: &str) -> Dict {
        self.key(d, k).as_dict().cloned().unwrap_or_default()
    }
    pub fn num(&self, d: &Dict, k: &str) -> Option<f64> {
        self.key(d, k).as_f64()
    }
    pub fn int(&self, d: &Dict, k: &str) -> Option<i64> {
        self.key(d, k).as_i64()
    }
    pub fn text(&self, d: &Dict, k: &str) -> Option<String> {
        self.key(d, k).text()
    }
    pub fn name_of(&self, d: &Dict, k: &str) -> Option<String> {
        self.key(d, k).as_name().map(Name::text)
    }
    pub fn rect(&self, d: &Dict, k: &str) -> Option<kurbo::Rect> {
        self.to_rect(&self.key(d, k))
    }
    pub fn to_rect(&self, o: &Obj) -> Option<kurbo::Rect> {
        let v = self.floats(o);
        (v.len() >= 4).then(|| kurbo::Rect::new(v[0], v[1], v[2], v[3]).abs())
    }
    pub fn floats(&self, o: &Obj) -> Vec<f64> {
        o.as_arr()
            .map(|a| a.iter().filter_map(|x| self.res(x).as_f64()).collect())
            .unwrap_or_default()
    }

    pub(crate) fn named(&self) -> &crate::outline::Named {
        self.names.get_or_init(|| crate::outline::read_names(self))
    }
    /// An object changes: forget the named places if they were read from it. If they were not read yet, a copy
    /// of this document made earlier must not get them from this one either.
    fn forget_names(&mut self, id: Id) {
        if self.names.get().is_none_or(|n| n.from.contains(&id)) {
            self.names = Default::default();
        }
    }

    pub fn set(&mut self, id: Id, o: impl Into<Obj>) {
        self.forget_names(id);
        self.edits.insert(id, Some(Edit::new(o.into())));
        self.next = self.next.max(id.num + 1);
        self.touched();
    }
    pub fn add(&mut self, o: impl Into<Obj>) -> Id {
        let id = Id::new(self.next);
        self.next += 1;
        self.set(id, o);
        id
    }
    /// Put aside a number for an object that will be set later.
    pub fn reserve(&mut self) -> Id {
        let id = Id::new(self.next);
        self.next += 1;
        id
    }
    pub fn delete(&mut self, id: Id) {
        self.forget_names(id);
        if self.in_file(id) {
            self.edits.insert(id, None);
        } else {
            self.edits.remove(&id);
        }
        self.touched();
    }
    /// Change the dictionary of an object (or of a stream).
    pub fn edit<T>(&mut self, id: Id, f: impl FnOnce(&mut Dict) -> T) -> Option<T> {
        let mut o = (*self.get(id)).clone();
        if o.is_null() {
            o = Obj::Dict(Dict::new());
        }
        let r = f(o.as_dict_mut()?);
        self.set(id, o);
        Some(r)
    }
    /// Make sure a value lives in its own object, and return its number.
    pub fn own(&mut self, holder: Id, k: &str, make: impl FnOnce() -> Obj) -> Id {
        let h = self.get(holder);
        let cur = h.as_dict().and_then(|d| d.get(k)).cloned();
        match cur {
            Some(Obj::Ref(i)) if !self.get(i).is_null() => i,
            Some(o) if !o.is_null() && o.as_ref_id().is_none() => {
                let i = self.add(o);
                self.edit(holder, |d| {
                    d.set(k, i);
                });
                i
            }
            _ => {
                let i = self.add(make());
                self.edit(holder, |d| {
                    d.set(k, i);
                });
                i
            }
        }
    }

    pub fn root(&self) -> Id {
        self.trailer.id("Root").unwrap_or(Id::new(1))
    }
    pub fn catalog(&self) -> Arc<Obj> {
        self.get(self.root())
    }
    pub fn catalog_dict(&self) -> Dict {
        self.catalog().as_dict().cloned().unwrap_or_default()
    }

    /// The decoded data of a stream (not for JPEG and other picture formats).
    pub fn data(&self, id: Id) -> Option<Vec<u8>> {
        match self.edits.get(&id) {
            None => self
                .base
                .xref
                .get::<HStream<'_>>(id.h())
                .and_then(|s| s.decoded_data().ok())
                .map(|d| d.into_owned()),
            Some(Some(_)) => self
                .xref()
                .get::<HStream<'_>>(id.h())
                .and_then(|s| s.decoded_data().ok())
                .map(|d| d.into_owned()),
            Some(None) => None,
        }
    }
    /// The data of a stream as it is kept, such as the JPEG file of a photo.
    pub fn stream_raw(&self, id: Id) -> Option<Vec<u8>> {
        self.get(id).as_stream().map(|s| s.data.bytes().to_vec())
    }
    /// The decoded data of a stream object that may not have a number.
    pub fn stream_data(&self, s: &Stream) -> Option<Vec<u8>> {
        let f = self.key(&s.dict, "Filter");
        match &*f {
            Obj::Null => Some(s.data.bytes().to_vec()),
            Obj::Name(n) if n == "FlateDecode" && self.key(&s.dict, "DecodeParms").is_null() => {
                Some(inflate(s.data.bytes()))
            }
            _ => {
                let mut d = Dict::new();
                for k in ["Filter", "DecodeParms"] {
                    let v = self.deep(&self.key(&s.dict, k), 4);
                    if !v.is_null() {
                        d.set(k, v);
                    }
                }
                let mut v = vec![];
                crate::write::write_obj(
                    &mut v,
                    &Obj::from(Stream { dict: d, data: s.data.clone() }),
                    None,
                );
                HStream::from_bytes(&v)?.decoded_data().ok().map(|d| d.into_owned())
            }
        }
    }
    /// The object with references replaced by what they point to, a few levels deep.
    pub fn deep(&self, o: &Obj, levels: u32) -> Obj {
        if levels == 0 {
            return if o.as_ref_id().is_some() { Obj::Null } else { o.clone() };
        }
        match &*self.res(o) {
            Obj::Arr(a) => Obj::Arr(a.iter().map(|x| self.deep(x, levels - 1)).collect()),
            Obj::Dict(d) => {
                Obj::Dict(Dict(d.iter().map(|(k, v)| (k.clone(), self.deep(v, levels - 1))).collect()))
            }
            o => o.clone(),
        }
    }

    // ---- pages ----

    /// The identifiers of the pages, in order.
    pub fn page_ids(&self) -> Arc<Vec<Id>> {
        self.pages.get_or_init(|| Arc::new(self.walk_pages())).clone()
    }
    pub fn page_count(&self) -> usize {
        self.page_ids().len()
    }
    pub(crate) fn put_pages(&mut self, v: Vec<Id>) {
        self.pages = Arc::new(OnceLock::from(Arc::new(v)));
        self.touched();
    }

    fn walk_pages(&self) -> Vec<Id> {
        let whole = self.base.xref.repaired();
        let mut v = self.walk_list();
        // A damaged place on the way made the reader look through the whole file: now it may know more pages.
        if !whole && self.base.xref.repaired() {
            v = self.walk_list();
        }
        match v {
            Some(v) if !v.is_empty() || !self.edits.is_empty() => v,
            _ => self.pages_by_force(),
        }
    }
    /// The pages in the list that the file has of them.
    fn walk_list(&self) -> Option<Vec<Id>> {
        let mut out = vec![];
        let mut seen = FxHashSet::default();
        let top = self.catalog().as_dict().and_then(|d| d.id("Pages"))?;
        let mut stack = vec![top];
        seen.insert(top);
        while let Some(id) = stack.pop() {
            let o = self.get(id);
            let Some(d) = o.as_dict() else { continue };
            let kids = self.key(d, "Kids");
            if let Some(k) = kids.as_arr().filter(|_| !d.is("Type", "Page")) {
                for k in k.iter().rev() {
                    if let Obj::Ref(i) = k
                        && seen.insert(*i)
                    {
                        stack.push(*i);
                    }
                }
            } else {
                out.push(id);
            }
        }
        Some(out)
    }
    fn pages_by_force(&self) -> Vec<Id> {
        self.base
            .xref
            .ids()
            .into_iter()
            .map(Id::from)
            .filter(|i| self.get_once(*i).as_dict().is_some_and(|d| d.is("Type", "Page")))
            .collect()
    }

    /// A page attribute, taken from the page or inherited from the tree above it.
    pub fn page_attr(&self, page: Id, k: &str) -> Obj {
        let mut id = page;
        for _ in 0..64 {
            let o = self.get(id);
            let Some(d) = o.as_dict() else { break };
            if let Some(v) = d.get(k).filter(|v| !self.res(v).is_null()) {
                return v.clone();
            }
            match d.id("Parent") {
                Some(p) => id = p,
                None => break,
            }
        }
        Obj::Null
    }
    pub fn page_dict(&self, page: Id) -> Dict {
        self.get(page).as_dict().cloned().unwrap_or_default()
    }
    pub fn resources(&self, page: Id) -> Dict {
        self.res(&self.page_attr(page, "Resources")).as_dict().cloned().unwrap_or_default()
    }
    pub fn media_box(&self, page: Id) -> kurbo::Rect {
        let o = self.page_attr(page, "MediaBox");
        self.to_rect(&self.res(&o))
            .filter(|r| r.width() > 0. && r.height() > 0.)
            .unwrap_or(kurbo::Rect::new(0., 0., 595.276, 841.89))
    }
    /// The visible part of the page, before turning.
    pub fn crop_box(&self, page: Id) -> kurbo::Rect {
        let m = self.media_box(page);
        let o = self.page_attr(page, "CropBox");
        let c = self.to_rect(&self.res(&o)).map_or(m, |c| c.intersect(m));
        if c.width() > 0. && c.height() > 0. { c } else { m }
    }
    pub fn rotation(&self, page: Id) -> i32 {
        let o = self.page_attr(page, "Rotate");
        let r = self.res(&o).as_i64().unwrap_or(0) as i32;
        r.rem_euclid(360) / 90 * 90
    }
    /// Width and height as seen, in points.
    pub fn page_size(&self, page: Id) -> (f64, f64) {
        let c = self.crop_box(page);
        if self.rotation(page) % 180 == 0 { (c.width(), c.height()) } else { (c.height(), c.width()) }
    }
    /// From page space (y up) to the page as seen (y down, origin at the top left).
    pub fn page_matrix(&self, page: Id) -> kurbo::Affine {
        use kurbo::Affine;
        let c = self.crop_box(page);
        let (w, h) = (c.width(), c.height());
        let m = Affine::new([1., 0., 0., -1., -c.x0, c.y1]);
        match self.rotation(page) {
            90 => Affine::new([0., 1., -1., 0., h, 0.]) * m,
            180 => Affine::new([-1., 0., 0., -1., w, h]) * m,
            270 => Affine::new([0., -1., 1., 0., 0., w]) * m,
            _ => m,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A file whose list of pages is lost still opens, and what is saved opens again.
    #[test]
    fn a_lost_list_of_pages() {
        let f = "%PDF-1.4\n1 0 obj\n<</Type/Catalog/Pages 9 0 R>>\nendobj\n2 0 obj\n<</Type/Pages/MediaBox[0 0 300 200]/Kids[3 0 R]/Count 1>>\nendobj\n3 0 obj\n<</Type/Page/Parent 2 0 R>>\nendobj\ntrailer\n<</Root 1 0 R>>\n";
        let mut d = Doc::open(f.as_bytes().to_vec(), "").unwrap();
        assert_eq!(d.page_count(), 1);
        for rewrite in [false, true] {
            let e = Doc::open(d.to_bytes(&crate::write::SaveOptions { rewrite, ..Default::default() }), "").unwrap();
            assert_eq!((e.page_count(), e.media_box(e.page_ids()[0]).width()), (1, 300.));
        }
        let p = d.page_ids()[0];
        d.rotate_page(p, 90);
        let e = Doc::open(d.to_bytes(&Default::default()), "").unwrap();
        assert_eq!(e.rotation(e.page_ids()[0]), 90);
    }
    #[test]
    fn blank_and_edit() {
        let mut d = Doc::blank();
        assert_eq!(d.page_count(), 0);
        assert!(!d.was_repaired());
        let before = d.clone();
        let id = d.add(dict! {"A" => 1, "B" => text("hello")});
        assert_eq!(d.get(id).as_dict().unwrap().get("A"), Some(&Obj::Int(1)));
        assert!(before.get(id).is_null());
        d.edit(id, |x| {
            x.set("A", 2);
        });
        // The drawing engine sees the change.
        let x = d.xref().get::<hayro_syntax::object::Dict<'_>>(id.h()).unwrap();
        assert_eq!(x.get::<i32>(b"A"), Some(2));
        d.delete(id);
        assert!(d.get(id).is_null());
    }
}
