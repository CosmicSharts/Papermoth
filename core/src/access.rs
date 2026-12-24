//! Can everyone read this document, also with a screen reader? What to look at, and what can be put right at once.

use crate::content::ItemKind;
use crate::doc::Doc;
use crate::forms::FieldKind;
use crate::obj::*;
use crate::render::Painter;
use rustc_hash::FxHashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum How {
    Good,
    Bad,
    /// A person has to look.
    Look,
    /// Nothing of this kind is in the document.
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fix {
    Title,
    Language,
    Hints,
    Order,
    Ocr,
    Bookmarks,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub how: How,
    pub title: &'static str,
    pub text: String,
    /// Pages to look at, counted from 0.
    pub pages: Vec<usize>,
    pub fix: Option<Fix>,
}

fn many(n: usize, one: &str, more: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {more}") }
}

/// The kinds of the elements of the structure, with the figures that have no description.
struct Tags {
    kinds: FxHashSet<String>,
    figures: usize,
    silent: Vec<Id>,
    heads: Vec<u8>,
}

fn tags(doc: &Doc) -> Option<Tags> {
    let root = doc.dict_of(&doc.catalog_dict(), "StructTreeRoot");
    let first = root.get("K")?.clone();
    let roles = doc.dict_of(&root, "RoleMap");
    let mut t = Tags { kinds: FxHashSet::default(), figures: 0, silent: vec![], heads: vec![] };
    let mut seen: FxHashSet<Id> = FxHashSet::default();
    let mut todo: Vec<(Obj, Option<Id>)> = vec![(first, None)];
    while let Some((o, page)) = todo.pop() {
        if seen.len() > 400_000 || matches!(&o, Obj::Ref(i) if !seen.insert(*i)) {
            continue;
        }
        let v = doc.res(&o);
        match &*v {
            Obj::Arr(a) => a.iter().rev().for_each(|k| todo.push((k.clone(), page))),
            Obj::Dict(d) => {
                let Some(s) = doc.name_of(d, "S") else { continue };
                let mut s = s;
                for _ in 0..6 {
                    match doc.name_of(&roles, &s) {
                        Some(r) if r != s => s = r,
                        _ => break,
                    }
                }
                let page = d.id("Pg").or(page);
                if s == "Figure" || s == "Formula" {
                    t.figures += 1;
                    if doc.text(d, "Alt").is_none_or(|a| a.trim().is_empty()) && !d.has("ActualText") {
                        t.silent.extend(page);
                    }
                }
                if let Some(n) = s.strip_prefix('H').and_then(|n| n.parse::<u8>().ok()) {
                    t.heads.push(n);
                }
                t.kinds.insert(s);
                if let Some(k) = d.get("K") {
                    todo.push((k.clone(), page));
                }
            }
            _ => {}
        }
    }
    Some(t)
}

pub fn check(doc: &Doc, painter: &mut Painter, step: &mut dyn FnMut(usize) -> bool) -> Vec<Check> {
    let mut out = vec![];
    let ids = doc.page_ids();
    let cat = doc.catalog_dict();
    let mut add = |how, title, text: String, pages: Vec<usize>, fix| out.push(Check { how, title, text, pages, fix });
    let places: rustc_hash::FxHashMap<Id, usize> = ids.iter().enumerate().map(|(i, p)| (*p, i)).collect();

    // Pages that are only pictures.
    let (mut scans, mut pictures) = (vec![], 0);
    for (i, p) in ids.iter().enumerate() {
        if !step(i) {
            break;
        }
        let s = painter.scene(doc, *p, true, &Default::default());
        let (w, h) = doc.page_size(*p);
        let pics: Vec<f64> = s.items.iter().filter(|i| matches!(i.kind, ItemKind::Image { .. })).map(|i| i.bbox.width() * i.bbox.height()).collect();
        pictures += pics.len();
        if s.glyphs.len() < 12 && pics.iter().sum::<f64>() > w * h * 0.4 {
            scans.push(i);
        }
    }
    if scans.is_empty() {
        add(How::Good, "Words can be read", "All pages have real text.".into(), vec![], None);
    } else {
        add(How::Bad, "Words can be read", format!("{} only a picture of a page, so nothing can be read out. Recognize Text makes the words readable.", if scans.len() == 1 { "1 page is".into() } else { format!("{} pages are", scans.len()) }), scans, Some(Fix::Ocr));
    }

    let i = doc.info();
    let shown = doc.key(&doc.dict_of(&cat, "ViewerPreferences"), "DisplayDocTitle").as_bool() == Some(true);
    if i.title.trim().is_empty() {
        add(How::Bad, "The document has a title", "It has none, so a screen reader says the file name instead.".into(), vec![], Some(Fix::Title));
    } else if !shown {
        add(How::Bad, "The document has a title", format!("The title is “{}”, but the file does not ask for it to be shown.", i.title), vec![], Some(Fix::Title));
    } else {
        add(How::Good, "The document has a title", i.title.clone(), vec![], None);
    }

    match doc.text(&cat, "Lang").filter(|l| !l.trim().is_empty()) {
        Some(l) => add(How::Good, "The language is known", l, vec![], None),
        None => add(How::Bad, "The language is known", "Without it a screen reader may use the wrong voice.".into(), vec![], Some(Fix::Language)),
    }

    let tagged = doc.key(&doc.dict_of(&cat, "MarkInfo"), "Marked").as_bool() == Some(true);
    let tree = tags(doc);
    match &tree {
        Some(t) if tagged && !t.kinds.is_empty() => {
            add(How::Good, "Headings, lists and tables are marked", format!("The structure uses {}.", many(t.kinds.len(), "kind of element", "kinds of elements")), vec![], None);
            let jump = t.heads.windows(2).any(|w| w[1] > w[0] + 1) || t.heads.first().is_some_and(|h| *h > 1);
            if t.heads.is_empty() {
                add(How::None, "Headings are in order", "No headings are marked.".into(), vec![], None);
            } else if jump {
                add(How::Look, "Headings are in order", "Some levels are skipped, for example from the first to the third.".into(), vec![], None);
            } else {
                add(How::Good, "Headings are in order", many(t.heads.len(), "heading", "headings"), vec![], None);
            }
            let mut p: Vec<usize> = t.silent.iter().filter_map(|i| places.get(i).copied()).collect();
            p.sort_unstable();
            p.dedup();
            if t.figures == 0 {
                add(if pictures > 0 { How::Look } else { How::None }, "Pictures are described", if pictures > 0 { "Pictures are not marked as such, so nobody hears that they are there.".into() } else { "There are no pictures.".into() }, vec![], None);
            } else if t.silent.is_empty() {
                add(How::Good, "Pictures are described", many(t.figures, "picture", "pictures"), vec![], None);
            } else {
                add(How::Bad, "Pictures are described", format!("{} without a description.", many(t.silent.len(), "picture is", "pictures are")), p, None);
            }
            if t.kinds.contains("Table") {
                let ok = t.kinds.contains("TH");
                add(if ok { How::Good } else { How::Bad }, "Tables have headings", if ok { "Heading cells are marked.".into() } else { "No heading cells are marked in the tables.".into() }, vec![], None);
            }
        }
        _ => {
            add(How::Bad, "Headings, lists and tables are marked", "The document has no structure for screen readers. The best cure is to make the PDF again from the original with “tagged PDF” switched on.".into(), vec![], None);
            if pictures > 0 {
                add(How::Look, "Pictures are described", format!("{} without a description.", many(pictures, "picture is", "pictures are")), vec![], None);
            }
        }
    }

    let form = doc.form();
    let ask: Vec<_> = form.fields.iter().filter(|f| f.widgets.iter().any(|w| !w.hidden)).collect();
    if ask.is_empty() {
        add(How::None, "Form fields have hints", "There are no fields to fill in.".into(), vec![], None);
    } else {
        let bad: Vec<_> = ask.iter().filter(|f| f.tip.trim().is_empty() && !(f.kind == FieldKind::Button)).collect();
        let mut p: Vec<usize> = bad.iter().flat_map(|f| &f.widgets).filter_map(|w| places.get(&w.page).copied()).collect();
        p.sort_unstable();
        p.dedup();
        if bad.is_empty() {
            add(How::Good, "Form fields have hints", many(ask.len(), "field", "fields"), vec![], None);
        } else {
            add(How::Bad, "Form fields have hints", format!("{} no hint to read out.", many(bad.len(), "field has", "fields have")), p, Some(Fix::Hints));
        }
    }

    let bad: Vec<usize> = ids.iter().enumerate().filter(|(_, p)| !doc.annot_ids(**p).is_empty() && !doc.page_dict(**p).is("Tabs", "S")).map(|x| x.0).collect();
    if ids.iter().all(|p| doc.annot_ids(*p).is_empty()) {
        add(How::None, "The Tab key follows the reading order", "There is nothing to tab through.".into(), vec![], None);
    } else if bad.is_empty() {
        add(How::Good, "The Tab key follows the reading order", String::new(), vec![], None);
    } else {
        add(How::Bad, "The Tab key follows the reading order", format!("{} not set to follow it.", many(bad.len(), "page is", "pages are")), bad, Some(Fix::Order));
    }

    if ids.len() > 20 {
        let n = crate::outline::read(doc).len();
        if n == 0 {
            add(How::Bad, "Long documents have bookmarks", format!("{} pages without a single bookmark.", ids.len()), vec![], Some(Fix::Bookmarks));
        } else {
            add(How::Good, "Long documents have bookmarks", String::new(), vec![], None);
        }
    }

    // Bit 10 lets screen readers in even when copying is not allowed.
    let e = doc.key(doc.trailer(), "Encrypt");
    if let Some(p) = e.as_dict().and_then(|d| doc.int(d, "P")) {
        let ok = p & (1 << 9) != 0 || p & (1 << 4) != 0;
        add(if ok { How::Good } else { How::Bad }, "The password lets screen readers in", if ok { String::new() } else { "The protection of this file keeps screen readers out.".into() }, vec![], None);
    }
    add(How::Look, "Colors have enough contrast", "Look whether pale words stand on a pale ground, and whether color alone says something.".into(), vec![], None);
    out
}

/// Bookmarks from the large words on the pages.
pub fn headings(doc: &Doc, painter: &mut Painter, step: &mut dyn FnMut(usize) -> bool) -> Vec<(usize, u8, String, f64)> {
    let taste = crate::layout::Taste { pictures: false, open_tables: false };
    let ids = doc.page_ids();
    let mut pages = vec![];
    for (i, p) in ids.iter().enumerate() {
        if !step(i) {
            return vec![];
        }
        pages.push(crate::layout::read_page(doc, painter, *p, &taste));
    }
    // The size most letters have is that of plain text.
    let mut sizes: rustc_hash::FxHashMap<i64, usize> = Default::default();
    let mut all = vec![];
    for (i, p) in pages.iter().enumerate() {
        for part in &p.parts {
            let crate::layout::What::Para(q) = &part.what else { continue };
            let t = q.text();
            let n = t.trim().chars().count();
            let Some(l) = q.spans.iter().max_by_key(|s| s.text.len()).map(|s| &s.look) else { continue };
            *sizes.entry((l.size * 2.).round() as i64).or_default() += n;
            if (2..=140).contains(&n) && q.mark.is_none() && t.chars().any(char::is_alphabetic) && !t.trim_end().ends_with(['.', ',', ';']) {
                all.push((i, (l.size * 2.).round() as i64, l.bold, t.split_whitespace().collect::<Vec<_>>().join(" "), part.rect.y0));
            }
        }
    }
    let Some(plain) = sizes.iter().max_by_key(|s| s.1).map(|s| *s.0) else { return vec![] };
    let mut big: Vec<i64> = all.iter().filter(|a| a.1 > plain + 1).map(|a| a.1).collect();
    big.sort_unstable_by(|a, b| b.cmp(a));
    big.dedup();
    // Words repeated at the same place on many pages are running titles.
    let mut same: rustc_hash::FxHashMap<&str, usize> = Default::default();
    all.iter().for_each(|a| *same.entry(a.3.as_str()).or_default() += 1);
    let much = (pages.len() / 3).max(3);
    let mut out: Vec<(usize, u8, String, f64)> = all
        .iter()
        .filter(|a| same[a.3.as_str()] < much)
        .filter_map(|a| {
            let k = big.iter().take(4).position(|b| *b == a.1)?;
            Some((a.0, k as u8, a.3.clone(), a.4))
        })
        .collect();
    // With no large words, bold lines standing alone do.
    if out.len() < 2 {
        out = all.iter().filter(|a| a.2 && a.1 >= plain && same[a.3.as_str()] < much).map(|a| (a.0, 0, a.3.clone(), a.4)).collect();
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct Values {
    pub title: String,
    pub lang: String,
}

/// Put right what can be put right without a person.
pub fn fix(doc: &mut Doc, what: Fix, v: &Values) {
    let root = doc.root();
    match what {
        Fix::Title => {
            let mut i = doc.info();
            if i.title.trim().is_empty() {
                i.title = v.title.clone();
                doc.set_info(&i);
            }
            let p = doc.dict_of(&doc.catalog_dict(), "ViewerPreferences").with("DisplayDocTitle", true);
            doc.edit(root, |d| {
                d.set("ViewerPreferences", p);
            });
        }
        Fix::Language => {
            doc.edit(root, |d| {
                d.set("Lang", text(&v.lang));
            });
        }
        Fix::Hints => {
            for f in &doc.form().fields {
                if f.tip.trim().is_empty() && f.kind != FieldKind::Button {
                    // `client.first_name` reads as `first name`.
                    let last = f.name.rsplit('.').next().unwrap_or(&f.name);
                    let t: String = last.trim_end_matches(|c: char| c == ']' || c == '[' || c.is_ascii_digit()).replace(['_', '-'], " ");
                    let mut o = String::new();
                    let mut was = ' ';
                    for c in t.chars() {
                        if c.is_uppercase() && was.is_lowercase() {
                            o.push(' ');
                        }
                        o.push(c);
                        was = c;
                    }
                    let o = o.trim().to_string();
                    let t = if o.is_empty() { f.name.clone() } else { o };
                    doc.edit(f.id, |d| {
                        d.set("TU", text(&t));
                    });
                }
            }
        }
        Fix::Order => {
            for p in doc.page_ids().to_vec() {
                if !doc.annot_ids(p).is_empty() {
                    doc.edit(p, |d| {
                        d.set("Tabs", name("S"));
                    });
                }
            }
        }
        Fix::Ocr | Fix::Bookmarks => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn found_and_put_right() {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 300., 400.);
        d.add_field(p, kurbo::Rect::new(20., 20., 120., 40.), FieldKind::Text, "client.firstName_2", &Default::default());
        let mut painter = Painter::new();
        let find = |d: &Doc, painter: &mut Painter, t: &str| check(d, painter, &mut |_| true).into_iter().find(|c| c.title == t).unwrap();
        for (t, f) in [("The document has a title", Fix::Title), ("The language is known", Fix::Language), ("Form fields have hints", Fix::Hints), ("The Tab key follows the reading order", Fix::Order)] {
            let c = find(&d, &mut painter, t);
            assert_eq!((c.how, c.fix), (How::Bad, Some(f)), "{t}");
            fix(&mut d, f, &Values { title: "A form".into(), lang: "en-GB".into() });
            assert_eq!(find(&d, &mut painter, t).how, How::Good, "{t}");
        }
        assert_eq!(d.form().fields[0].tip, "first Name");
        assert_eq!(d.info().title, "A form");
    }
}
