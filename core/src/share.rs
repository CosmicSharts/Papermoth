//! Comments as files of their own, to send to others and take in again, and as a list to print.

use crate::annots::{Annot, Kind};
use crate::doc::Doc;
use crate::draw::{End, Pen, Rgb};
use crate::fonts::{Align, Font, Laid};
use crate::obj::*;
use crate::render::Painter;
use crate::text::{MADE, PageText};
use crate::write::{Importer, write_obj};
use kurbo::{Affine, Point, Rect};
use rustc_hash::{FxHashMap, FxHashSet};
use std::fmt::Write as _;

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o += "&amp;",
            '<' => o += "&lt;",
            '>' => o += "&gt;",
            '"' => o += "&quot;",
            '\n' => o += "&#xA;",
            c if (c as u32) < 32 => {}
            c => o.push(c),
        }
    }
    o
}

// ---- FDF: everything, as it is in the document -------------------------------------------

/// The comments chosen by `which` (and what hangs on them) as an FDF file.
pub fn to_fdf(doc: &Doc, file: &str, which: &dyn Fn(&Annot) -> bool) -> Vec<u8> {
    let pages = doc.page_ids();
    let skip: FxHashSet<Id> = pages.iter().copied().chain([doc.root()]).collect();
    let mut map: FxHashMap<Id, Id> = FxHashMap::default();
    let mut next = 2u32;
    let mut todo: Vec<(Id, Option<usize>)> = vec![];
    let mut list: Vec<Obj> = vec![];
    for (n, p) in pages.iter().enumerate() {
        for a in doc.annots(*p).iter().filter(|a| a.kind.is_comment() && which(a)) {
            let id = Id::new(next);
            next += 1;
            map.insert(a.id, id);
            todo.push((a.id, Some(n)));
            list.push(Obj::Ref(id));
            // The window of a comment is an annotation too.
            if let Some(w) = doc.get(a.id).as_dict().and_then(|d| d.id("Popup")).filter(|w| doc.exists(*w)) {
                let id = Id::new(next);
                next += 1;
                map.insert(w, id);
                todo.push((w, Some(n)));
                list.push(Obj::Ref(id));
            }
        }
    }
    let mut out = b"%FDF-1.2\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut i = 0;
    while i < todo.len() {
        let (id, page) = todo[i];
        i += 1;
        let mut o = (*doc.get(id)).clone();
        if let Obj::Dict(d) = &mut o
            && let Some(n) = page
        {
            d.remove("P");
            d.remove("StructParent");
            d.remove("OC");
            d.set("Page", n as i64);
        }
        let o = o.map_refs(&mut |r| {
            if let Some(n) = map.get(&r) {
                return Obj::Ref(*n);
            }
            // A reply whose comment is not in the file stands alone.
            let other = doc.get(r).as_dict().is_some_and(|d| d.is("Type", "Annot") || d.has("Rect") && d.has("Subtype"));
            if skip.contains(&r) || !doc.exists(r) || other {
                return Obj::Null;
            }
            let n = Id::new(next);
            next += 1;
            map.insert(r, n);
            todo.push((r, None));
            Obj::Ref(n)
        });
        let _ = std::io::Write::write_fmt(&mut out, format_args!("{} 0 obj\n", map[&id].num));
        write_obj(&mut out, &o, None);
        out.extend(b"\nendobj\n");
    }
    out.extend(b"1 0 obj\n");
    let mut fdf = dict! {"Annots" => list, "F" => text(file)};
    if let Some(id) = doc.file_id() {
        fdf.set("ID", vec![Obj::Str(id.0.clone()), Obj::Str(id.1.clone())]);
    }
    write_obj(&mut out, &Obj::Dict(dict! {"FDF" => fdf, "Type" => name("Catalog")}), None);
    out.extend(b"\nendobj\ntrailer\n<</Root 1 0 R>>\n%%EOF\n");
    out
}

/// Every object of an FDF file, by number.
fn objects(data: &[u8]) -> FxHashMap<u32, Obj> {
    use hayro_syntax::object::{FromBytes, Object, Stream as HStream};
    let file: hayro_syntax::PdfData = data.to_vec().into();
    let d = file.as_ref();
    let mut out = FxHashMap::default();
    let mut at = 0;
    while let Some(i) = d[at..].windows(4).position(|w| w == b" obj").map(|i| i + at) {
        at = i + 4;
        let head: String = d[i.saturating_sub(20)..i].iter().map(|b| *b as char).collect();
        let num = head.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).rev().nth(1).and_then(|n| n.parse().ok());
        let mut a = at;
        while d.get(a).is_some_and(u8::is_ascii_whitespace) {
            a += 1;
        }
        let Some(n) = num else { continue };
        let end = d[a..].windows(6).position(|w| w == b"endobj").map_or(d.len(), |e| a + e);
        let stream = d[a..end.min(a + 4000)].windows(6).any(|w| w == b"stream");
        if stream && let Some(s) = HStream::from_bytes(&d[a..]) {
            let o = Obj::from_h(&Object::Stream(s), &file);
            at = a + o.as_stream().map_or(0, |s| s.data.len());
            out.insert(n, o);
        } else if let Some(o) = Object::from_bytes(&d[a..]) {
            out.insert(n, Obj::from_h(&o, &file));
        }
    }
    out
}

/// What came of taking in comments.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Taken {
    pub added: usize,
    /// Newer than the same comment that was here.
    pub renewed: usize,
    /// Here already.
    pub known: usize,
    /// On pages this document does not have.
    pub lost: usize,
}

/// The names of all comments, to see which are here already.
fn known(doc: &Doc) -> FxHashMap<String, (Id, Id, Option<i64>)> {
    let mut out = FxHashMap::default();
    for p in doc.page_ids().iter() {
        for id in doc.annot_ids(*p) {
            let o = doc.get(id);
            if let Some(d) = o.as_dict()
                && let Some(n) = doc.text(d, "NM").filter(|n| !n.is_empty())
            {
                out.insert(n, (id, *p, doc.text(d, "M").and_then(|m| crate::read_date(&m))));
            }
        }
    }
    out
}

fn append(doc: &mut Doc, page: Id, id: Id) {
    doc.number_annots(page);
    let d = doc.page_dict(page);
    let mut v = doc.key(&d, "Annots").as_arr().unwrap_or(&[]).to_vec();
    v.push(Obj::Ref(id));
    doc.edit(page, |d| {
        d.set("Annots", v);
    });
}

/// Annotations given as dictionaries of another document, each with the page it goes to.
fn take(doc: &mut Doc, from: &Doc, list: &[(Id, usize)]) -> Taken {
    let pages = doc.page_ids();
    let have = known(doc);
    let mut im = Importer::new(from);
    im.skip.extend(from.page_ids().iter().copied());
    im.skip.insert(from.root());
    let mut t = Taken::default();
    let mut go = vec![];
    for (id, page) in list {
        let o = from.get(*id);
        let Some(d) = o.as_dict() else { continue };
        let window = d.is("Subtype", "Popup");
        let Some(p) = pages.get(*page) else {
            t.lost += !window as usize;
            continue;
        };
        let name = from.text(d, "NM").unwrap_or_default();
        if !window && let Some((old, on, when)) = have.get(&name) {
            let new = from.text(d, "M").and_then(|m| crate::read_date(&m));
            if new > *when {
                // Replies stay, for they point to the number, which is kept.
                im.map.insert(*id, *old);
                go.push((*id, *p, Some((*old, *on))));
            } else {
                im.map.insert(*id, *old);
                t.known += 1;
            }
            continue;
        }
        go.push((*id, *p, None));
    }
    for (id, p, old) in go {
        match old {
            Some((o, _)) => {
                let v = im.value(doc, &from.get(id));
                doc.set(o, v);
                doc.edit(o, |d| {
                    d.remove("Page");
                    d.set("P", p);
                });
                t.renewed += 1;
            }
            None => {
                let Obj::Ref(n) = im.value(doc, &Obj::Ref(id)) else { continue };
                let window = doc.get(n).as_dict().is_some_and(|d| d.is("Subtype", "Popup"));
                // A window comes along only with its comment.
                if window && doc.get(n).as_dict().and_then(|d| d.id("Parent")).is_none_or(|q| !doc.exists(q)) {
                    continue;
                }
                doc.edit(n, |d| {
                    d.remove("Page");
                    d.set("P", p);
                    if d.get("IRT").is_some_and(Obj::is_null) {
                        d.remove("IRT");
                        d.remove("RT");
                    }
                });
                append(doc, p, n);
                t.added += !window as usize;
            }
        }
    }
    t
}

fn from_fdf(doc: &mut Doc, data: &[u8]) -> Result<Taken, String> {
    let objs = objects(data);
    let mut tmp = Doc::blank();
    const UP: u32 = 1000;
    let lift = |o: &Obj| o.map_refs(&mut |i| Obj::Ref(Id::new(i.num + UP)));
    for (n, o) in &objs {
        tmp.set(Id::new(n + UP), lift(o));
    }
    let mut list = vec![];
    for o in objs.values() {
        let Some(f) = o.as_dict().and_then(|d| d.get("FDF")) else { continue };
        let f = tmp.res(&lift(f)).as_dict().cloned().unwrap_or_default();
        for a in tmp.key(&f, "Annots").as_arr().unwrap_or(&[]).to_vec() {
            let id = match a {
                Obj::Ref(i) => i,
                o => tmp.add(o),
            };
            let page = tmp.get(id).as_dict().and_then(|d| tmp.int(d, "Page")).unwrap_or(0);
            list.push((id, page.max(0) as usize));
        }
    }
    if list.is_empty() {
        return Err("There are no comments in this file.".into());
    }
    Ok(take(doc, &tmp, &list))
}

/// The comments of another copy of the document.
pub fn from_copy(doc: &mut Doc, copy: &Doc) -> Taken {
    let mut c = copy.clone();
    let mut list = vec![];
    for (n, p) in copy.page_ids().iter().enumerate() {
        c.number_annots(*p);
        for a in c.annots(*p) {
            if a.kind.is_comment() || a.kind == Kind::Popup {
                list.push((a.id, n));
            }
        }
    }
    take(doc, &c, &list)
}

/// Take in comments from an FDF, XFDF or PDF file.
pub fn take_in(doc: &mut Doc, data: &[u8]) -> Result<Taken, String> {
    let head = &data[..data.len().min(600)];
    let has = |w: &[u8]| head.windows(w.len()).any(|x| x == w);
    if has(b"%PDF") {
        let c = Doc::open(data.to_vec(), "").map_err(|_| "This PDF cannot be opened without its password.".to_string())?;
        let t = from_copy(doc, &c);
        return if t == Taken::default() { Err("There are no comments in this document.".into()) } else { Ok(t) };
    }
    if has(b"%FDF") {
        return from_fdf(doc, data);
    }
    from_xfdf(doc, &String::from_utf8_lossy(data))
}

// ---- XFDF: the same in a form other programs read more easily ----------------------------

fn xname(k: Kind) -> Option<&'static str> {
    Some(match k {
        Kind::Note => "text",
        Kind::Text => "freetext",
        Kind::Line => "line",
        Kind::Square => "square",
        Kind::Circle => "circle",
        Kind::Polygon => "polygon",
        Kind::PolyLine => "polyline",
        Kind::Highlight => "highlight",
        Kind::Underline => "underline",
        Kind::Squiggly => "squiggly",
        Kind::StrikeOut => "strikeout",
        Kind::Caret => "caret",
        Kind::Stamp => "stamp",
        Kind::Ink => "ink",
        _ => return None,
    })
}
fn hex(c: Rgb) -> String {
    let b = c.map(|v| (v.clamp(0., 1.) * 255.).round() as u8);
    format!("#{:02X}{:02X}{:02X}", b[0], b[1], b[2])
}
fn unhex(s: &str) -> Option<Rgb> {
    let n = u32::from_str_radix(s.trim().strip_prefix('#')?, 16).ok()?;
    Some([(n >> 16 & 255) as f32 / 255., (n >> 8 & 255) as f32 / 255., (n & 255) as f32 / 255.])
}
fn list(p: impl IntoIterator<Item = f64>) -> String {
    p.into_iter().map(|v| format!("{}", (v * 1000.).round() / 1000.)).collect::<Vec<_>>().join(",")
}
fn dots(p: &[Point], between: &str) -> String {
    p.iter().map(|p| list([p.x, p.y])).collect::<Vec<_>>().join(between)
}

pub fn to_xfdf(doc: &Doc, file: &str, which: &dyn Fn(&Annot) -> bool) -> String {
    let mut o = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\">\n<annots>\n");
    let nm = |id: Id| doc.get(id).as_dict().and_then(|d| doc.text(d, "NM")).unwrap_or_else(|| format!("papermoth-{}", id.num));
    for (n, p) in doc.page_ids().iter().enumerate() {
        for a in doc.annots(*p).iter().filter(|a| a.kind.is_comment() && which(a)) {
            let Some(tag) = xname(a.kind) else { continue };
            let _ = write!(o, "<{tag} page=\"{n}\" rect=\"{}\" name=\"{}\" flags=\"{}\"", list([a.rect.x0, a.rect.y0, a.rect.x1, a.rect.y1]), esc(&nm(a.id)), flags(a.flags));
            let mut at = |k: &str, v: String| {
                if !v.is_empty() {
                    let _ = write!(o, " {k}=\"{}\"", esc(&v));
                }
            };
            at("title", a.author.clone());
            at("subject", a.subject.clone());
            at("date", a.modified.map(crate::pdf_date).unwrap_or_default());
            at("creationdate", a.created.map(crate::pdf_date).unwrap_or_default());
            at("color", a.color.map(hex).unwrap_or_default());
            at("interior-color", a.fill.map(hex).unwrap_or_default());
            if a.opacity < 1. {
                at("opacity", format!("{}", a.opacity));
            }
            if let Some(r) = a.reply_to {
                at("inreplyto", nm(r));
                if a.grouped {
                    at("replyType", "group".into());
                }
            }
            if let Some(s) = &a.state {
                at("state", s.clone());
                at("statemodel", if matches!(s.as_str(), "Marked" | "Unmarked") { "Marked" } else { "Review" }.into());
            }
            if matches!(a.kind, Kind::Note | Kind::Stamp) {
                at("icon", a.icon.clone());
            }
            at("IT", a.intent.clone());
            if !matches!(a.kind, Kind::Note | Kind::Stamp) && !a.kind.on_text() {
                at("width", format!("{}", a.width));
                if !a.dash.is_empty() {
                    at("style", "dash".into());
                    at("dashes", list(a.dash.iter().copied()));
                }
                if a.cloud > 0. {
                    at("style", "cloudy".into());
                    at("intensity", format!("{}", a.cloud));
                }
            }
            if a.turn != 0. {
                at("rotation", format!("{}", a.turn));
            }
            if a.kind.on_text() {
                at("coords", list(a.quads.iter().flat_map(|q| [q[3], q[2], q[0], q[1]]).flat_map(|p| [p.x, p.y])));
            }
            if a.kind == Kind::Line && a.points.len() == 2 {
                at("start", list([a.points[0].x, a.points[0].y]));
                at("end", list([a.points[1].x, a.points[1].y]));
            }
            if matches!(a.kind, Kind::Line | Kind::PolyLine) {
                at("head", a.ends.0.key().into());
                at("tail", a.ends.1.key().into());
            }
            if a.kind == Kind::Text {
                at("justification", match a.look.align {
                    Align::Center => "centered",
                    Align::Right => "right",
                    _ => "left",
                }.into());
                at("callout", list(a.callout.iter().flat_map(|p| [p.x, p.y])));
                if let Some(b) = a.text_box {
                    at("fringe", list([b.x0 - a.rect.x0, b.y0 - a.rect.y0, a.rect.x1 - b.x1, a.rect.y1 - b.y1]));
                }
            }
            o.push('>');
            if !a.contents.is_empty() {
                let _ = write!(o, "<contents>{}</contents>", esc(&a.contents));
            }
            if matches!(a.kind, Kind::Polygon | Kind::PolyLine) {
                let _ = write!(o, "<vertices>{}</vertices>", dots(&a.points, ";"));
            }
            if a.kind == Kind::Ink {
                o += "<inklist>";
                a.ink.iter().for_each(|g| {
                    let _ = write!(o, "<gesture>{}</gesture>", dots(g, ";"));
                });
                o += "</inklist>";
            }
            if a.kind == Kind::Text {
                let l = &a.look;
                let c = l.color;
                let _ = write!(
                    o,
                    "<defaultappearance>{} {} {} rg /{} {} Tf</defaultappearance><defaultstyle>font: {}{}{}pt {}; color:{}</defaultstyle>",
                    c[0], c[1], c[2], l.family.replace(' ', ""), l.size, if l.bold { "bold " } else { "" }, if l.italic { "italic " } else { "" }, l.size, esc(&l.family), hex(c)
                );
            }
            let _ = writeln!(o, "</{tag}>");
        }
    }
    let _ = write!(o, "</annots>\n<f href=\"{}\"/>\n</xfdf>\n", esc(file));
    o
}

const FLAGS: [&str; 10] = ["invisible", "hidden", "print", "nozoom", "norotate", "noview", "readonly", "locked", "togglenoview", "lockedcontents"];
fn flags(f: u32) -> String {
    FLAGS.iter().enumerate().filter(|(i, _)| f >> i & 1 == 1).map(|x| *x.1).collect::<Vec<_>>().join(",")
}

fn from_xfdf(doc: &mut Doc, s: &str) -> Result<Taken, String> {
    let bad = || "This file has no comments that can be read.".to_string();
    let x = roxmltree::Document::parse(s.trim_start_matches('\u{feff}')).map_err(|_| bad())?;
    let list = x.descendants().find(|n| n.tag_name().name() == "annots").ok_or_else(bad)?;
    let pages = doc.page_ids();
    let have = known(doc);
    let mut t = Taken::default();
    let mut names: FxHashMap<String, Id> = have.iter().map(|(k, v)| (k.clone(), v.0)).collect();
    let mut wait: Vec<(Id, Id, String, bool)> = vec![];
    for n in list.children().filter(|n| n.is_element()) {
        let kind = match n.tag_name().name().to_lowercase().as_str() {
            "text" => Kind::Note,
            "freetext" => Kind::Text,
            "line" => Kind::Line,
            "square" => Kind::Square,
            "circle" => Kind::Circle,
            "polygon" => Kind::Polygon,
            "polyline" => Kind::PolyLine,
            "highlight" => Kind::Highlight,
            "underline" => Kind::Underline,
            "squiggly" => Kind::Squiggly,
            "strikeout" => Kind::StrikeOut,
            "caret" => Kind::Caret,
            "stamp" => Kind::Stamp,
            "ink" => Kind::Ink,
            _ => continue,
        };
        let at = |k: &str| n.attributes().find(|a| a.name().eq_ignore_ascii_case(k)).map(|a| a.value().to_string());
        let num = |k: &str| at(k).and_then(|v| v.trim().parse::<f64>().ok());
        let nums = |s: &str| -> Vec<f64> { s.split([',', ';', ' ']).filter_map(|v| v.trim().parse().ok()).collect() };
        let dots = |s: &str| -> Vec<Point> { nums(s).chunks_exact(2).map(|c| Point::new(c[0], c[1])).collect() };
        let child = |k: &str| n.children().find(|c| c.tag_name().name().eq_ignore_ascii_case(k));
        let words = |c: roxmltree::Node| c.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect::<String>();
        let Some(page) = num("page").and_then(|p| pages.get(p as usize)).copied() else {
            t.lost += 1;
            continue;
        };
        let r = nums(&at("rect").unwrap_or_default());
        let mut a = Annot { page, kind, ..Annot::default() };
        if let [x0, y0, x1, y1] = r[..] {
            a.rect = Rect::new(x0, y0, x1, y1).abs();
        }
        a.author = at("title").unwrap_or_default();
        a.subject = at("subject").unwrap_or_default();
        a.modified = at("date").and_then(|d| crate::read_date(&d));
        a.created = at("creationdate").and_then(|d| crate::read_date(&d)).or(a.modified);
        a.color = at("color").and_then(|c| unhex(&c));
        a.fill = at("interior-color").and_then(|c| unhex(&c));
        a.opacity = num("opacity").unwrap_or(1.) as f32;
        a.width = num("width").unwrap_or(1.);
        a.icon = at("icon").unwrap_or_else(|| if kind == Kind::Note { "Comment".into() } else { String::new() });
        a.intent = at("IT").unwrap_or_default();
        a.turn = num("rotation").unwrap_or(0.);
        a.state = at("state").filter(|_| kind == Kind::Note);
        if at("style").is_some_and(|s| s == "dash") {
            a.dash = at("dashes").map(|d| nums(&d)).filter(|d| !d.is_empty()).unwrap_or_else(|| vec![3.]);
        }
        if at("style").is_some_and(|s| s == "cloudy") {
            a.cloud = num("intensity").unwrap_or(1.);
        }
        if let Some(f) = at("flags") {
            a.flags = FLAGS.iter().enumerate().filter(|(_, n)| f.split(',').any(|x| x.trim() == **n)).fold(0, |b, (i, _)| b | 1 << i);
            a.locked = a.flags & 128 != 0;
        }
        a.quads = dots(&at("coords").unwrap_or_default()).chunks_exact(4).map(|q| [q[2], q[3], q[1], q[0]]).collect();
        a.points = match kind {
            Kind::Line => [at("start"), at("end")].into_iter().flatten().flat_map(|s| dots(&s)).collect(),
            _ => child("vertices").map(|c| dots(&words(c))).unwrap_or_default(),
        };
        if let Some(l) = child("inklist") {
            a.ink = l.children().filter(|c| c.is_element()).map(|c| dots(&words(c))).collect();
        }
        a.ends = (End::from_name(&at("head").unwrap_or_default()), End::from_name(&at("tail").unwrap_or_default()));
        a.contents = child("contents").or_else(|| child("contents-richtext")).map(|c| words(c).trim_end().to_string()).unwrap_or_default();
        if kind == Kind::Text {
            if let Some(d) = child("defaultappearance") {
                let (_, s, c) = crate::annots::read_da(&words(d));
                a.look.size = if s > 0. { s } else { 12. };
                a.look.color = c;
            }
            if let Some(d) = child("defaultstyle") {
                crate::annots::read_style(&words(d), &mut a.look);
            }
            a.look.align = match at("justification").as_deref() {
                Some("centered") => Align::Center,
                Some("right") => Align::Right,
                _ => Align::Left,
            };
            a.callout = dots(&at("callout").unwrap_or_default());
            if let [x0, y0, x1, y1] = nums(&at("fringe").unwrap_or_default())[..] {
                a.text_box = Some(Rect::new(a.rect.x0 + x0, a.rect.y0 + y0, a.rect.x1 - x1, a.rect.y1 - y1));
            }
        }
        // A mark without its words, or a line without its ends, would not show at all.
        if a.kind.on_text() && a.quads.is_empty() || a.kind == Kind::Line && a.points.len() != 2 {
            continue;
        }
        let nm = at("name").unwrap_or_default();
        let id = match have.get(&nm).filter(|_| !nm.is_empty()) {
            Some((id, _, when)) if a.modified > *when => {
                a.id = *id;
                doc.set_annot(&a);
                t.renewed += 1;
                *id
            }
            Some(_) => {
                t.known += 1;
                continue;
            }
            None => {
                t.added += 1;
                doc.add_annot(page, &a)
            }
        };
        if !nm.is_empty() {
            doc.edit(id, |d| {
                d.set("NM", text(&nm));
            });
            names.insert(nm, id);
        }
        if let Some(r) = at("inreplyto") {
            wait.push((id, page, r, at("replyType").is_some_and(|r| r.eq_ignore_ascii_case("group"))));
        }
    }
    for (id, _, to, group) in wait {
        if let Some(r) = names.get(&to) {
            let r = *r;
            doc.edit(id, |d| {
                d.set("IRT", r);
                d.set("RT", name(if group { "Group" } else { "R" }));
            });
        }
    }
    if t == Taken::default() { Err(bad()) } else { Ok(t) }
}

// ---- A list of comments ------------------------------------------------------------------

/// The words a mark lies on.
pub fn marked_words(t: &PageText, a: &Annot) -> String {
    if !a.kind.on_text() || a.quads.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for l in &t.lines {
        for i in l.chars.clone() {
            let c = &t.chars[i];
            if c.ch == '\n' {
                continue;
            }
            let p = l.at((c.a + c.b) / 2., (l.lo + l.hi) / 2.);
            let hit = a.quads.iter().any(|q| {
                let b = q.iter().fold(Rect::from_points(q[0], q[0]), |r, p| r.union_pt(*p));
                b.contains(p)
            });
            if hit {
                out.push(c.ch);
            }
        }
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    let _ = MADE;
    out.trim().to_string()
}

/// One comment with all that belongs to it.
#[derive(Clone, Debug)]
pub struct Said {
    pub page: usize,
    pub note: Annot,
    pub words: String,
    pub replies: Vec<Annot>,
    pub state: Option<String>,
    pub ticked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Page,
    Author,
    Date,
    Kind,
}

/// All comments with their replies.
pub fn collect(doc: &Doc, painter: &mut Painter, sort: Sort, which: &dyn Fn(&Annot) -> bool) -> Vec<Said> {
    let mut out = vec![];
    for (n, p) in doc.page_ids().iter().enumerate() {
        let all = doc.annots(*p);
        let mut v: Vec<&Annot> = all.iter().filter(|a| a.kind.is_comment() && a.reply_to.is_none() && which(a)).collect();
        if v.is_empty() {
            continue;
        }
        let m = doc.page_matrix(*p);
        let at = |a: &Annot| m.transform_rect_bbox(a.rect);
        v.sort_by(|a, b| (at(a).y0 as i64 / 6).cmp(&(at(b).y0 as i64 / 6)).then(at(a).x0.total_cmp(&at(b).x0)));
        let text = v.iter().any(|a| a.kind.on_text()).then(|| painter.text(doc, *p, &Default::default()).0);
        for a in v {
            let mut replies: Vec<Annot> = all.iter().filter(|r| r.reply_to == Some(a.id) && r.state.is_none() && !r.grouped).cloned().collect();
            replies.sort_by_key(|r| r.created);
            out.push(Said {
                page: n,
                words: text.as_ref().map(|t| marked_words(t, a)).unwrap_or_default(),
                replies,
                state: Annot::last_state(a.id, &all, false).and_then(|s| s.state.clone()).filter(|s| s != "None"),
                ticked: Annot::last_state(a.id, &all, true).is_some_and(|s| s.state.as_deref() == Some("Marked")),
                note: a.clone(),
            });
        }
    }
    match sort {
        Sort::Page => {}
        Sort::Author => out.sort_by_key(|s| s.note.author.to_lowercase()),
        Sort::Date => out.sort_by_key(|s| s.note.modified),
        Sort::Kind => out.sort_by_key(|s| s.note.kind.title()),
    }
    out
}

pub fn to_csv(v: &[Said], date: &dyn Fn(Option<i64>) -> String) -> String {
    let q = |s: &str| if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
    let mut o = String::from("\u{feff}Page,Kind,Author,Date,Comment,Marked words,Status,Done,Replies\r\n");
    for s in v {
        let r = s.replies.iter().map(|r| format!("{}: {}", r.author, r.contents)).collect::<Vec<_>>().join("\n");
        let row = [
            (s.page + 1).to_string(),
            s.note.kind.title().into(),
            s.note.author.clone(),
            date(s.note.modified),
            s.note.contents.clone(),
            s.words.clone(),
            s.state.clone().unwrap_or_default(),
            if s.ticked { "Yes".into() } else { String::new() },
            r,
        ];
        o += &row.iter().map(|c| q(c)).collect::<Vec<_>>().join(",");
        o += "\r\n";
    }
    o
}

// ---- The list on paper -------------------------------------------------------------------

struct Sheet {
    pen: Pen,
    w: f64,
    h: f64,
}
/// Writes entries down one column after another, and on new pages.
struct Writer<'a> {
    out: &'a mut Doc,
    sheet: Sheet,
    x: f64,
    y: f64,
    wide: f64,
    bottom: f64,
    /// Where the next columns stand on this page.
    next: Vec<f64>,
    top: f64,
    title: String,
    count: usize,
}
const INK: Rgb = [0.13, 0.13, 0.13];
const WEAK: Rgb = [0.42, 0.42, 0.42];

impl Writer<'_> {
    fn end_page(&mut self) {
        let s = std::mem::replace(&mut self.sheet, Sheet { pen: Pen::new(), w: 0., h: 0. });
        if s.w == 0. {
            return;
        }
        self.count += 1;
        let mut pen = s.pen;
        let f = Font::SANS;
        pen.fill(WEAK);
        let n = self.count.to_string();
        let l = Laid::new(&n, &f, 8., f64::INFINITY, Align::Left, 1.2);
        pen.text(self.out, &l, &n, s.w - 36. - l.widest(), 22.);
        let t = self.title.clone();
        pen.say(self.out, &t, &f, 8., 36., 22.);
        let form = self.out.add(pen.form(Rect::new(0., 0., s.w, s.h)));
        let at = self.out.page_count();
        let p = self.out.insert_blank(at, s.w, s.h);
        self.out.stamp_page(p, form, Affine::IDENTITY, false, None);
    }
    /// A new sheet with these columns: left edges, and how wide each is.
    fn page(&mut self, w: f64, h: f64, cols: Vec<f64>, wide: f64) {
        self.end_page();
        self.sheet = Sheet { pen: Pen::new(), w, h };
        self.top = h - 40.;
        self.bottom = 40.;
        self.wide = wide;
        self.x = cols[0];
        self.next = cols[1..].to_vec();
        self.y = self.top;
    }
    fn room(&mut self, h: f64) {
        if self.y - h >= self.bottom {
            return;
        }
        if self.next.is_empty() {
            let (w, h) = (self.sheet.w, self.sheet.h);
            // Sheets that only go on with the list are used in full.
            let n = if w > h { 3 } else { 2 };
            let wide = (w - 72. - 18. * (n - 1) as f64) / n as f64;
            self.page(w, h, (0..n).map(|i| 36. + i as f64 * (wide + 18.)).collect(), wide);
        } else {
            self.x = self.next.remove(0);
            self.y = self.top;
        }
    }
    fn words(&mut self, t: &str, font: &Font, size: f64, color: Rgb, left: f64) {
        for part in t.split('\n') {
            let l = Laid::new(part, font, size, self.wide - left, Align::Left, 1.3);
            // Line by line, so that long comments go on in the next column.
            let mut from = 0;
            let rows = l.rows.len().max(1);
            while from < rows {
                self.room(size * 1.5);
                let fit = (((self.y - self.bottom) / l.lead).floor() as usize).clamp(1, rows - from);
                let piece: String = l.rows[from..(from + fit).min(l.rows.len())].iter().map(|r| part.get(r.text.clone()).unwrap_or("")).collect();
                let piece = piece.trim_end();
                let k = Laid::new(piece, font, size, self.wide - left, Align::Left, 1.3);
                self.sheet.pen.fill(color);
                let (x, y) = (self.x + left, self.y - size);
                self.sheet.pen.text(self.out, &k, piece, x, y);
                self.y -= l.lead * fit as f64;
                from += fit;
            }
        }
    }
    fn entry(&mut self, n: Option<usize>, s: &Said, date: &dyn Fn(Option<i64>) -> String) {
        let (f, b, i) = (Font::pick("Helvetica", false, false), Font::pick("Helvetica", true, false), Font::pick("Helvetica", false, true));
        self.room(44.);
        let left = if n.is_some() { 22. } else { 0. };
        if let Some(n) = n {
            badge(&mut self.sheet.pen, self.out, Point::new(self.x + 8., self.y - 6.), n, s.note.color);
        }
        let who = if s.note.author.is_empty() { "Unknown".to_string() } else { s.note.author.clone() };
        self.words(&who, &b, 9.5, INK, left);
        let mut line = format!("{}  ·  {}", s.note.kind.title(), date(s.note.modified));
        if n.is_none() {
            line = format!("Page {}  ·  {line}", s.page + 1);
        }
        if let Some(t) = &s.state {
            line += &format!("  ·  {t}");
        }
        if s.ticked {
            line += "  ·  Done";
        }
        self.words(&line, &f, 8., WEAK, left);
        self.y -= 2.;
        if !s.words.is_empty() {
            self.words(&format!("“{}”", s.words), &i, 9., WEAK, left);
        }
        if !s.note.contents.trim().is_empty() {
            self.words(s.note.contents.trim(), &f, 9.5, INK, left);
        }
        for r in &s.replies {
            self.y -= 3.;
            self.words(&format!("{}, {}", r.author, date(r.modified)), &b, 8., WEAK, left + 10.);
            self.words(r.contents.trim(), &f, 9.5, INK, left + 10.);
        }
        self.y -= 11.;
    }
}

fn badge(p: &mut Pen, doc: &mut Doc, at: Point, n: usize, c: Option<Rgb>) {
    let c = c.unwrap_or([0.35, 0.35, 0.35]);
    let n = n.to_string();
    let l = Laid::new(&n, &Font::pick("Helvetica", true, false), 8., f64::INFINITY, Align::Left, 1.);
    let w = l.widest().max(5.) + 7.;
    let r = Rect::new(at.x - w / 2., at.y - 6., at.x + w / 2., at.y + 6.);
    p.fill(c).line([0.2; 3]).width(0.6).rect(r).paint(true, true);
    let dark = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11 < 0.5;
    p.fill(if dark { [1.; 3] } else { [0.; 3] });
    p.text(doc, &l, &n, at.x - l.widest() / 2., at.y - 2.8);
}

/// The comments as a document to print or keep: beside pictures of the pages with a number for each, or as a list alone.
pub fn summary(doc: &Doc, painter: &mut Painter, v: &[Said], beside: bool, title: &str, date: &dyn Fn(Option<i64>) -> String, step: &mut dyn FnMut() -> bool) -> Option<Doc> {
    let mut out = Doc::blank();
    let mut w = Writer { out: &mut out, sheet: Sheet { pen: Pen::new(), w: 0., h: 0. }, x: 0., y: 0., wide: 0., bottom: 0., next: vec![], top: 0., title: title.into(), count: 0 };
    let _ = painter;
    let ids = doc.page_ids();
    let letter = ids.first().is_some_and(|p| (doc.page_size(*p).0 - 612.).abs() < 2.);
    let (a, b) = if letter { (612., 792.) } else { (595.28, 841.89) };
    if !beside {
        let wide = (a - 72. - 18.) / 2.;
        w.page(a, b, vec![36., 36. + wide + 18.], wide);
        let bold = Font::pick("Helvetica", true, false);
        w.words(&format!("Comments on {title}"), &bold, 13., INK, 0.);
        w.words(&format!("{} comments", v.len()), &Font::SANS, 9., WEAK, 0.);
        w.y -= 12.;
        for s in v {
            w.entry(None, s, date);
            if !step() {
                return None;
            }
        }
        w.end_page();
        return Some(out);
    }
    let mut pages: Vec<usize> = v.iter().map(|s| s.page).collect();
    pages.sort_unstable();
    pages.dedup();
    for n in pages {
        let id = ids[n];
        // The page with its marks drawn on.
        let mut flat = doc.clone();
        flat.flatten(id, &|a| !matches!(a.kind, Kind::Popup | Kind::Link));
        let form = w.out.import_page_form(&flat, id);
        let (pw, ph) = doc.page_size(id);
        let (sw, sh) = (b, a);
        let k = ((sw * 0.6 - 36.) / pw).min((sh - 80.) / ph);
        let (x, y) = (36., sh - 40. - ph * k);
        let col = x + pw * k + 22.;
        let wide = (sw - 36. - col).min(320.);
        let cols: Vec<f64> = (0..).map(|i| col + i as f64 * (wide + 18.)).take_while(|c| c + wide <= sw - 30.).collect();
        w.page(sw, sh, cols, wide);
        let fs = w.out.form_size(form);
        let r = Rect::new(x, y, x + pw * k, y + ph * k);
        let p = &mut w.sheet.pen;
        p.save().turn(Affine::new([pw * k / fs.0.max(1.), 0., 0., ph * k / fs.1.max(1.), x, y])).object(form).restore();
        p.line([0.6; 3]).width(0.7).rect(r).paint(false, true);
        let m = doc.page_matrix(id);
        let mut taken: Vec<Point> = vec![];
        for (i, s) in v.iter().filter(|s| s.page == n).enumerate() {
            let q = m.transform_rect_bbox(s.note.rect);
            let mut at = Point::new((x + q.x0 * k - 4.).clamp(r.x0 + 6., r.x1 - 6.), (y + (ph - q.y0) * k + 2.).clamp(r.y0 + 6., r.y1 - 6.));
            // Numbers must not hide each other.
            while taken.iter().any(|t| (*t - at).hypot() < 12.) {
                at.x += 13.;
            }
            taken.push(at);
            badge(&mut w.sheet.pen, w.out, at, i + 1, s.note.color);
        }
        let t = format!("Page {}", n + 1);
        w.words(&t, &Font::pick("Helvetica", true, false), 12., INK, 0.);
        w.y -= 6.;
        for (i, s) in v.iter().filter(|s| s.page == n).enumerate() {
            w.entry(Some(i + 1), s, date);
        }
        if !step() {
            return None;
        }
    }
    w.end_page();
    let _ = Rect::ZERO.area();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::SaveOptions;

    fn doc() -> Doc {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 300., 400.);
        d.insert_blank(1, 300., 400.);
        d.set_page_content(p, b"BT /F1 20 Tf 40 300 Td (Hello wide world) Tj ET");
        d.edit(p, |x| {
            x.set("Resources", dict! {"Font" => dict!{"F1" => dict!{"Type" => name("Font"), "Subtype" => name("Type1"), "BaseFont" => name("Helvetica")}}});
        });
        let q = Annot::quad_of(Rect::new(40., 295., 90., 318.));
        let a = Annot { kind: Kind::Highlight, quads: vec![q], rect: Rect::new(40., 295., 90., 318.), contents: "Too <big> & \"loud\"\nreally".into(), author: "Ann".into(), modified: Some(1_800_000_000), ..Annot::default() };
        let id = d.add_annot(p, &a);
        d.add_annot(p, &Annot { reply_to: Some(id), contents: "Agreed".into(), author: "Ben".into(), modified: Some(1_800_000_100), ..Annot::default() });
        let l = Annot { kind: Kind::Line, points: vec![Point::new(20., 20.), Point::new(120., 90.)], rect: Rect::new(18., 18., 122., 92.), ends: (End::None, End::from_name("OpenArrow")), color: Some([1., 0., 0.]), width: 2., ..Annot::default() };
        d.add_annot(d.page_ids()[1], &l);
        d
    }
    fn plain(d: &Doc) -> Doc {
        let mut e = d.clone();
        for p in d.page_ids().iter() {
            let ids = e.annot_ids(*p);
            e.delete_annots(*p, &ids);
        }
        let b = e.to_bytes(&SaveOptions { rewrite: true, ..Default::default() });
        Doc::open(b, "").unwrap_or_else(|_| panic!("does not open"))
    }
    fn check(e: &Doc) {
        let (p, q) = (e.page_ids()[0], e.page_ids()[1]);
        let v: Vec<Annot> = e.annots(p).into_iter().filter(|a| a.kind != Kind::Popup).collect();
        assert_eq!(v.len(), 2);
        let h = v.iter().find(|a| a.kind == Kind::Highlight).unwrap();
        assert_eq!((h.contents.as_str(), h.author.as_str(), h.modified), ("Too <big> & \"loud\"\nreally", "Ann", Some(1_800_000_000)));
        assert_eq!(h.quads.len(), 1);
        let r = v.iter().find(|a| a.kind == Kind::Note).unwrap();
        assert_eq!((r.reply_to, r.contents.as_str()), (Some(h.id), "Agreed"));
        let l = &e.annots(q)[0];
        assert_eq!((l.kind, l.points.len(), l.width, l.color), (Kind::Line, 2, 2., Some([1., 0., 0.])));
        assert_eq!(l.ends.1.key(), "OpenArrow");
    }

    #[test]
    fn there_and_back() {
        let d = doc();
        for f in [to_fdf(&d, "a.pdf", &|_| true), to_xfdf(&d, "a.pdf", &|_| true).into_bytes(), d.to_bytes(&Default::default())] {
            let mut e = plain(&d);
            let t = take_in(&mut e, &f).unwrap();
            assert_eq!((t.added, t.known), (3, 0));
            check(&e);
            // The same file again changes nothing.
            let t = take_in(&mut e, &f).unwrap();
            assert_eq!((t.added, t.known), (0, 3));
            check(&e);
        }
        assert!(take_in(&mut plain(&d), b"nothing").is_err());
    }

    #[test]
    fn listed_and_printed() {
        let d = doc();
        let mut p = Painter::new();
        let v = collect(&d, &mut p, Sort::Page, &|_| true);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].words.as_str(), v[0].replies.len()), ("Hello", 1));
        let date = |_: Option<i64>| "today".to_string();
        assert!(to_csv(&v, &date).contains("1,Highlight,Ann,today,\"Too <big> & \"\"loud\"\"\nreally\",Hello,,,Ben: Agreed"));
        for beside in [true, false] {
            let s = summary(&d, &mut p, &v, beside, "a.pdf", &date, &mut || true).unwrap();
            assert_eq!(s.page_count(), if beside { 2 } else { 1 });
            let t = p.text(&s, s.page_ids()[0], &Default::default()).0.plain();
            assert!(t.contains("Agreed") && t.contains("Ann") && t.contains("loud"), "{t}");
        }
        // Many long comments go on over columns and pages.
        let many: Vec<Said> = (0..60).map(|_| { let mut s = v[0].clone(); s.note.contents = "word ".repeat(120); s }).collect();
        let s = summary(&d, &mut p, &many, true, "a.pdf", &date, &mut || true).unwrap();
        assert!(s.page_count() > 4);
        let n: usize = s.page_ids().iter().map(|i| p.text(&s, *i, &Default::default()).0.plain().matches("word").count()).sum();
        assert_eq!(n, 60 * 120);
    }
}
