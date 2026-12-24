//! Signatures in documents: putting them in, and checking those that are there.

use crate::cert::{Cert, Hash, Key, Scheme, Trust, chain, fits};
use crate::der::{self, Der, SEQ, around, method, oid, seq, settled, tlv, uint};
use crate::doc::Doc;
use crate::draw::Pen;
use crate::fonts::{Align, Font, Laid};
use crate::forms::{Dress, FieldKind};
use crate::obj::*;
use crate::write::SaveOptions;
use kurbo::{Affine, Rect};
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use std::hash::{Hash as _, Hasher};

const DATA: &str = "1.2.840.113549.1.7.1";
const SIGNED: &str = "1.2.840.113549.1.7.2";
const STAMP: &str = "1.2.840.113549.1.9.16.2.14";
const SHA256: &str = "2.16.840.1.101.3.4.2.1";

// ---- What is inside a seal ---------------------------------------------------------------

struct Seal {
    certs: Vec<Cert>,
    cert: Option<Cert>,
    hash: Hash,
    how: Scheme,
    /// What was signed along with the digest, ready to be hashed.
    attrs: Option<Vec<u8>>,
    digest: Option<Vec<u8>>,
    time: Option<i64>,
    sig: Vec<u8>,
    stamp: Option<Vec<u8>>,
    inner: Option<Vec<u8>>,
}

impl Seal {
    fn read(b: &[u8]) -> Option<Self> {
        let b = settled(b)?;
        let d = Der::one(&b)?;
        if d.kid(0)?.oid() != SIGNED {
            return None;
        }
        let s = d.part(0)?.kid(0)?;
        let k = s.kids();
        let inner = k.get(2)?.part(0).and_then(|p| p.kid(0)).map(|o| o.octets());
        let certs: Vec<Cert> = s.part(0).map(|p| p.kids().iter().filter_map(|c| Cert::read(c.all)).collect()).unwrap_or_default();
        let v = k.last()?.is(der::SET)?.kid(0)?.kids();
        let who = v.get(1)?;
        let hash = Hash::of(&v.get(2)?.kid(0)?.oid())?;
        let attrs = v.get(3).filter(|a| a.tag == 0xa0);
        let at = 3 + attrs.is_some() as usize;
        let how = Scheme::read(v.get(at)?, Some(hash))?;
        let sig = v.get(at + 1)?.octets();
        let rest = v.get(at + 2).filter(|a| a.tag == 0xa1);
        let find = |a: Option<&Der>, id: &str| -> Option<Vec<u8>> {
            a?.kids().iter().find(|k| k.kid(0).is_some_and(|k| k.oid() == id)).and_then(|k| Some(k.kid(1)?.kid(0)?.all.to_vec()))
        };
        let cert = if who.tag == SEQ {
            let (issuer, serial) = (who.kid(0)?.all, who.kid(1)?.body);
            certs.iter().find(|c| c.issuer == issuer && c.serial == serial).or_else(|| certs.iter().find(|c| c.serial == serial)).cloned()
        } else {
            certs.iter().find(|c| c.mark.as_deref() == Some(who.body)).cloned()
        };
        let digest = find(attrs, "1.2.840.113549.1.9.4").and_then(|d| Some(Der::one(&d)?.octets()));
        let time = find(attrs, "1.2.840.113549.1.9.5").and_then(|t| Der::one(&t)?.time());
        Some(Self {
            cert,
            certs,
            hash,
            how,
            attrs: attrs.map(|a| {
                let mut v = a.all.to_vec();
                v[0] = der::SET;
                v
            }),
            digest,
            time,
            sig,
            stamp: find(rest, STAMP),
            inner,
        })
    }

    /// Does it belong to this content, given by its hash?
    fn check(&self, content: &[u8]) -> State {
        let Some(c) = &self.cert else { return State::Broken("The certificate of the signer is missing.".into()) };
        let ok = match &self.attrs {
            Some(a) => {
                if self.digest.as_deref() != Some(content) {
                    return State::Changed;
                }
                let h = self.how.hash();
                fits(&c.key, self.how, &h.run(&[a]), &self.sig) || {
                    // The rules ask for a certain order; some programs forget it.
                    let v: Vec<Vec<u8>> = Der::one(a).map(|d| d.kids().iter().map(|k| k.all.to_vec()).collect()).unwrap_or_default();
                    fits(&c.key, self.how, &h.run(&[&der::set(v)]), &self.sig)
                }
            }
            None => fits(&c.key, self.how, content, &self.sig),
        };
        if ok {
            State::Good
        } else if self.attrs.is_none() {
            State::Changed
        } else {
            State::Broken("The signature does not belong to this certificate.".into())
        }
    }
}

/// The time in the answer of a time server, and whose it is; `of` is what was stamped.
fn stamped(token: &[u8], of: &dyn Fn(Hash) -> Vec<u8>) -> Option<(i64, Cert, Vec<Cert>)> {
    let s = Seal::read(token)?;
    let inner = s.inner.clone()?;
    if s.check(&s.hash.run(&[&inner])) != State::Good {
        return None;
    }
    let t = Der::one(&inner)?.is(SEQ)?.kids();
    let print = t.get(2)?;
    let h = Hash::of(&print.kid(0)?.kid(0)?.oid())?;
    if print.kid(1)?.body != of(h) {
        return None;
    }
    let time = t.iter().find(|k| k.tag == 24)?.time()?;
    Some((time, s.cert?, s.certs))
}

// ---- What is known about a signature -----------------------------------------------------

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    /// The words of the seal and those of the file fit together.
    Good,
    /// The signed part of the file is not what it was.
    Changed,
    /// It cannot be checked, or never was a real signature.
    Broken(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Sign,
    /// The author's own, which says what others may do.
    Certify,
    /// Only tells the time.
    Time,
}

/// What happened to the document after it was signed.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Later {
    /// Pages that look different, as they are numbered now.
    pub pages: Vec<usize>,
    pub added: usize,
    pub removed: usize,
    pub notes: usize,
    /// Names of fields with other contents.
    pub filled: Vec<String>,
    /// Fields that were made or removed.
    pub fields: usize,
    pub signed: usize,
}

impl Later {
    pub fn none(&self) -> bool {
        *self == Self::default()
    }
    /// The pages themselves are not what was signed.
    pub fn pages_differ(&self) -> bool {
        !self.pages.is_empty() || self.added + self.removed > 0
    }
    /// Whether the signer allowed all of it. `level` is 1 to 3 for certified documents.
    pub fn allowed(&self, level: Option<u8>) -> bool {
        match level {
            Some(1) => self.none(),
            Some(2) => !self.pages_differ() && self.notes == 0 && self.fields == 0,
            _ => !self.pages_differ() && self.fields == 0,
        }
    }
    pub fn words(&self) -> String {
        let n = |n: usize, one: &str, many: &str| (n > 0).then(|| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") });
        let list: String = self.pages.iter().take(12).map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ");
        let v: Vec<String> = [
            (!self.pages.is_empty()).then(|| format!("page{} {list}{} changed", if self.pages.len() == 1 { "" } else { "s" }, if self.pages.len() > 12 { " and more" } else { "" })),
            n(self.added, "page added", "pages added"),
            n(self.removed, "page removed", "pages removed"),
            n(self.filled.len(), "field filled in", "fields filled in"),
            n(self.fields, "field added or removed", "fields added or removed"),
            n(self.notes, "comment added or changed", "comments added or changed"),
            n(self.signed, "more signature", "more signatures"),
        ]
        .into_iter()
        .flatten()
        .collect();
        match &v[..] {
            [] => String::new(),
            [a] => a.clone(),
            [a @ .., b] => format!("{} and {b}", a.join(", ")),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Signature {
    pub field: Id,
    pub field_name: String,
    /// Page, field on it and where; none for those that are not shown.
    pub place: Option<(usize, Id, Rect)>,
    pub purpose: Purpose,
    pub who: String,
    pub reason: String,
    pub location: String,
    pub contact: String,
    /// When, by the clock of the signer's computer.
    pub said: Option<i64>,
    /// When, by a time server, and which one.
    pub stamped: Option<(i64, String, Trust)>,
    pub state: State,
    pub later: Later,
    pub level: Option<u8>,
    pub chain: Vec<Cert>,
    pub trust: Trust,
    /// The certificate was not valid at that time.
    pub expired: bool,
    pub hash: Option<Hash>,
    /// The file was signed up to here.
    pub end: usize,
}

impl Signature {
    /// Everything is as it should be.
    pub fn fine(&self) -> bool {
        self.state == State::Good && self.trust == Trust::Known && !self.expired && self.later.allowed(self.level)
    }
    /// Something is wrong with it, not just unknown.
    pub fn bad(&self) -> bool {
        self.state != State::Good || !self.later.allowed(self.level)
    }
    pub fn when(&self) -> Option<i64> {
        self.stamped.as_ref().map(|s| s.0).or(self.said)
    }
}

/// The fields that wait for a signature, with their places.
pub fn waiting(doc: &Doc) -> Vec<(String, Id)> {
    doc.form().fields.iter().filter(|f| f.kind == FieldKind::Sign && f.value.is_empty()).filter_map(|f| Some((f.name.clone(), f.widgets.iter().find(|w| !w.hidden && w.rect.area() > 0.)?.id))).collect()
}

/// Check all signatures, the oldest first. `known` are the certificates this computer trusts,
/// `mine` those the user trusts.
pub fn check(doc: &Doc, password: &str, known: &[Cert], mine: &[Cert]) -> Vec<Signature> {
    let form = doc.form();
    let file = doc.file().as_ref();
    let ids = doc.page_ids();
    let mut out = vec![];
    let docmdp = doc.dict_of(&doc.dict_of(&doc.catalog_dict(), "Perms"), "DocMDP");
    let mut now: Option<Prints> = None;
    for f in form.fields.iter().filter(|f| f.kind == FieldKind::Sign) {
        let o = doc.get(f.id);
        let Some(d) = o.as_dict() else { continue };
        // The value may be written once for a group of fields.
        let v = doc.dict_of(d, "V");
        if v.is_empty() {
            continue;
        }
        let get = |k: &str| doc.text(&v, k).unwrap_or_default();
        let place = f.widgets.iter().find(|w| !w.hidden && w.rect.width() > 1. && w.rect.height() > 1.).and_then(|w| Some((ids.iter().position(|p| *p == w.page)?, w.id, w.rect)));
        let sub = doc.name_of(&v, "SubFilter").unwrap_or_default();
        let mut level = None;
        for r in doc.key(&v, "Reference").as_arr().unwrap_or(&[]) {
            if let Obj::Dict(r) = &*doc.res(r)
                && r.is("TransformMethod", "DocMDP")
            {
                level = Some(doc.int(&doc.dict_of(r, "TransformParams"), "P").unwrap_or(2).clamp(1, 3) as u8);
            }
        }
        // Only the one the document names as such certifies it.
        let certified = level.is_some() && !docmdp.is_empty() && doc.floats(&doc.key(&docmdp, "ByteRange")) == doc.floats(&doc.key(&v, "ByteRange"));
        let mut s = Signature {
            field: f.id,
            field_name: f.name.clone(),
            place,
            purpose: if sub == "ETSI.RFC3161" { Purpose::Time } else if certified { Purpose::Certify } else { Purpose::Sign },
            who: get("Name"),
            reason: get("Reason"),
            location: get("Location"),
            contact: get("ContactInfo"),
            said: doc.text(&v, "M").and_then(|m| crate::read_date(&m)),
            stamped: None,
            state: State::Good,
            later: Later::default(),
            level: if certified { level } else { None },
            chain: vec![],
            trust: Trust::Unknown,
            expired: false,
            hash: None,
            end: 0,
        };
        seal(&mut s, file, &doc.floats(&doc.key(&v, "ByteRange")), &sub, known, mine, doc.key(&v, "Cert").as_str());
        // What came after it?
        let same = file[s.end.min(file.len())..].iter().all(u8::is_ascii_whitespace) && !doc.is_changed();
        if s.end > 0 && !same && s.state == State::Good {
            match crate::versions::part(doc, s.end, password) {
                Some(then) => s.later = later(&then, doc, now.get_or_insert_with(|| Prints::new(doc))),
                None => s.state = State::Broken("The signed part of the file cannot be read by itself.".into()),
            }
        }
        out.push(s);
    }
    out.sort_by_key(|s| s.end);
    out
}

/// Fill in what the seal itself tells.
#[allow(clippy::too_many_arguments)]
fn seal(s: &mut Signature, file: &[u8], range: &[f64], sub: &str, known: &[Cert], mine: &[Cert], bare: Option<&[u8]>) {
    let odd = |s: &mut Signature, t: &str| s.state = State::Broken(t.into());
    let r: Vec<usize> = range.iter().filter(|r| **r >= 0. && r.fract() == 0.).map(|r| *r as usize).collect();
    let [a, b, c, e] = r[..] else { return odd(s, "It does not say which part of the file was signed.") };
    if a != 0 || b == 0 || c < b || c.checked_add(e).is_none_or(|x| x > file.len()) {
        return odd(s, "It covers a part of the file that does not exist.");
    }
    s.end = c + e;
    // Nothing but the seal itself may be left out.
    let gap = file[b..c].trim_ascii();
    let hex = gap.strip_prefix(b"<").and_then(|g| g.strip_suffix(b">"));
    let Some(hex) = hex.filter(|h| h.iter().all(|c| c.is_ascii_hexdigit() || c.is_ascii_whitespace())) else {
        return odd(s, "Some of the file was left out when signing, so it proves nothing.");
    };
    let digits: Vec<u8> = hex.iter().filter_map(|c| (*c as char).to_digit(16).map(|d| d as u8)).collect();
    let body: Vec<u8> = digits.chunks(2).map(|p| p[0] << 4 | p.get(1).copied().unwrap_or(0)).collect();
    let content = |h: Hash| h.run(&[&file[..b], &file[c..c + e]]);

    if sub == "ETSI.RFC3161" {
        let Some((t, c, others)) = stamped(&body, &content) else {
            s.state = State::Changed;
            return;
        };
        let (path, trust) = chain(&c, &others, known, mine);
        s.who = c.name();
        s.expired = t < c.from || t > c.to;
        s.stamped = Some((t, c.name(), trust));
        s.chain = path;
        s.trust = trust;
        return;
    }
    if sub == "adbe.x509.rsa_sha1" {
        // The certificate stands beside the seal, which holds only a number.
        let go = || -> Option<(Cert, bool)> {
            let c = Cert::read(bare?)?;
            let sig = Der::one(&body)?.octets();
            let ok = [Hash::Sha1, Hash::Sha256].iter().any(|h| fits(&c.key, Scheme::Rsa(*h), &content(*h), &sig));
            Some((c, ok))
        };
        match go() {
            Some((c, ok)) => {
                s.hash = Some(Hash::Sha1);
                s.state = if ok { State::Good } else { State::Changed };
                known_as(s, &c, &[], known, mine);
            }
            None => odd(s, "The certificate of the signer is missing."),
        }
        return;
    }
    let Some(x) = Seal::read(&body) else { return odd(s, "The seal cannot be read.") };
    s.hash = Some(x.hash);
    s.state = match (&x.inner, sub) {
        // The seal holds the digest of the file, and signs that.
        (Some(i), "adbe.pkcs7.sha1") => if *i == content(Hash::Sha1) { x.check(&x.hash.run(&[i])) } else { State::Changed },
        _ => x.check(&content(x.hash)),
    };
    s.said = x.time.or(s.said);
    if let Some((t, c, others)) = x.stamp.as_deref().and_then(|t| stamped(t, &|h| h.run(&[&x.sig]))) {
        let (_, trust) = chain(&c, &others, known, mine);
        s.stamped = Some((t, c.name(), trust));
    }
    if let Some(c) = &x.cert {
        known_as(s, c, &x.certs, known, mine);
    }
}

fn known_as(s: &mut Signature, c: &Cert, others: &[Cert], known: &[Cert], mine: &[Cert]) {
    let (path, trust) = chain(c, others, known, mine);
    let name = c.name();
    if !name.is_empty() && name != "Unknown" {
        s.who = name;
    }
    let t = s.when().unwrap_or_else(crate::unix_time);
    s.expired = path.iter().any(|c| t < c.from || t > c.to);
    s.chain = path;
    s.trust = trust;
}

// ---- What changed afterwards -------------------------------------------------------------

/// Numbers that stand for the looks of things, to compare two states of a document.
struct Prints<'a> {
    doc: &'a Doc,
    seen: FxHashMap<Id, u64>,
    open: FxHashSet<Id>,
}

impl<'a> Prints<'a> {
    fn new(doc: &'a Doc) -> Self {
        Self { doc, seen: FxHashMap::default(), open: FxHashSet::default() }
    }
    fn of(&mut self, o: &Obj) -> u64 {
        let mut h = FxHasher::default();
        match o {
            Obj::Null => 0.hash(&mut h),
            Obj::Bool(b) => b.hash(&mut h),
            // 1 and 1.0 are the same.
            Obj::Int(i) => (*i as f64).to_bits().hash(&mut h),
            Obj::Real(r) => r.to_bits().hash(&mut h),
            Obj::Str(s) => (1, s).hash(&mut h),
            Obj::Name(n) => (2, n.as_bytes()).hash(&mut h),
            Obj::Arr(v) => v.iter().for_each(|x| self.of(x).hash(&mut h)),
            Obj::Dict(d) => self.dict(d).hash(&mut h),
            Obj::Stream(s) => (self.dict(&s.dict), s.data.bytes()).hash(&mut h),
            Obj::Ref(i) => {
                if let Some(v) = self.seen.get(i) {
                    return *v;
                }
                if !self.open.insert(*i) {
                    return 1;
                }
                let v = self.of(&self.doc.get(*i));
                self.open.remove(i);
                self.seen.insert(*i, v);
                return v;
            }
        }
        h.finish()
    }
    fn dict(&mut self, d: &Dict) -> u64 {
        // The order of the entries means nothing, and some never show.
        d.iter()
            .filter(|(k, _)| !["Parent", "P", "Popup", "StructParent", "StructParents", "LastModified", "PieceInfo", "Metadata", "Length"].iter().any(|s| *k == s))
            .map(|(k, v)| {
                let mut h = FxHasher::default();
                (k.as_bytes(), self.of(v)).hash(&mut h);
                h.finish()
            })
            .fold(0, u64::wrapping_add)
    }
    fn page(&mut self, id: Id) -> u64 {
        let mut h = FxHasher::default();
        let d = self.doc.page_dict(id);
        for k in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            let v = self.doc.page_attr(id, k);
            self.of(&v).hash(&mut h);
        }
        if let Some(c) = d.get("Contents") {
            self.of(c).hash(&mut h);
        }
        for k in ["Group", "UserUnit"] {
            if let Some(v) = d.get(k) {
                self.of(v).hash(&mut h);
            }
        }
        h.finish()
    }
}

fn later(then: &Doc, now: &Doc, b: &mut Prints) -> Later {
    let mut out = Later::default();
    let mut a = Prints::new(then);
    let (pa, pb) = (then.page_ids(), now.page_ids());
    let old: FxHashSet<Id> = pa.iter().copied().collect();
    let new: FxHashSet<Id> = pb.iter().copied().collect();
    out.added = pb.iter().filter(|p| !old.contains(p)).count();
    out.removed = pa.iter().filter(|p| !new.contains(p)).count();
    // Pages in another order count as changed.
    let (oa, ob): (Vec<Id>, Vec<Id>) = (pa.iter().copied().filter(|p| new.contains(p)).collect(), pb.iter().copied().filter(|p| old.contains(p)).collect());
    let moved: FxHashSet<Id> = oa.iter().zip(&ob).filter(|(a, b)| a != b).map(|p| *p.1).collect();
    for (i, p) in pb.iter().enumerate().filter(|(_, p)| old.contains(p)) {
        let mut differs = moved.contains(p) || a.page(*p) != b.page(*p);
        let notes = |d: &Doc, x: &mut Prints| -> FxHashMap<Id, (bool, u64)> {
            d.annot_ids(*p)
                .into_iter()
                .filter_map(|i| {
                    let o = d.get(i);
                    let k = d.name_of(o.as_dict()?, "Subtype")?;
                    (k != "Widget" && k != "Popup").then(|| (i, (k == "Link", x.of(&Obj::Ref(i)))))
                })
                .collect()
        };
        let (na, nb) = (notes(then, &mut a), notes(now, b));
        for (i, (link, h)) in &nb {
            if na.get(i).is_none_or(|x| x.1 != *h) {
                if *link { differs = true } else { out.notes += 1 }
            }
        }
        for (i, (link, _)) in &na {
            if !nb.contains_key(i) {
                if *link { differs = true } else { out.notes += 1 }
            }
        }
        if differs {
            out.pages.push(i);
        }
    }
    let (fa, fb) = (then.form(), now.form());
    let names: FxHashMap<&str, &crate::forms::Field> = fa.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut left = names.len();
    for f in &fb.fields {
        match names.get(f.name.as_str()) {
            Some(o) => {
                left = left.saturating_sub(1);
                if f.kind == FieldKind::Sign {
                    out.signed += (o.value.is_empty() && !f.value.is_empty()) as usize;
                    continue;
                }
                let looks = |f: &crate::forms::Field, d: &Doc, x: &mut Prints| -> Vec<u64> {
                    f.widgets.iter().map(|w| d.get(w.id).as_dict().map_or(0, |d| x.of(d.get("AP").unwrap_or(&Obj::Null)))).collect()
                };
                if o.value != f.value || looks(o, then, &mut a) != looks(f, now, b) {
                    out.filled.push(f.name.clone());
                }
            }
            None if f.kind == FieldKind::Sign && !f.value.is_empty() => out.signed += 1,
            // An empty place for a signature does no harm.
            None if f.kind == FieldKind::Sign => {}
            None => out.fields += 1,
        }
    }
    out.fields += left;
    out
}

// ---- Signing -----------------------------------------------------------------------------

/// Where the signature goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// A field that waits for it.
    Field(Id),
    New(Id, Rect),
    /// Not shown on any page.
    Hidden,
}

/// How the signature looks on the page.
#[derive(Clone)]
pub struct Face {
    /// A page with a picture of the handwriting.
    pub picture: Option<Doc>,
    pub name: bool,
    pub date: bool,
    pub reason: bool,
    pub location: bool,
    /// With words such as `Reason:` before each line.
    pub labels: bool,
}
impl Default for Face {
    fn default() -> Self {
        Self { picture: None, name: true, date: true, reason: true, location: true, labels: true }
    }
}

type Ask<'a> = &'a dyn Fn(&[u8]) -> Result<Vec<u8>, String>;

pub struct Wish<'a> {
    pub cert: &'a Cert,
    pub chain: &'a [Cert],
    /// Turns a SHA-256 digest into a signature.
    pub sign: Ask<'a>,
    /// Brings a question to a time server and its answer back.
    pub clock: Option<Ask<'a>>,
    pub place: Place,
    pub face: Face,
    pub reason: String,
    pub location: String,
    pub contact: String,
    /// To certify: 1 no changes, 2 filling in and signing, 3 comments as well.
    pub level: Option<u8>,
    pub time: i64,
}

/// `2026.12.24 04:35:11 +04'00'`, as such lines usually have it.
fn date_line(t: i64) -> String {
    let z = crate::ZONE.load(std::sync::atomic::Ordering::Relaxed);
    let (y, m, d, h, mi, s) = crate::civil(t + z as i64 * 60);
    format!("{y:04}.{m:02}.{d:02} {h:02}:{mi:02}:{s:02} {}{:02}'{:02}'", if z < 0 { '-' } else { '+' }, z.abs() / 60, z.abs() % 60)
}

/// The drawing for a place of this size.
pub fn draw_face(d: &mut Doc, f: &Face, who: &Cert, reason: &str, location: &str, time: i64, w: f64, h: f64) -> Id {
    let mut lines = vec![];
    let name = who.name();
    if f.name {
        lines.push(if f.labels { format!("Digitally signed by {name}") } else { name.clone() });
    }
    let mut add = |on: bool, label: &str, t: &str| {
        if on && !t.trim().is_empty() {
            lines.push(if f.labels { format!("{label}: {}", t.trim()) } else { t.trim().to_string() });
        }
    };
    add(f.reason, "Reason", reason);
    add(f.location, "Location", location);
    add(f.date, "Date", &date_line(time));
    let words = lines.join("\n");
    let mut pen = Pen::new();
    let font = Font::pick("Helvetica", false, false);
    // The largest size at which everything fits.
    let fit = |t: &str, w: f64, h: f64, most: f64| -> Laid {
        let (mut lo, mut hi) = (1., most);
        for _ in 0..12 {
            let m = (lo + hi) / 2.;
            let l = Laid::new(t, &font, m, w, Align::Left, 1.15);
            let long = t.split_whitespace().any(|x| Laid::new(x, &font, m, f64::INFINITY, Align::Left, 1.).widest() > w);
            if l.height() <= h && !long { lo = m } else { hi = m }
        }
        Laid::new(t, &font, lo, w, Align::Left, 1.15)
    };
    // The first base line of lines that stand in the middle of a box.
    let base = |l: &Laid, r: Rect| r.center().y + l.height() / 2. - (l.lead - l.size) / 2. - font.ascent() * l.size;
    let pad = (w.min(h) * 0.05).clamp(1., 4.);
    let area = Rect::new(pad, pad, w - pad, h - pad);
    // Picture or name on the left, the lines on the right; one above the other when it is narrow.
    let left = f.picture.is_some() || f.name && w > h * 1.6;
    let (a, b) = if !left {
        (Rect::ZERO, area)
    } else if lines.is_empty() {
        (area, Rect::ZERO)
    } else if w > h * 1.6 {
        let x = area.x0 + area.width() * 0.48;
        (Rect::new(area.x0, area.y0, x - pad, area.y1), Rect::new(x + pad, area.y0, area.x1, area.y1))
    } else {
        let y = area.y0 + area.height() * 0.5;
        (Rect::new(area.x0, y + pad / 2., area.x1, area.y1), Rect::new(area.x0, area.y0, area.x1, y - pad / 2.))
    };
    pen.save();
    if a.width() > 1. {
        match &f.picture {
            Some(p) if p.page_count() > 0 => {
                let form = d.import_page_form(p, p.page_ids()[0]);
                let (fw, fh) = d.form_size(form);
                let k = (a.width() / fw.max(1.)).min(a.height() / fh.max(1.));
                let c = a.center();
                pen.save().turn(Affine::new([k, 0., 0., k, c.x - fw * k / 2., c.y - fh * k / 2.])).object(form).restore();
            }
            _ => {
                let l = fit(&name, a.width(), a.height(), 40.);
                pen.fill([0.1; 3]).text(d, &l, &name, a.x0, base(&l, a));
            }
        }
    }
    if b.width() > 1. && !words.is_empty() {
        let l = fit(&words, b.width(), b.height(), 11.);
        pen.fill([0.1; 3]).text(d, &l, &words, b.x0, base(&l, b));
    }
    pen.restore();
    let form = pen.form(Rect::new(0., 0., w, h));
    d.add(form)
}

/// The whole file with a signature in it.
pub fn sign(doc: &Doc, w: &Wish) -> Result<Vec<u8>, String> {
    let mut d = doc.clone();
    let ids = d.page_ids();
    let first = *ids.first().ok_or("The document has no pages.")?;
    let fresh = |d: &Doc| d.free_field_name("Signature");
    let widget = match w.place {
        Place::Field(id) => id,
        Place::New(page, r) => {
            let n = fresh(&d);
            d.add_field(page, r, FieldKind::Sign, &n, &Dress { width: 0., ..Dress::default() })
        }
        Place::Hidden => {
            let n = fresh(&d);
            let id = d.add_field(first, Rect::ZERO, FieldKind::Sign, &n, &Dress { width: 0., ..Dress::default() });
            d.edit(id, |x| {
                x.set("F", 132);
                x.remove("AP");
                x.remove("MK");
            });
            id
        }
    };
    let form = d.form();
    let field = form.of.get(&widget).map(|x| form.fields[x.0].id).ok_or("The field for the signature is gone.")?;
    if w.place != Place::Hidden {
        let o = d.get(widget);
        let r = o.as_dict().and_then(|x| d.rect(x, "Rect")).unwrap_or_default();
        let turn = form.of.get(&widget).map_or(0, |x| d.dress(widget, &form.fields[x.0]).turn).rem_euclid(360);
        let (fw, fh) = if turn % 180 == 90 { (r.height(), r.width()) } else { (r.width(), r.height()) };
        if fw > 2. && fh > 2. {
            let mut f = draw_face(&mut d, &w.face, w.cert, &w.reason, &w.location, w.time, fw, fh);
            if turn != 0 {
                f = d.turned_form(f, turn as f64);
            }
            d.set_annot_form(widget, f);
        }
    }
    d.edit(widget, |x| {
        // Printed, and not to be moved.
        let f = match x.get("F") {
            Some(Obj::Int(i)) => *i,
            _ => 4,
        };
        x.set("F", f | 4 | 128);
    });

    let mark = crate::crypt::random::<16>();
    let mut room = 3000 + w.cert.der.len() + w.chain.iter().map(|c| c.der.len()).sum::<usize>() + w.cert.key.len() + if w.clock.is_some() { 12_000 } else { 0 };
    room += room % 2;
    const LONG: i64 = 9_999_999_999;
    let mut seal = mark.to_vec();
    seal.resize(room, 0);
    let mut v = dict! {
        "Type" => name("Sig"), "Filter" => name("Adobe.PPKLite"), "SubFilter" => name("adbe.pkcs7.detached"),
        "Name" => text(&w.cert.name()), "M" => text(&crate::pdf_date(w.time)),
        "ByteRange" => vec![Obj::Int(0), Obj::Int(LONG), Obj::Int(LONG), Obj::Int(LONG)], "Contents" => Obj::Str(seal),
        "Prop_Build" => dict! {"App" => dict! {"Name" => name("Papermoth")}},
    };
    for (k, t) in [("Reason", &w.reason), ("Location", &w.location), ("ContactInfo", &w.contact)] {
        if !t.trim().is_empty() {
            v.set(k, text(t.trim()));
        }
    }
    if let Some(p) = w.level {
        v.set("Reference", vec![Obj::Dict(dict! {
            "Type" => name("SigRef"), "TransformMethod" => name("DocMDP"),
            "TransformParams" => dict! {"Type" => name("TransformParams"), "P" => p as i64, "V" => name("1.2")},
        })]);
    }
    let v = d.add(v);
    d.edit(field, |x| {
        x.set("V", v);
    });
    let root = d.root();
    if w.level.is_some() {
        let p = d.dict_of(&d.catalog_dict(), "Perms").with("DocMDP", v);
        d.edit(root, |x| {
            x.set("Perms", p);
        });
    }
    let form = crate::forms::form_id(&mut d);
    d.edit(form, |x| {
        x.set("SigFlags", 3);
        // Other programs would draw all fields again, and so change the file.
        x.remove("NeedAppearances");
    });

    let from = if d.can_append() { d.file().as_ref().len() } else { 0 };
    let mut out = d.to_bytes(&SaveOptions::default());
    let find = |out: &[u8], w: &[u8]| crate::versions::find(&out[from..], w).map(|i| i + from);
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02X}")).collect::<String>();
    let lost = "The place for the seal was not found in the file.";
    let at = find(&out, hex(&mark).as_bytes()).ok_or(lost)?;
    let end = at + room * 2;
    if out.get(at - 1) != Some(&b'<') || out.get(end) != Some(&b'>') {
        return Err(lost.into());
    }
    let (b, c) = (at - 1, end + 1);
    let was = format!("/ByteRange[0 {LONG} {LONG} {LONG}]");
    let p = find(&out, was.as_bytes()).ok_or(lost)?;
    let mut range = format!("/ByteRange[0 {b} {c} {}]", out.len() - c);
    range.extend(std::iter::repeat_n(' ', was.len() - range.len()));
    out[p..p + was.len()].copy_from_slice(range.as_bytes());

    let digest = Hash::Sha256.run(&[&out[..b], &out[c..]]);
    let body = make(w, &digest)?;
    if body.len() > room {
        return Err("The seal is larger than the place kept for it.".into());
    }
    out[at..at + body.len() * 2].copy_from_slice(hex(&body).as_bytes());
    // The marks that kept the place are gone when nothing covers them.
    let used = body.len() * 2;
    if used < 32 {
        return Err(lost.into());
    }
    Ok(out)
}

/// The seal: the digest, the signer and the signature over both.
fn make(w: &Wish, digest: &[u8]) -> Result<Vec<u8>, String> {
    let attr = |id: &str, v: Vec<u8>| seq(&[&oid(id), &der::set(vec![v])]);
    // Names the certificate, so that nobody can put another in its place.
    let who = seq(&[&seq(&[&seq(&[
        &der::octets(&crate::crypt::sha256(&[&w.cert.der])),
        &seq(&[&seq(&[&around(4, &w.cert.issuer)]), &tlv(der::INT, &w.cert.serial)]),
    ])])]);
    let mut attrs = der::set(vec![
        attr("1.2.840.113549.1.9.3", oid(DATA)),
        attr("1.2.840.113549.1.9.5", der::time(w.time)),
        attr("1.2.840.113549.1.9.4", der::octets(digest)),
        attr("1.2.840.113549.1.9.16.2.47", who),
    ]);
    let sig = (w.sign)(&crate::crypt::sha256(&[&attrs]))?;
    attrs[0] = 0xa0;
    let sha = method(SHA256, true);
    let mut info = vec![der::num(1), seq(&[&w.cert.issuer, &tlv(der::INT, &w.cert.serial)]), sha.clone(), attrs, Key::how(w.cert), der::octets(&sig)];
    if let Some(ask) = w.clock {
        let nonce = crate::crypt::random::<8>();
        let print = crate::crypt::sha256(&[&sig]);
        let q = seq(&[&der::num(1), &seq(&[&sha, &der::octets(&print)]), &uint(&nonce), &der::yes()]);
        let a = ask(&q)?;
        let odd = || "The time server gave no usable answer.".to_string();
        let token = Der::one(&a).and_then(|a| a.kid(1)).ok_or_else(odd)?;
        stamped(token.all, &|h| h.run(&[&sig])).ok_or_else(odd)?;
        info.push(around(1, &attr(STAMP, token.all.to_vec())));
    }
    let info = tlv(SEQ, &info.concat());
    let certs: Vec<u8> = std::iter::once(w.cert).chain(w.chain).flat_map(|c| c.der.clone()).collect();
    let body = seq(&[&der::num(1), &der::set(vec![sha]), &seq(&[&oid(DATA)]), &around(0, &certs), &der::set(vec![info])]);
    Ok(seq(&[&oid(SIGNED), &around(0, &body)]))
}

/// Take a signature out again, so that its field can be signed anew.
pub fn clear(doc: &mut Doc, s: &Signature) {
    doc.edit(s.field, |d| d.remove("V"));
    let form = doc.form();
    if let Some(f) = form.fields.iter().find(|f| f.id == s.field) {
        for w in &f.widgets {
            let dress = doc.dress(w.id, f);
            doc.redress(w.id, &dress);
            doc.edit(w.id, |d| {
                let f = match d.get("F") {
                    Some(Obj::Int(i)) => *i,
                    _ => 4,
                };
                d.set("F", f & !128);
            });
        }
    }
    let root = doc.root();
    if s.purpose == Purpose::Certify {
        doc.edit(root, |d| d.remove("Perms"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert::tests::someone;

    fn wish<'a>(sign: Ask<'a>, place: Place) -> Wish<'a> {
        let b = someone();
        Wish {
            cert: &b.cert, chain: &[], sign, clock: None, place, face: Face::default(), reason: "I agree (all of it)".into(),
            location: "Dubai".into(), contact: String::new(), level: None, time: 1_800_000_000,
        }
    }
    fn paper() -> Doc {
        let mut d = Doc::blank();
        for i in 0..2 {
            let p = d.insert_blank(i, 400., 300.);
            d.add_field(p, Rect::new(20., 200., 200., 220.), FieldKind::Text, &format!("t{i}"), &Dress::default());
        }
        Doc::open(d.to_bytes(&SaveOptions { rewrite: true, ..SaveOptions::default() }), "").unwrap()
    }

    #[test]
    fn signed_and_checked() {
        let b = someone();
        let key = |d: &[u8]| b.sign(d);
        let d = paper();
        let page = d.page_ids()[0];
        let f = sign(&d, &wish(&key, Place::New(page, Rect::new(200., 40., 380., 100.)))).unwrap();
        assert!(f.starts_with(d.file().as_ref()), "only added to");
        let one = Doc::open(f.clone(), "").unwrap();
        assert!(one.is_signed());
        let s = check(&one, "", &[], &[]);
        assert_eq!(s.len(), 1);
        let s = &s[0];
        assert_eq!((&s.state, s.trust, s.who.as_str(), s.reason.as_str()), (&State::Good, Trust::Own, "Jörg Test", "I agree (all of it)"));
        assert_eq!((s.said, s.end, s.later.none(), s.expired), (Some(1_800_000_000), f.len(), true, false));
        assert!(!s.bad() && !s.fine());
        assert!(check(&one, "", &[], std::slice::from_ref(&b.cert))[0].fine());
        assert_eq!(s.place.as_ref().map(|p| p.0), Some(0));

        // One changed byte in the signed part.
        let mut x = f.clone();
        let at = x.windows(5).position(|w| w == b"/Rect").unwrap() + 7;
        x[at] = if x[at] == b'1' { b'2' } else { b'1' };
        assert_eq!(check(&Doc::open(x, "").unwrap(), "", &[], &[])[0].state, State::Changed);

        // A field filled in and a second signature are fine; the first one stays good.
        let mut two = one.clone();
        let mut form = two.form();
        two.fill(&mut form, 0, vec!["yes".into()]);
        let f2 = sign(&two, &wish(&key, Place::Hidden)).unwrap();
        assert!(f2.starts_with(&f));
        let d2 = Doc::open(f2, "").unwrap();
        let v = check(&d2, "", &[], &[]);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].state, State::Good);
        assert_eq!(v[0].later, Later { filled: vec!["t0".into()], signed: 1, ..Later::default() });
        assert!(!v[0].bad() && v[0].later.words() == "1 field filled in and 1 more signature");
        assert!(v[1].later.none() && v[1].place.is_none());

        // A page that was drawn on is not.
        let mut d3 = d2.clone();
        let p = d3.page_ids()[1];
        d3.add_content(p, b"0 0 100 100 re f", false);
        let v = check(&d3, "", &[], &[]);
        assert_eq!(v[1].later.pages, [1]);
        assert!(v[0].bad() && v[1].bad());
    }

    /// Another program, written by others, comes to the same answer.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn openssl_agrees() {
        use std::process::Command;
        if !Command::new("openssl").arg("version").output().is_ok_and(|o| o.status.success()) {
            return;
        }
        let b = someone();
        let key = |d: &[u8]| b.sign(d);
        let f = sign(&paper(), &wish(&key, Place::Hidden)).unwrap();
        let at = f.windows(10).rposition(|w| w == b"/ByteRange").unwrap();
        let t = String::from_utf8_lossy(&f[at..at + 120]).into_owned();
        let v: Vec<usize> = t.split(['[', ']']).nth(1).unwrap().split_whitespace().map(|n| n.parse().unwrap()).collect();
        let hex: Vec<u8> = f[v[1]..v[2]].iter().copied().filter(u8::is_ascii_hexdigit).collect();
        let seal: Vec<u8> = hex.chunks(2).map(|h| u8::from_str_radix(std::str::from_utf8(h).unwrap(), 16).unwrap()).collect();
        let seal = Der::one(&seal).unwrap().all;
        let mut data = f[..v[1]].to_vec();
        data.extend(&f[v[2]..]);
        assert_eq!(v[2] + v[3], f.len(), "the whole file is covered");
        let dir = std::env::temp_dir().join(format!("papermoth-seal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ask = |data: &[u8]| {
            std::fs::write(dir.join("seal"), seal).unwrap();
            std::fs::write(dir.join("data"), data).unwrap();
            Command::new("openssl").current_dir(&dir).args(["cms", "-verify", "-inform", "DER", "-binary", "-noverify", "-in", "seal", "-content", "data", "-out", "out"]).output().unwrap()
        };
        let good = ask(&data);
        assert!(good.status.success(), "{}", String::from_utf8_lossy(&good.stderr));
        data[200] ^= 1;
        assert!(!ask(&data).status.success());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn certified() {
        let b = someone();
        let key = |d: &[u8]| b.sign(d);
        let d = paper();
        let mut w = wish(&key, Place::Hidden);
        w.level = Some(2);
        let one = Doc::open(sign(&d, &w).unwrap(), "").unwrap();
        let v = check(&one, "", &[], &[]);
        assert_eq!((v[0].purpose, v[0].level), (Purpose::Certify, Some(2)));
        let mut two = one.clone();
        let p = two.page_ids()[0];
        two.add_annot(p, &crate::annots::Annot { kind: crate::annots::Kind::Note, rect: Rect::new(10., 10., 30., 30.), contents: "hm".into(), ..Default::default() });
        let v = check(&two, "", &[], &[]);
        assert_eq!(v[0].later.notes, 1);
        assert!(v[0].bad(), "comments were not allowed");
        // Taken out again, there is nothing left to check.
        let mut three = one.clone();
        clear(&mut three, &v[0]);
        assert!(check(&three, "", &[], &[]).is_empty() && !three.is_signed());
    }

    #[test]
    fn with_a_password() {
        let b = someone();
        let key = |d: &[u8]| b.sign(d);
        let mut d = paper();
        let lock = crate::crypt::NewLock { open: "abc".into(), ..Default::default() };
        d = d.renewed(&SaveOptions { security: crate::write::Security::Lock(lock), ..SaveOptions::default() }, "abc").unwrap();
        let f = sign(&d, &wish(&key, Place::Hidden)).unwrap();
        let v = check(&Doc::open(f, "abc").unwrap(), "abc", &[], &[]);
        assert_eq!((v[0].state.clone(), v[0].reason.as_str()), (State::Good, "I agree (all of it)"));
    }

    #[test]
    fn a_time_server() {
        // A small one of our own: it signs what it is asked with the same key.
        let b = someone();
        let key = |d: &[u8]| b.sign(d);
        let clock = |q: &[u8]| -> Result<Vec<u8>, String> {
            let print = Der::one(q).unwrap().kid(1).unwrap().all.to_vec();
            let info = seq(&[&der::num(1), &oid("1.2.3"), &print, &der::num(7), &tlv(24, b"20270115080005Z")]);
            let attr = |id: &str, v: Vec<u8>| seq(&[&oid(id), &der::set(vec![v])]);
            let mut a = der::set(vec![attr("1.2.840.113549.1.9.3", oid("1.2.840.113549.1.9.16.1.4")), attr("1.2.840.113549.1.9.4", der::octets(&crate::crypt::sha256(&[&info])))]);
            let s = b.sign(&crate::crypt::sha256(&[&a])).unwrap();
            a[0] = 0xa0;
            let sha = method(SHA256, true);
            let i = seq(&[&der::num(1), &seq(&[&b.cert.issuer, &tlv(der::INT, &b.cert.serial)]), &sha, &a, &method("1.2.840.113549.1.1.1", true), &der::octets(&s)]);
            let body = seq(&[&der::num(3), &der::set(vec![sha]), &seq(&[&oid("1.2.840.113549.1.9.16.1.4"), &around(0, &der::octets(&info))]), &around(0, &b.cert.der), &der::set(vec![i])]);
            Ok(seq(&[&seq(&[&der::num(0)]), &seq(&[&oid(SIGNED), &around(0, &body)])]))
        };
        let d = paper();
        let mut w = wish(&key, Place::Hidden);
        w.clock = Some(&clock);
        let v = check(&Doc::open(sign(&d, &w).unwrap(), "").unwrap(), "", &[], &[]);
        let t = v[0].stamped.clone().unwrap();
        assert_eq!((t.0, t.1.as_str(), &v[0].state), (1_800_000_005, "Jörg Test", &State::Good));
        // An answer about something else is refused.
        let wrong = |_: &[u8]| clock(&seq(&[&der::num(1), &seq(&[&method(SHA256, true), &der::octets(&[1; 32])])]));
        w.clock = Some(&wrong);
        assert!(sign(&d, &w).is_err());
    }
}
