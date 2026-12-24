//! Earlier versions that a file still carries: every save that only added to it left one behind.

use crate::doc::Doc;

#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    /// The file up to here is this version.
    pub len: usize,
    pub pages: usize,
    /// When it was saved, as the file says.
    pub when: Option<i64>,
    /// Names of the signatures that cover just this much.
    pub signed: Vec<String>,
}

/// Where versions may end: after every `%%EOF`.
fn ends(b: &[u8]) -> Vec<usize> {
    let mut v = vec![];
    let mut at = 0;
    while let Some(i) = find(&b[at..], b"%%EOF") {
        let mut e = at + i + 5;
        at = e;
        while b.get(e).is_some_and(|c| matches!(c, b'\r' | b'\n')) && e < at + 2 {
            e += 1;
        }
        // A real end has a pointer to its table just before it.
        let s = (at - 5).saturating_sub(48);
        if find(&b[s..at], b"startxref").is_some() {
            v.push(e);
        }
    }
    v
}
/// Quick search for a short word in a long file.
pub(crate) fn find(b: &[u8], w: &[u8]) -> Option<usize> {
    memchr::memmem::find(b, w)
}

/// How many versions the file holds, the present one included. Quick, and may count one too many
/// for files made for the web, which carry a second table at their start.
pub fn count(doc: &Doc) -> usize {
    let b = doc.file().as_ref();
    let v = ends(b);
    let web = find(&b[..b.len().min(2048)], b"/Linearized").is_some();
    v.len().saturating_sub(web as usize).max(1)
}

/// All versions, the oldest first.
pub fn list(doc: &Doc, password: &str) -> Vec<Version> {
    let b = doc.file().as_ref();
    let mut out: Vec<Version> = vec![];
    let sealed = seals(doc);
    let mut last = 0;
    for e in ends(b) {
        // Ends that are only a few bytes apart are one.
        if e < last + 20 {
            continue;
        }
        let Some(d) = part(doc, e, password) else { continue };
        if d.was_repaired() {
            continue;
        }
        last = e;
        let i = d.info();
        let when = crate::read_date(&i.modified).or_else(|| crate::read_date(&i.created));
        let signed = sealed.iter().filter(|s| s.0 >= e.saturating_sub(4) && s.0 <= e + 4).map(|s| s.1.clone()).collect();
        out.push(Version { len: e, pages: d.page_count(), when, signed });
    }
    out
}

/// The document as it was.
pub fn open(doc: &Doc, v: &Version, password: &str) -> Option<Doc> {
    part(doc, v.len, password)
}

struct Part(hayro_syntax::PdfData, usize);
impl AsRef<[u8]> for Part {
    fn as_ref(&self) -> &[u8] {
        &self.0.as_ref()[..self.1]
    }
}
/// The start of the file as a document, without a copy of it.
pub(crate) fn part(doc: &Doc, len: usize, password: &str) -> Option<Doc> {
    if len > doc.file().as_ref().len() {
        return None;
    }
    Doc::open(std::sync::Arc::new(Part(doc.file().clone(), len)), password).ok()
}

/// Where the bytes covered by each signature end, and who signed.
fn seals(doc: &Doc) -> Vec<(usize, String)> {
    let mut out = vec![];
    for f in &doc.form().fields {
        if f.kind != crate::forms::FieldKind::Sign {
            continue;
        }
        let o = doc.get(f.id);
        let Some(d) = o.as_dict() else { continue };
        let s = doc.dict_of(d, "V");
        let r = doc.floats(&doc.key(&s, "ByteRange"));
        if let [_, _, c, e] = r[..] {
            out.push(((c + e) as usize, doc.text(&s, "Name").unwrap_or_else(|| f.name.clone())));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::SaveOptions;
    #[test]
    fn three_versions() {
        let mut d = Doc::blank();
        d.insert_blank(0, 100., 100.);
        let one = d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() });
        let mut d = Doc::open(one.clone(), "").unwrap();
        d.insert_blank(1, 100., 100.);
        let two = d.to_bytes(&SaveOptions::default());
        assert!(two.starts_with(&one));
        let mut d = Doc::open(two, "").unwrap();
        d.insert_blank(2, 100., 100.);
        let d = Doc::open(d.to_bytes(&SaveOptions::default()), "").unwrap();
        let v = list(&d, "");
        assert_eq!(v.iter().map(|v| v.pages).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(count(&d), 3);
        assert_eq!(open(&d, &v[0], "").unwrap().page_count(), 1);
    }
}
