//! Properties of a document: title, page numbers, layers, attached files, fonts.

use crate::content::FontInfo;
use crate::doc::Doc;
use crate::obj::*;
use crate::outline::walk_tree;
use crate::render::Painter;
use rustc_hash::{FxHashMap, FxHashSet};

/// The document's description.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
    pub creator: String,
    pub producer: String,
    pub created: String,
    pub modified: String,
}

impl Doc {
    pub fn info(&self) -> Info {
        let d = self.dict_of(&self.trailer, "Info");
        let t = |k: &str| self.text(&d, k).unwrap_or_default();
        Info {
            title: t("Title"),
            author: t("Author"),
            subject: t("Subject"),
            keywords: t("Keywords"),
            creator: t("Creator"),
            producer: t("Producer"),
            created: t("CreationDate"),
            modified: t("ModDate"),
        }
    }
    pub fn set_info(&mut self, i: &Info) {
        let id = match self.trailer.id("Info") {
            Some(i) => i,
            None => {
                let d = self.dict_of(&self.trailer, "Info");
                let i = self.add(d);
                self.set_trailer("Info", i);
                i
            }
        };
        self.edit(id, |d| {
            for (k, v) in [
                ("Title", &i.title),
                ("Author", &i.author),
                ("Subject", &i.subject),
                ("Keywords", &i.keywords),
                ("Creator", &i.creator),
                ("Producer", &i.producer),
                ("CreationDate", &i.created),
                ("ModDate", &i.modified),
            ] {
                if v.is_empty() {
                    d.remove(k);
                } else {
                    d.set(k, text(v));
                }
            }
        });
        self.fix_metadata(i);
    }
    /// The same description is often kept a second time as XML; let it agree.
    fn fix_metadata(&mut self, i: &Info) {
        let Some(id) = self.catalog().as_dict().and_then(|d| d.id("Metadata")) else { return };
        let Some(x) = self.data(id).and_then(|d| String::from_utf8(d).ok()) else { return };
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let mut x = x;
        for (tag, v) in [("dc:title", &i.title), ("dc:description", &i.subject), ("dc:creator", &i.author)] {
            let (a, b) = (format!("<{tag}>"), format!("</{tag}>"));
            if let (Some(s), Some(e)) = (x.find(&a), x.find(&b))
                && s < e
            {
                let list = if tag == "dc:creator" { "Seq" } else { "Alt" };
                let lang = if list == "Alt" { " xml:lang=\"x-default\"" } else { "" };
                x.replace_range(s + a.len()..e, &format!("<rdf:{list}><rdf:li{lang}>{}</rdf:li></rdf:{list}>", esc(v)));
            }
        }
        for (tag, v) in [("pdf:Keywords", &i.keywords), ("pdf:Producer", &i.producer), ("xmp:CreatorTool", &i.creator)] {
            let (a, b) = (format!("<{tag}>"), format!("</{tag}>"));
            if let (Some(s), Some(e)) = (x.find(&a), x.find(&b))
                && s < e
            {
                x.replace_range(s + a.len()..e, &esc(v));
            }
        }
        self.set(id, Stream::raw(dict! {"Type" => name("Metadata"), "Subtype" => name("XML")}, x.into_bytes()));
    }

    /// The page numbers as printed: `i`, `ii`, `1`, `A-3`, …
    pub fn page_labels(&self) -> Option<Vec<String>> {
        let ranges = self.label_ranges();
        if ranges.is_empty() {
            return None;
        }
        let n = self.page_count();
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(match ranges.iter().rev().find(|r| r.from <= i) {
                Some(r) => r.label(i - r.from),
                None => (i + 1).to_string(),
            });
        }
        Some(out)
    }
    pub fn label_ranges(&self) -> Vec<LabelRange> {
        let cat = self.catalog_dict();
        let mut v = vec![];
        if let Some(t) = cat.get("PageLabels") {
            walk_tree(self, t, "Nums", &mut |k, o| {
                let o = self.res(o);
                let (Some(from), Some(d)) = (k.as_i64(), o.as_dict()) else { return };
                v.push(LabelRange {
                    from: from.max(0) as usize,
                    style: self.name_of(d, "S").and_then(|s| s.chars().next()),
                    prefix: self.text(d, "P").unwrap_or_default(),
                    start: self.int(d, "St").unwrap_or(1).max(1) as usize,
                });
            });
        }
        v.sort_by_key(|r| r.from);
        v
    }
    pub fn set_label_ranges(&mut self, v: &[LabelRange]) {
        let mut a = vec![];
        for r in v {
            let mut d = Dict::new();
            if let Some(s) = r.style {
                d.set("S", name(&s.to_string()));
            }
            if !r.prefix.is_empty() {
                d.set("P", text(&r.prefix));
            }
            if r.start != 1 {
                d.set("St", r.start);
            }
            a.extend([Obj::from(r.from), Obj::Dict(d)]);
        }
        let root = self.root();
        self.edit(root, |d| {
            if a.is_empty() {
                d.remove("PageLabels");
            } else {
                d.set("PageLabels", dict! {"Nums" => a});
            }
        });
    }

    /// The layers, in the order the author gave them.
    pub fn layers(&self) -> Vec<Layer> {
        let cat = self.catalog_dict();
        let p = self.dict_of(&cat, "OCProperties");
        let all: Vec<Id> =
            self.key(&p, "OCGs").as_arr().unwrap_or(&[]).iter().filter_map(Obj::as_ref_id).collect();
        let d = self.dict_of(&p, "D");
        let list = |k: &str| -> FxHashSet<Id> {
            self.key(&d, k).as_arr().unwrap_or(&[]).iter().filter_map(Obj::as_ref_id).collect()
        };
        let (on, off, locked) = (list("ON"), list("OFF"), list("Locked"));
        let base_off = d.is("BaseState", "OFF");
        let mut out = vec![];
        let mut done = FxHashSet::default();
        let make = |id: Id, depth: usize| {
            let o = self.get(id);
            let g = o.as_dict()?;
            Some(Layer {
                id: Some(id),
                name: self.text(g, "Name").unwrap_or_default(),
                on: if base_off { on.contains(&id) } else { !off.contains(&id) },
                locked: locked.contains(&id),
                depth,
            })
        };
        fn walk(
            doc: &Doc,
            o: &Obj,
            depth: usize,
            out: &mut Vec<Layer>,
            done: &mut FxHashSet<Id>,
            make: &dyn Fn(Id, usize) -> Option<Layer>,
        ) {
            let r = doc.res(o);
            for (i, x) in r.as_arr().unwrap_or(&[]).iter().enumerate() {
                match (x, &*doc.res(x)) {
                    (_, Obj::Arr(_)) if depth < 12 => walk(doc, x, depth + 1, out, done, make),
                    (Obj::Ref(id), Obj::Dict(_)) => {
                        if done.insert(*id) {
                            out.extend(make(*id, depth));
                        }
                    }
                    (_, s @ Obj::Str(_)) if i == 0 => out.push(Layer {
                        id: None,
                        name: s.text().unwrap_or_default(),
                        on: true,
                        locked: false,
                        depth: depth.saturating_sub(1),
                    }),
                    _ => {}
                }
            }
        }
        if let Some(o) = d.get("Order") {
            walk(self, o, 0, &mut out, &mut done, &make);
        }
        for id in all {
            if done.insert(id) {
                out.extend(make(id, 0));
            }
        }
        out
    }
    /// Which layers are off, given those switched by hand.
    pub fn layers_off(&self, by_hand: &FxHashMap<Id, bool>) -> FxHashSet<Id> {
        self.layers()
            .into_iter()
            .filter_map(|l| {
                let id = l.id?;
                (!by_hand.get(&id).copied().unwrap_or(l.on)).then_some(id)
            })
            .collect()
    }
    /// Make the way layers are switched now the way the file opens.
    pub fn keep_layers(&mut self, by_hand: &FxHashMap<Id, bool>) {
        let off: Vec<Obj> = self.layers_off(by_hand).into_iter().map(Obj::Ref).collect();
        let root = self.root();
        let mut p = self.dict_of(&self.catalog_dict(), "OCProperties");
        if p.is_empty() {
            return;
        }
        let mut d = self.dict_of(&p, "D");
        d.remove("BaseState");
        d.remove("ON");
        d.set("OFF", off);
        p.set("D", d);
        self.edit(root, |c| {
            c.set("OCProperties", p);
        });
    }
    /// A new layer that is on.
    pub fn add_layer(&mut self, title: &str) -> Id {
        let id = self.add(dict! {"Type" => name("OCG"), "Name" => text(title)});
        let root = self.root();
        let mut p = self.dict_of(&self.catalog_dict(), "OCProperties");
        let mut d = self.dict_of(&p, "D");
        let push = |x: &mut Dict, k: &str, me: &Doc| {
            let mut v = me.key(x, k).as_arr().unwrap_or(&[]).to_vec();
            v.push(Obj::Ref(id));
            x.set(k, v);
        };
        push(&mut p, "OCGs", self);
        push(&mut d, "Order", self);
        p.set("D", d);
        self.edit(root, |c| {
            c.set("OCProperties", p);
        });
        id
    }

    /// The files attached to the document as a whole.
    pub fn attachments(&self) -> Vec<Attachment> {
        let cat = self.catalog_dict();
        let names = self.dict_of(&cat, "Names");
        let mut v = vec![];
        if let Some(t) = names.get("EmbeddedFiles") {
            walk_tree(self, t, "Names", &mut |k, o| {
                let o = self.res(o);
                if let Some(d) = o.as_dict() {
                    v.extend(self.attachment(d, k.as_str().unwrap_or(&[]).to_vec()));
                }
            });
        }
        v
    }
    /// Read a file specification.
    pub fn attachment(&self, d: &Dict, key: Vec<u8>) -> Option<Attachment> {
        let ef = self.dict_of(d, "EF");
        let data = ef.id("UF").or(ef.id("F"))?;
        let s = self.get(data);
        let s = s.as_stream()?;
        let p = self.dict_of(&s.dict, "Params");
        Some(Attachment {
            name: self.text(d, "UF").or_else(|| self.text(d, "F")).unwrap_or_else(|| decode_text(&key)),
            note: self.text(d, "Desc").unwrap_or_default(),
            size: self.int(&p, "Size").map_or(s.data.len(), |v| v as usize),
            modified: self.text(&p, "ModDate").unwrap_or_default(),
            data,
            key,
        })
    }
    pub fn file_spec(&mut self, file: &str, bytes: &[u8], note: &str) -> Id {
        let data = self.add(Stream::new(
            dict! {
                "Type" => name("EmbeddedFile"),
                "Params" => dict! {"Size" => bytes.len(), "CheckSum" => crate::crypt::md5(&[bytes]).to_vec(), "ModDate" => text(&crate::now())},
            },
            bytes,
        ));
        let mut d = dict! {
            "Type" => name("Filespec"), "F" => text(file), "UF" => text(file),
            "EF" => dict! {"F" => data, "UF" => data},
        };
        if !note.is_empty() {
            d.set("Desc", text(note));
        }
        self.add(d)
    }
    pub fn attach(&mut self, file: &str, bytes: &[u8], note: &str) {
        let spec = self.file_spec(file, bytes, note);
        let mut v: Vec<(Vec<u8>, Obj)> = self.attached_names();
        let mut key = encode_text(file);
        while v.iter().any(|(k, _)| *k == key) {
            key.push(b'_');
        }
        v.push((key, Obj::Ref(spec)));
        self.set_attached(v);
    }
    pub fn detach(&mut self, key: &[u8]) {
        let mut v = self.attached_names();
        v.retain(|(k, _)| k != key);
        self.set_attached(v);
    }
    fn attached_names(&self) -> Vec<(Vec<u8>, Obj)> {
        let names = self.dict_of(&self.catalog_dict(), "Names");
        let mut v = vec![];
        if let Some(t) = names.get("EmbeddedFiles") {
            walk_tree(self, t, "Names", &mut |k, o| {
                v.push((k.as_str().unwrap_or(&[]).to_vec(), o.clone()));
            });
        }
        v
    }
    fn set_attached(&mut self, mut v: Vec<(Vec<u8>, Obj)>) {
        v.sort_by(|a, b| a.0.cmp(&b.0));
        let root = self.root();
        let mut names = self.dict_of(&self.catalog_dict(), "Names");
        if v.is_empty() {
            names.remove("EmbeddedFiles");
        } else {
            let a: Vec<Obj> = v.into_iter().flat_map(|(k, o)| [Obj::Str(k), o]).collect();
            names.set("EmbeddedFiles", dict! {"Names" => a});
        }
        self.edit(root, |d| {
            d.set("Names", names);
        });
    }

    /// The fonts used anywhere, by name.
    pub fn fonts(&self, painter: &mut Painter, max_pages: usize) -> Vec<FontInfo> {
        let mut v: Vec<FontInfo> = vec![];
        for p in self.page_ids().iter().take(max_pages) {
            for f in painter.scene(self, *p, false, &Default::default()).fonts {
                if !f.name.is_empty() && !v.iter().any(|x| x.name == f.name && x.embedded == f.embedded) {
                    v.push(f);
                }
            }
        }
        v.sort_by_key(|f| f.name.to_lowercase());
        v
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LabelRange {
    /// Position of the first page it applies to, from zero.
    pub from: usize,
    /// `D` 1 2 3, `r` i ii iii, `R` I II III, `a` a b c, `A` A B C, or none.
    pub style: Option<char>,
    pub prefix: String,
    pub start: usize,
}

impl LabelRange {
    pub fn label(&self, nth: usize) -> String {
        let n = self.start + nth;
        let s = match self.style {
            Some('D') => n.to_string(),
            Some('R') => roman(n),
            Some('r') => roman(n).to_lowercase(),
            Some(c @ ('A' | 'a')) => {
                let l = char::from(c as u8 + ((n - 1) % 26) as u8);
                String::from(l).repeat((n - 1) / 26 + 1)
            }
            _ => String::new(),
        };
        format!("{}{s}", self.prefix)
    }
}

pub fn roman(mut n: usize) -> String {
    let mut s = String::new();
    for (v, r) in [
        (1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"),
        (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I"),
    ] {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// None for a heading.
    pub id: Option<Id>,
    pub name: String,
    pub on: bool,
    pub locked: bool,
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub note: String,
    pub size: usize,
    pub modified: String,
    pub data: Id,
    pub key: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::{self, Outline, Target};
    #[test]
    fn labels() {
        let r = LabelRange { from: 0, style: Some('r'), prefix: "x-".into(), start: 4 };
        assert_eq!(r.label(0), "x-iv");
        assert_eq!(roman(1999), "MCMXCIX");
        assert_eq!(LabelRange { from: 0, style: Some('A'), prefix: String::new(), start: 1 }.label(27), "BB");
    }
    #[test]
    fn bookmarks_labels_files() {
        let mut d = Doc::blank();
        let a = d.insert_blank(0, 200., 300.);
        let b = d.insert_blank(1, 200., 300.);
        let v = vec![Outline {
            title: "One – première".into(),
            target: Some(Target::Page(outline::Dest { page: b, view: outline::View::Fit })),
            kids: vec![Outline { title: "Two".into(), target: Some(Target::Web("https://example.org".into())), ..Default::default() }],
            open: true,
            bold: true,
            ..Default::default()
        }];
        outline::write(&mut d, &v);
        d.set_label_ranges(&[LabelRange { from: 0, style: Some('r'), prefix: String::new(), start: 1 }, LabelRange { from: 1, style: Some('D'), prefix: String::new(), start: 1 }]);
        d.attach("notes.txt", b"hello", "a note");
        let e = Doc::open(d.to_bytes(&Default::default()), "").unwrap();
        let mut w = outline::read(&e);
        w[0].id = None;
        w[0].kids[0].id = None;
        assert_eq!(w[0].title, v[0].title);
        assert_eq!(w[0].kids[0].target, v[0].kids[0].target);
        assert_eq!(e.page_labels().unwrap(), ["i", "1"]);
        let f = e.attachments();
        assert_eq!((f[0].name.as_str(), f[0].size), ("notes.txt", 5));
        assert_eq!(e.data(f[0].data).unwrap(), b"hello");
        assert_eq!(e.page_ids().len(), 2);
        let _ = a;
    }
}
