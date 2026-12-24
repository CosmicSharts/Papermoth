//! Bookmarks, links and the places they lead to.

use crate::doc::Doc;
use crate::obj::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

/// How a place on a page is shown.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum View {
    /// Left, top (page space) and zoom; missing values stay as they are.
    At(Option<f64>, Option<f64>, Option<f64>),
    #[default]
    Fit,
    FitWidth(Option<f64>),
    FitHeight(Option<f64>),
    Box(kurbo::Rect),
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Dest {
    pub page: Id,
    pub view: View,
}

impl Dest {
    pub fn to_obj(&self) -> Obj {
        let n = |v: Option<f64>| v.map_or(Obj::Null, Obj::from);
        let mut a = vec![Obj::Ref(self.page)];
        match &self.view {
            View::At(x, y, z) => a.extend([name("XYZ"), n(*x), n(*y), n(*z)]),
            View::Fit => a.push(name("Fit")),
            View::FitWidth(y) => a.extend([name("FitH"), n(*y)]),
            View::FitHeight(x) => a.extend([name("FitV"), n(*x)]),
            View::Box(r) => a.extend([name("FitR"), r.x0.into(), r.y0.into(), r.x1.into(), r.y1.into()]),
        }
        Obj::Arr(a)
    }
}

/// What a bookmark, link or button does.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Page(Dest),
    Web(String),
    /// Another file, and the page in it.
    File(String, Option<usize>),
    /// NextPage, PrevPage, FirstPage, LastPage, Print, …
    Named(String),
    Script(String),
    Reset(Dict),
    Submit(Dict),
    Hide(Dict),
    Layers(Dict),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub title: String,
    pub target: Option<Target>,
    pub kids: Vec<Outline>,
    pub open: bool,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<[f32; 3]>,
    /// The object it was read from; new ones have none.
    pub id: Option<Id>,
}

/// Walk a name or number tree. Returns the objects it is made of.
pub fn walk_tree(doc: &Doc, top: &Obj, leaf: &str, f: &mut dyn FnMut(&Obj, &Obj)) -> FxHashSet<Id> {
    let mut stack = vec![top.clone()];
    let mut seen = FxHashSet::default();
    while let Some(o) = stack.pop() {
        if let Obj::Ref(i) = &o
            && !seen.insert(*i)
        {
            continue;
        }
        let n = doc.res(&o);
        let Some(d) = n.as_dict() else { continue };
        if let Some(a) = doc.key(d, leaf).as_arr() {
            for p in a.chunks_exact(2) {
                f(&doc.res(&p[0]), &p[1]);
            }
        }
        if let Some(k) = doc.key(d, "Kids").as_arr() {
            stack.extend(k.iter().rev().cloned());
        }
        seen.extend(d.id(leaf));
        seen.extend(d.id("Kids"));
    }
    seen
}

/// All places that have a name. There can be tens of thousands, so the document remembers them.
pub fn named_dests(doc: &Doc) -> Arc<FxHashMap<Vec<u8>, Obj>> {
    doc.named().all.clone()
}
/// Places that have a name, and the objects that say so.
pub(crate) struct Named {
    pub from: FxHashSet<Id>,
    all: Arc<FxHashMap<Vec<u8>, Obj>>,
}
pub(crate) fn read_names(doc: &Doc) -> Named {
    let mut m = FxHashMap::default();
    let cat = doc.catalog_dict();
    let mut from: FxHashSet<Id> = [Some(doc.root()), cat.id("Dests"), cat.id("Names")].into_iter().flatten().collect();
    if let Some(d) = doc.key(&cat, "Dests").as_dict() {
        for (k, v) in d.iter() {
            m.insert(k.as_bytes().to_vec(), v.clone());
        }
    }
    let names = doc.dict_of(&cat, "Names");
    if let Some(t) = names.get("Dests") {
        from.extend(walk_tree(doc, t, "Names", &mut |k, v| {
            if let Some(k) = k.as_str() {
                m.insert(k.to_vec(), v.clone());
            }
        }));
    }
    Named { from, all: Arc::new(m) }
}

pub fn read_dest(doc: &Doc, o: &Obj, names: &FxHashMap<Vec<u8>, Obj>) -> Option<Dest> {
    let mut o = doc.res(o).clone();
    for _ in 0..4 {
        o = match &o {
            Obj::Str(s) => doc.res(names.get(s)?).clone(),
            Obj::Name(n) => doc.res(names.get(n.as_bytes())?).clone(),
            Obj::Dict(d) => doc.key(d, "D").clone(),
            _ => break,
        };
    }
    let a = o.as_arr()?;
    let page = match a.first()? {
        Obj::Ref(i) => *i,
        // Some writers give the number of the page instead.
        o => *doc.page_ids().get(o.as_i64()? as usize)?,
    };
    let n = |i: usize| a.get(i).and_then(|v| doc.res(v).as_f64());
    let view = match a.get(1).and_then(Obj::as_name).map(Name::as_bytes) {
        Some(b"XYZ") => View::At(n(2), n(3), n(4).filter(|z| *z > 0.)),
        Some(b"FitH" | b"FitBH") => View::FitWidth(n(2)),
        Some(b"FitV" | b"FitBV") => View::FitHeight(n(2)),
        Some(b"FitR") => match (n(2), n(3), n(4), n(5)) {
            (Some(a), Some(b), Some(c), Some(d)) => View::Box(kurbo::Rect::new(a, b, c, d).abs()),
            _ => View::Fit,
        },
        _ => View::Fit,
    };
    Some(Dest { page, view })
}

pub fn read_action(doc: &Doc, a: &Dict, names: &FxHashMap<Vec<u8>, Obj>) -> Option<Target> {
    let file = |k: &str| -> Option<String> {
        let f = doc.key(a, k);
        match &*f {
            Obj::Dict(d) => doc.text(d, "UF").or_else(|| doc.text(d, "F")),
            o => o.text(),
        }
    };
    Some(match doc.name_of(a, "S")?.as_str() {
        "GoTo" => Target::Page(read_dest(doc, a.get("D")?, names)?),
        "URI" => {
            let u = doc.key(a, "URI");
            Target::Web(String::from_utf8_lossy(u.as_str()?).trim().to_string())
        }
        "GoToR" | "Launch" => {
            let page = doc
                .key(a, "D")
                .as_arr()
                .and_then(|d| d.first().and_then(Obj::as_i64))
                .map(|p| p as usize);
            Target::File(file("F")?, page)
        }
        "Named" => Target::Named(doc.name_of(a, "N")?),
        "JavaScript" => {
            let j = doc.key(a, "JS");
            let t = match &*j {
                Obj::Stream(s) => decode_text(&doc.stream_data(s)?),
                o => o.text()?,
            };
            Target::Script(t)
        }
        "ResetForm" => Target::Reset(a.clone()),
        "SubmitForm" => Target::Submit(a.clone()),
        "Hide" => Target::Hide(a.clone()),
        "SetOCGState" => Target::Layers(a.clone()),
        _ => return None,
    })
}

/// Where a link, bookmark or button leads (`Dest` or `A`).
pub fn target_of(doc: &Doc, d: &Dict, names: &FxHashMap<Vec<u8>, Obj>) -> Option<Target> {
    if let Some(t) = d.get("Dest").and_then(|o| read_dest(doc, o, names)) {
        return Some(Target::Page(t));
    }
    read_action(doc, doc.key(d, "A").as_dict()?, names)
}

pub fn action(t: &Target) -> Obj {
    let d = match t {
        Target::Page(d) => dict! {"S" => name("GoTo"), "D" => d.to_obj()},
        Target::Web(u) => dict! {"S" => name("URI"), "URI" => u.as_bytes().to_vec()},
        Target::File(f, p) => {
            let mut d = dict! {
                "S" => name(if f.to_lowercase().ends_with(".pdf") { "GoToR" } else { "Launch" }),
                "F" => dict! {"Type" => name("Filespec"), "F" => text(f), "UF" => text(f)},
            };
            if d.is("S", "GoToR") {
                d.set("D", vec![Obj::from(p.unwrap_or(0)), name("Fit")]);
            }
            d
        }
        Target::Named(n) => dict! {"S" => name("Named"), "N" => name(n)},
        Target::Script(s) => dict! {"S" => name("JavaScript"), "JS" => text(s)},
        Target::Reset(d) | Target::Submit(d) | Target::Hide(d) | Target::Layers(d) => d.clone(),
    };
    Obj::Dict(d.with("Type", name("Action")))
}

/// How many there are, with those inside others.
pub fn count(v: &[Outline]) -> usize {
    v.iter().map(|o| 1 + count(&o.kids)).sum()
}

/// Read the bookmarks.
pub fn read(doc: &Doc) -> Vec<Outline> {
    let cat = doc.catalog_dict();
    let top = doc.dict_of(&cat, "Outlines");
    let Some(first) = top.id("First") else { return vec![] };
    let names = named_dests(doc);
    let mut seen = FxHashSet::default();
    level(doc, first, &names, &mut seen, 0)
}

fn level(
    doc: &Doc,
    first: Id,
    names: &FxHashMap<Vec<u8>, Obj>,
    seen: &mut FxHashSet<Id>,
    depth: u32,
) -> Vec<Outline> {
    let mut out = vec![];
    let mut at = Some(first);
    while let Some(id) = at.filter(|i| seen.insert(*i)) {
        let o = doc.get(id);
        let Some(d) = o.as_dict() else { break };
        let flags = doc.int(d, "F").unwrap_or(0);
        let c = doc.floats(&doc.key(d, "C"));
        out.push(Outline {
            title: doc.text(d, "Title").unwrap_or_default().trim().replace(['\r', '\n'], " "),
            target: target_of(doc, d, names),
            kids: match d.id("First") {
                Some(f) if depth < 60 => level(doc, f, names, seen, depth + 1),
                _ => vec![],
            },
            open: doc.int(d, "Count").unwrap_or(0) > 0,
            italic: flags & 1 != 0,
            bold: flags & 2 != 0,
            color: (c.len() == 3 && c.iter().any(|v| *v > 0.)).then(|| [c[0] as f32, c[1] as f32, c[2] as f32]),
            id: Some(id),
        });
        at = d.id("Next");
    }
    out
}

/// Write the bookmarks, replacing those there were.
pub fn write(doc: &mut Doc, v: &[Outline]) {
    let root = doc.root();
    if v.is_empty() {
        doc.edit(root, |d| {
            d.remove("Outlines");
        });
        return;
    }
    let top = doc.reserve();
    let (first, last, open) = put(doc, v, top);
    doc.set(top, dict! {"Type" => name("Outlines"), "First" => first, "Last" => last, "Count" => open});
    doc.edit(root, |d| {
        d.set("Outlines", top);
    });
}

fn put(doc: &mut Doc, v: &[Outline], parent: Id) -> (Id, Id, i64) {
    let ids: Vec<Id> = v.iter().map(|o| o.id.unwrap_or_else(|| doc.reserve())).collect();
    let mut shown = v.len() as i64;
    for (i, o) in v.iter().enumerate() {
        // Keep whatever else the bookmark held.
        let mut d = o.id.map(|i| doc.get(i).as_dict().cloned().unwrap_or_default()).unwrap_or_default();
        for k in ["First", "Last", "Count", "Prev", "Next", "Dest", "A", "F", "C", "SE"] {
            d.remove(k);
        }
        d.set("Title", text(&o.title));
        d.set("Parent", parent);
        if i > 0 {
            d.set("Prev", ids[i - 1]);
        }
        if i + 1 < ids.len() {
            d.set("Next", ids[i + 1]);
        }
        match &o.target {
            Some(Target::Page(t)) => {
                d.set("Dest", t.to_obj());
            }
            Some(t) => {
                d.set("A", action(t));
            }
            None => {}
        }
        let f = o.italic as i64 | (o.bold as i64) << 1;
        if f != 0 {
            d.set("F", f);
        }
        if let Some(c) = o.color {
            d.set("C", nums(&c.map(|c| c as f64)));
        }
        if !o.kids.is_empty() {
            let (a, b, n) = put(doc, &o.kids, ids[i]);
            d.set("First", a);
            d.set("Last", b);
            d.set("Count", if o.open { n } else { -n });
            if o.open {
                shown += n;
            }
        }
        doc.set(ids[i], d);
    }
    (ids[0], ids[ids.len() - 1], shown)
}

/// The bookmarks that lead to these pages, now under the pages' new numbers.
pub fn keep_pages(v: &[Outline], new: &FxHashMap<Id, Id>) -> Vec<Outline> {
    v.iter()
        .filter_map(|o| {
            let kids = keep_pages(&o.kids, new);
            let target = match &o.target {
                Some(Target::Page(d)) => {
                    new.get(&d.page).map(|p| Target::Page(Dest { page: *p, view: d.view.clone() }))
                }
                t => t.clone(),
            };
            let web = matches!(&o.target, Some(t) if !matches!(t, Target::Page(_)));
            (!kids.is_empty() || (target.is_some() && !web)).then(|| Outline { kids, target, id: None, ..o.clone() })
        })
        .collect()
}

/// Find a bookmark by its path of positions.
pub fn at_mut<'a>(v: &'a mut Vec<Outline>, path: &[usize]) -> Option<&'a mut Outline> {
    let (first, rest) = path.split_first()?;
    let o = v.get_mut(*first)?;
    if rest.is_empty() { Some(o) } else { at_mut(&mut o.kids, rest) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Named places are read once, but every change of them counts, and an earlier copy keeps its own.
    #[test]
    fn names_follow_changes() {
        let mut d = Doc::blank();
        let a = d.insert_blank(0, 300., 300.);
        let b = d.insert_blank(1, 300., 300.);
        let early = d.clone();
        let leaf = d.add(dict! {"Limits" => vec![text("one"), text("one")], "Names" => vec![text("one"), vec![Obj::Ref(a), name("Fit")].into()]});
        let tree = d.add(dict! {"Kids" => vec![Obj::Ref(leaf)]});
        let root = d.root();
        d.edit(root, |c| {
            c.set("Names", dict! {"Dests" => tree});
        });
        let page = |d: &Doc| read_dest(d, &text("one"), &named_dests(d)).map(|x| x.page);
        assert_eq!((page(&d), page(&early)), (Some(a), None));
        let was = d.clone();
        // Something else changes: what was read stays.
        d.edit(a, |p| {
            p.set("Tabs", name("S"));
        });
        assert!(Arc::ptr_eq(&named_dests(&d), &named_dests(&was)));
        d.set(leaf, dict! {"Names" => vec![text("one"), vec![Obj::Ref(b), name("Fit")].into()]});
        assert_eq!((page(&d), page(&was)), (Some(b), Some(a)));
        d.edit(root, |c| c.remove("Names"));
        assert_eq!((page(&d), page(&was)), (None, Some(a)));
    }
}
