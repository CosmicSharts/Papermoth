//! Taking things out of a document for good, and proving that they are gone.

use crate::annots::Kind;
use crate::content::{Item, ItemKind, Scene};
use crate::doc::Doc;
use crate::draw::Pen;
use crate::edit::{Editor, letters_in};
use crate::fonts::{Align, Font, Laid};
use crate::images::Pixels;
use crate::obj::*;
use crate::render::{Paint, Painter};
use kurbo::{Affine, Point, Rect, Shape};
use rustc_hash::{FxHashMap, FxHashSet};

/// How the empty places look afterwards.
#[derive(Clone, Debug, PartialEq)]
pub struct Cover {
    pub fill: Option<[f32; 3]>,
    /// Words written over it, such as a reason.
    pub words: String,
    pub color: [f32; 3],
    pub repeat: bool,
}
impl Default for Cover {
    fn default() -> Self {
        Self { fill: Some([0.; 3]), words: String::new(), color: [1.; 3], repeat: false }
    }
}

/// What was taken out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Removed {
    pub letters: usize,
    pub pictures: usize,
    pub shapes: usize,
    pub notes: usize,
    /// Letters found inside the areas when the result was read again. Anything but 0 is a fault.
    pub left: usize,
}

impl std::ops::AddAssign for Removed {
    fn add_assign(&mut self, o: Self) {
        self.letters += o.letters;
        self.pictures += o.pictures;
        self.shapes += o.shapes;
        self.notes += o.notes;
        self.left += o.left;
    }
}

/// The areas marked for removal on a page, with the marks that made them.
pub fn marked(doc: &Doc, page: Id) -> Vec<(Id, Vec<Rect>, Cover)> {
    doc.annots(page)
        .into_iter()
        .filter(|a| a.kind == Kind::Redact)
        .map(|a| {
            let r = if a.quads.is_empty() { vec![a.rect] } else { a.quads.iter().map(|q| bounds(q)).collect() };
            let c = Cover { fill: a.fill, words: a.over.clone(), color: a.look.color, repeat: a.repeat };
            (a.id, r, c)
        })
        .collect()
}
fn bounds(q: &[Point]) -> Rect {
    q.iter().skip(1).fold(Rect::from_points(q[0], q[0]), |r, p| r.union_pt(*p))
}

/// Remove everything inside the areas of a page, then cover them.
pub fn clear(doc: &mut Doc, painter: &mut Painter, page: Id, areas: &[(Rect, Cover)]) -> Removed {
    let mut out = Removed::default();
    let rects: Vec<Rect> = areas.iter().map(|a| a.0).collect();
    if rects.is_empty() {
        return out;
    }
    // Layers that are off are read as well: what is hidden must go too.
    let scene = painter.scene(doc, page, true, &Default::default());
    let gone = letters_in(&scene, &rects, true);
    let mut by_run: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
    for g in &gone {
        let g = &scene.glyphs[*g as usize];
        by_run.entry(g.run).or_default().insert(g.nth);
    }
    out.letters = gone.len();

    // Pictures are drawn once each in their own pixels, blanked, and put back.
    let touched: Vec<usize> = scene
        .items
        .iter()
        .enumerate()
        .filter(|(_, i)| !matches!(i.kind, ItemKind::Form { .. }) && rects.iter().any(|r| overlaps(*r, i.bbox)))
        .map(|(i, _)| i)
        .collect();
    let mut new_images: Vec<(usize, Option<Id>)> = vec![];
    for i in &touched {
        let it = &scene.items[*i];
        if let ItemKind::Image { mask, .. } = it.kind {
            let whole = rects.iter().any(|r| r.inflate(0.3, 0.3).contains(Point::new(it.bbox.x0, it.bbox.y0)) && r.inflate(0.3, 0.3).contains(Point::new(it.bbox.x1, it.bbox.y1)));
            let new = if whole { None } else { blank_image(doc, painter, page, &scene, it, &rects, mask) };
            new_images.push((*i, new));
        }
    }
    let mut ed = Editor::new(doc, page, &scene);
    for (run, nth) in &by_run {
        ed.drop_letters(*run as usize, &|n| nth.contains(&n));
    }
    for (i, new) in new_images {
        out.pictures += 1;
        match new {
            Some(id) => {
                let it = &scene.items[i];
                let key = ed.name(it.stream, "XObject", id, "Rd");
                ed.put(it.stream, it.span.clone(), format!("/{} Do", key.text()));
            }
            None => ed.drop_item(i),
        }
    }
    for i in touched {
        let it = &scene.items[i];
        if let ItemKind::Path { .. } = it.kind {
            // Large plain shapes are backgrounds: they say nothing and may stay. Drawings go.
            if inside(it.bbox, &rects) {
                ed.drop_item(i);
                out.shapes += 1;
            } else if !is_plain(&mut ed, it) {
                cut_shape(&mut ed, it, &rects);
                out.shapes += 1;
            }
        }
    }
    ed.finish();
    // Words kept beside the page for screen readers can repeat what was drawn.
    if !gone.is_empty() || out.pictures > 0 {
        drop_spoken(doc, page);
    }

    // Links, notes and fields inside the areas.
    let hit: Vec<Id> = doc
        .annots(page)
        .iter()
        .filter(|a| a.kind != Kind::Redact)
        .filter(|a| {
            if a.quads.is_empty() { rects.iter().any(|r| overlaps(*r, a.rect)) } else { a.quads.iter().any(|q| rects.iter().any(|r| overlaps(*r, bounds(q)))) }
        })
        .map(|a| a.id)
        .collect();
    if !hit.is_empty() {
        out.notes = hit.len();
        let form = doc.form();
        for f in &form.fields {
            for w in &f.widgets {
                if hit.contains(&w.id) {
                    doc.drop_widget(w.id);
                }
            }
        }
        doc.delete_annots(page, &hit);
    }

    // The proof: read the page again before anything is drawn over it.
    let again = painter.scene(doc, page, false, &Default::default());
    let small: Vec<Rect> = rects.iter().map(|r| r.inset(-0.05)).collect();
    out.left = letters_in(&again, &small, false).iter().filter(|g| !again.str(&again.glyphs[**g as usize]).trim().is_empty()).count();

    for (r, c) in areas {
        cover(doc, page, *r, c);
    }
    out
}

fn overlaps(a: Rect, b: Rect) -> bool {
    let i = a.intersect(b);
    // Lines have no width of their own.
    i.x1 >= i.x0 && i.y1 >= i.y0 && a.x0 < b.x1 && b.x0 < a.x1.max(a.x0 + 1e-6) && a.y0 < b.y1.max(b.y0 + 1e-6) && b.y0 < a.y1
        || b.width() < 1e-6 && a.x0 <= b.x0 && b.x0 <= a.x1 && b.y0 < a.y1 && a.y0 < b.y1
        || b.height() < 1e-6 && a.y0 <= b.y0 && b.y0 <= a.y1 && b.x0 < a.x1 && a.x0 < b.x1
}
fn inside(b: Rect, rects: &[Rect]) -> bool {
    rects.iter().any(|r| r.x0 <= b.x0 + 0.5 && r.x1 >= b.x1 - 0.5 && r.y0 <= b.y0 + 0.5 && r.y1 >= b.y1 - 0.5)
}

/// A shape of a few straight lines, such as a box or a rule.
fn is_plain(ed: &mut Editor, it: &Item) -> bool {
    let d = ed.content(it.stream);
    let t = &d[it.span.clone()];
    t.len() < 400 && !t.split(|b| b.is_ascii_whitespace()).any(|w| matches!(w, b"c" | b"v" | b"y"))
}
/// Draw a shape only outside the areas: a clip with holes in front of it.
fn cut_shape(ed: &mut Editor, it: &Item, rects: &[Rect]) {
    let mut pen = Pen::new();
    pen.save();
    let inv = it.ctm.inverse();
    let far = inv.transform_rect_bbox(it.bbox.inflate(2000., 2000.));
    pen.rect(far);
    for r in rects {
        // The hole runs the other way round, and even-odd does the rest.
        let p: Vec<Point> = r.to_path(0.1).elements().iter().filter_map(|e| e.end_point()).take(4).map(|p| inv * p).collect();
        pen.poly(&p, true);
    }
    pen.op(&[], "W*").op(&[], "n");
    ed.put(it.stream, it.span.start..it.span.start, pen.out);
    ed.put(it.stream, it.span.end..it.span.end, b"\nQ\n".to_vec());
}

/// The same picture with the areas painted out in its own pixels.
#[allow(clippy::too_many_arguments)]
fn blank_image(doc: &mut Doc, painter: &mut Painter, page: Id, scene: &Scene, it: &Item, rects: &[Rect], mask: bool) -> Option<Id> {
    let ItemKind::Image { id, w, h, .. } = &it.kind else { return None };
    let (w, h) = (*w, *h);
    let mut p = match id {
        Some(id) if !mask => painter.image(doc, *id)?,
        // Masks take the color of the page, and pictures written into the page have no object:
        // both are drawn as they stand.
        _ => painter.item(doc, page, scene, it, w, h)?,
    };
    // From picture pixels to the page.
    let (pw, ph) = (p.w as usize, p.h as usize);
    let to = it.ctm * Affine::new([1. / pw as f64, 0., 0., -1. / ph as f64, 0., 1.]);
    let back = to.inverse();
    let mut any = false;
    for r in rects {
        // A turned picture: test each pixel; a straight one: fill the box.
        let b = back.transform_rect_bbox(*r).inflate(1., 1.);
        let (x0, x1) = (b.x0.floor().max(0.) as usize, b.x1.ceil().clamp(0., pw as f64) as usize);
        let (y0, y1) = (b.y0.floor().max(0.) as usize, b.y1.ceil().clamp(0., ph as f64) as usize);
        let c = to.as_coeffs();
        let straight = c[1].abs() < 1e-9 && c[2].abs() < 1e-9 || c[0].abs() < 1e-9 && c[3].abs() < 1e-9;
        for y in y0..y1 {
            for x in x0..x1 {
                if straight || r.inflate(1., 1.).contains(to * Point::new(x as f64 + 0.5, y as f64 + 0.5)) {
                    let i = (y * pw + x) * p.n;
                    p.data[i..i + p.n].fill(if p.n == 4 { 0 } else { 255 });
                    any = true;
                }
            }
        }
    }
    if !any {
        // Only its frame was touched.
        return *id;
    }
    // Photos go back as photos, everything else without loss.
    let photo = id.is_some_and(|i| {
        doc.get(i).as_dict().is_some_and(|d| matches!(&*doc.key(d, "Filter"), Obj::Name(n) if n == "DCTDecode" || n == "JPXDecode"))
    });
    if photo && p.n == 3 {
        let j = crate::images::to_jpeg(&p, 92);
        return doc.add_picture(&j).ok().map(|p| p.id);
    }
    Some(doc.add_pixels(&p))
}

/// Take away the texts that stand for the drawing: replacements, descriptions, and the like.
fn drop_spoken(doc: &mut Doc, page: Id) {
    let data = doc.page_content(page);
    let mut lx = crate::content::Lexer::new(&data);
    let mut i = crate::content::Ins::default();
    let mut out = vec![];
    let mut at = 0;
    while lx.next(&mut i) {
        if (i.op == crate::content::op::BDC || i.op == crate::content::op::DP)
            && let Some(Obj::Dict(d)) = i.args.get(1)
            && ["ActualText", "Alt", "E", "Contents"].iter().any(|k| d.has(k))
        {
            let mut d = d.clone();
            for k in ["ActualText", "Alt", "E", "Contents"] {
                d.remove(k);
            }
            out.extend(&data[at..i.span.start]);
            crate::write::write_obj(&mut out, &i.args[0], None);
            out.push(b' ');
            crate::write::write_obj(&mut out, &Obj::Dict(d), None);
            out.push(b' ');
            out.extend(i.op.as_bytes());
            at = i.span.end;
        }
    }
    if at > 0 {
        out.extend(&data[at..]);
        doc.set_page_content(page, &out);
    }
}

fn cover(doc: &mut Doc, page: Id, r: Rect, c: &Cover) {
    if c.fill.is_none() && c.words.is_empty() {
        return;
    }
    let mut pen = Pen::new();
    pen.save();
    if let Some(f) = c.fill {
        pen.fill(f).rect(r).paint(true, false);
    }
    if !c.words.is_empty() {
        let mut size = (r.height() * 0.72).min(11.);
        let mut l = Laid::new(&c.words, &Font::SANS, size, f64::INFINITY, Align::Left, 1.2);
        while l.widest() > r.width() - 2. && size > 3. {
            size *= 0.92;
            l = Laid::new(&c.words, &Font::SANS, size, f64::INFINITY, Align::Left, 1.2);
        }
        pen.rect(r).op(&[], "W").op(&[], "n");
        pen.fill(c.color);
        let step = l.widest() + size;
        let n = if c.repeat { (r.width() / step).ceil() as usize } else { 1 };
        let y = r.center().y - size * 0.35;
        for k in 0..n {
            let x = if c.repeat { r.x0 + 1. + step * k as f64 } else { r.center().x - l.widest() / 2. };
            pen.text(doc, &l, &c.words, x, y);
        }
    }
    pen.restore();
    let form = pen.form(r);
    let id = doc.add(form);
    doc.stamp_page(page, id, Affine::IDENTITY, false, None);
}

/// Carry out all marks of a document. What was drawn under them is gone afterwards.
pub fn apply(doc: &mut Doc, painter: &mut Painter, step: &mut dyn FnMut(usize) -> bool) -> Removed {
    let mut sum = Removed::default();
    for (n, page) in doc.page_ids().to_vec().into_iter().enumerate() {
        if !step(n) {
            break;
        }
        let m = marked(doc, page);
        if m.is_empty() {
            continue;
        }
        let ids: Vec<Id> = m.iter().map(|m| m.0).collect();
        let areas: Vec<(Rect, Cover)> = m.into_iter().flat_map(|(_, r, c)| r.into_iter().map(move |r| (r, c.clone()))).collect();
        doc.delete_annots(page, &ids);
        sum += clear(doc, painter, page, &areas);
    }
    if sum != Removed::default() {
        // The outline of the document's structure may hold the same words.
        drop_structure_words(doc);
        doc.forget_file();
    }
    sum
}

fn drop_structure_words(doc: &mut Doc) {
    let cat = doc.catalog_dict();
    let Some(root) = cat.id("StructTreeRoot") else { return };
    let mut seen = FxHashSet::default();
    let mut todo = vec![root];
    while let Some(id) = todo.pop() {
        if !seen.insert(id) || seen.len() > 2_000_000 {
            continue;
        }
        let o = doc.get(id);
        let Some(d) = o.as_dict() else {
            o.refs(&mut |i| todo.push(i));
            continue;
        };
        if let Some(k) = d.get("K") {
            k.refs(&mut |i| todo.push(i));
        }
        if ["ActualText", "Alt", "E"].iter().any(|k| d.has(k)) {
            doc.edit(id, |d| {
                for k in ["ActualText", "Alt", "E"] {
                    d.remove(k);
                }
            });
        }
    }
}

// ---- Hidden things -----------------------------------------------------------------------

/// Kinds of hidden or private things a file can carry.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Hidden {
    Info,
    Attachments,
    Scripts,
    Comments,
    Fields,
    HiddenText,
    HiddenLayers,
    Bookmarks,
    Links,
    Search,
    Thumbs,
    Outside,
    Tags,
    Earlier,
}

impl Hidden {
    pub const ALL: [Hidden; 14] = [
        Hidden::Info, Hidden::Earlier, Hidden::Attachments, Hidden::Scripts, Hidden::HiddenText, Hidden::HiddenLayers, Hidden::Outside,
        Hidden::Comments, Hidden::Fields, Hidden::Links, Hidden::Bookmarks, Hidden::Thumbs, Hidden::Search, Hidden::Tags,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Hidden::Info => "Names, dates and other details about the file",
            Hidden::Attachments => "Files inside this one",
            Hidden::Scripts => "Scripts and automatic actions",
            Hidden::Comments => "Comments",
            Hidden::Fields => "Form fields",
            Hidden::HiddenText => "Text that cannot be seen",
            Hidden::HiddenLayers => "Layers that are switched off",
            Hidden::Bookmarks => "Bookmarks",
            Hidden::Links => "Links",
            Hidden::Search => "Data of the programs that made the file",
            Hidden::Thumbs => "Small pictures of the pages",
            Hidden::Outside => "Parts cut off by cropping",
            Hidden::Tags => "Structure for screen readers",
            Hidden::Earlier => "Earlier versions kept in the file",
        }
    }
    /// Whether it is normally taken out; the others are of use to readers.
    pub fn usual(self) -> bool {
        !matches!(self, Hidden::Bookmarks | Hidden::Links | Hidden::Tags | Hidden::Fields | Hidden::Comments)
    }
}

/// Look for hidden things. `step` is called for each page and can stop the search.
pub fn examine(doc: &Doc, painter: &mut Painter, step: &mut dyn FnMut(usize) -> bool) -> Vec<(Hidden, usize, String)> {
    let mut out: Vec<(Hidden, usize, String)> = vec![];
    let mut add = |h, n: usize, t: String| {
        if n > 0 {
            out.push((h, n, t));
        }
    };
    let cat = doc.catalog_dict();
    let i = doc.info();
    let have: Vec<String> = [("title", &i.title), ("author", &i.author), ("subject", &i.subject), ("keywords", &i.keywords), ("program", &i.creator)]
        .iter()
        .filter(|x| !x.1.is_empty())
        .map(|x| format!("{}: {}", x.0, x.1))
        .collect();
    add(Hidden::Info, have.len().max(cat.has("Metadata") as usize), have.join(", "));
    let a = doc.attachments();
    add(Hidden::Attachments, a.len(), a.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", "));
    let versions = crate::versions::count(doc);
    add(Hidden::Earlier, versions.saturating_sub(1), format!("{} older states can still be opened", versions.saturating_sub(1)));
    let (mut scripts, mut thumbs, mut own, mut notes, mut fields, mut links) = (0, 0, 0, 0, 0, 0);
    let names = doc.dict_of(&cat, "Names");
    if names.has("JavaScript") {
        scripts += 1;
    }
    scripts += cat.has("AA") as usize;
    if let Obj::Dict(d) = &*doc.key(&cat, "OpenAction")
        && doc.name_of(d, "S").as_deref() == Some("JavaScript")
    {
        scripts += 1;
    }
    own += cat.has("PieceInfo") as usize;
    let (mut unseen, mut outside, mut text) = (0, 0, String::new());
    let off = doc.layers_off(&Default::default());
    for (n, p) in doc.page_ids().iter().enumerate() {
        if !step(n) {
            return out;
        }
        let d = doc.page_dict(*p);
        thumbs += d.has("Thumb") as usize;
        own += d.has("PieceInfo") as usize;
        scripts += d.has("AA") as usize;
        for a in doc.annots(*p) {
            match a.kind {
                Kind::Widget => fields += 1,
                Kind::Link => links += 1,
                Kind::Popup => {}
                _ => notes += 1,
            }
        }
        let s = painter.scene(doc, *p, true, &Default::default());
        let crop = doc.crop_box(*p);
        for i in invisible(&s, crop) {
            if s.str(&s.glyphs[i as usize]).trim().is_empty() {
                continue;
            }
            unseen += 1;
            if text.chars().count() < 60 {
                text.push_str(s.str(&s.glyphs[i as usize]));
            }
        }
        outside += s.glyphs.iter().filter(|g| !crop.inflate(1., 1.).contains(g.p)).count();
        outside += s.items.iter().filter(|i| !matches!(i.kind, ItemKind::Form { .. }) && i.bbox.area() > 1. && i.bbox.intersect(crop).area() <= 0.).count();
    }
    add(Hidden::Scripts, scripts, String::new());
    add(Hidden::HiddenText, unseen, format!("{text}…"));
    add(Hidden::HiddenLayers, off.len(), String::new());
    add(Hidden::Outside, outside, String::new());
    add(Hidden::Comments, notes, String::new());
    add(Hidden::Fields, fields, String::new());
    add(Hidden::Links, links, String::new());
    add(Hidden::Bookmarks, crate::outline::count(&crate::outline::read(doc)), String::new());
    add(Hidden::Thumbs, thumbs, String::new());
    add(Hidden::Search, own, String::new());
    add(Hidden::Tags, cat.has("StructTreeRoot") as usize, String::new());
    out.sort_by_key(|x| Hidden::ALL.iter().position(|h| *h == x.0));
    out
}

/// Letters that are drawn without being seen: without ink, white on white, or under a picture.
fn invisible(s: &Scene, crop: Rect) -> Vec<u32> {
    let mut out = vec![];
    // The words of a scanned page are hidden on purpose: they make it searchable.
    let scan = s.items.iter().any(|i| matches!(i.kind, ItemKind::Image { mask: false, .. }) && i.bbox.area() > crop.area() * 0.7);
    for (n, r) in s.runs.iter().enumerate() {
        let no_ink = r.ts.mode == 3 || r.ts.mode == 7 || r.alpha < 0.02;
        let white = r.fill.iter().all(|c| *c > 250);
        let tiny = r.up.hypot() < 0.8;
        if !(no_ink && !scan || white || tiny) {
            continue;
        }
        for i in r.glyphs.clone() {
            let g = &s.glyphs[i as usize];
            let behind = s.items.iter().any(|it| {
                it.after_run <= n as u32 && it.bbox.inflate(0.5, 0.5).contains(g.p)
                    && match it.kind {
                        ItemKind::Path { fill, .. } => fill && it.fill.iter().any(|c| *c < 240),
                        ItemKind::Image { .. } | ItemKind::Shade => true,
                        ItemKind::Form { .. } => false,
                    }
            });
            if !white || !behind {
                out.push(i);
            }
        }
    }
    out
}

/// Take hidden things out.
pub fn sanitize(doc: &mut Doc, painter: &mut Painter, what: &[Hidden], step: &mut dyn FnMut(usize) -> bool) {
    let has = |h| what.contains(&h);
    let root = doc.root();
    doc.forget_file();
    if has(Hidden::Info) {
        doc.edit(root, |d| d.remove("Metadata"));
        doc.set_trailer("Info", Obj::Null);
        let v: Vec<Id> = doc.page_ids().to_vec();
        for p in v {
            if doc.page_dict(p).has("Metadata") {
                doc.edit(p, |d| d.remove("Metadata"));
            }
        }
    }
    let mut names = doc.dict_of(&doc.catalog_dict(), "Names");
    let was = names.len();
    if has(Hidden::Attachments) {
        names.remove("EmbeddedFiles");
        doc.edit(root, |d| {
            d.remove("Collection");
            d.remove("AF");
        });
    }
    if has(Hidden::Scripts) {
        names.remove("JavaScript");
        let act = doc.catalog_dict();
        let script = matches!(&*doc.key(&act, "OpenAction"), Obj::Dict(d) if doc.name_of(d, "S").as_deref() == Some("JavaScript"));
        doc.edit(root, |d| {
            d.remove("AA");
            if script {
                d.remove("OpenAction");
            }
        });
    }
    if names.len() != was {
        doc.edit(root, |d| {
            d.set("Names", names);
        });
    }
    if has(Hidden::Bookmarks) {
        doc.edit(root, |d| d.remove("Outlines"));
    }
    if has(Hidden::Tags) {
        doc.edit(root, |d| {
            d.remove("StructTreeRoot");
            d.remove("MarkInfo");
        });
    }
    if has(Hidden::Search) {
        doc.edit(root, |d| {
            d.remove("PieceInfo");
            d.remove("SpiderInfo");
        });
    }
    let off = if has(Hidden::HiddenLayers) { doc.layers_off(&Default::default()) } else { Default::default() };
    if has(Hidden::Fields) {
        doc.edit(root, |d| d.remove("AcroForm"));
    }
    for (n, p) in doc.page_ids().to_vec().into_iter().enumerate() {
        if !step(n) {
            return;
        }
        let d = doc.page_dict(p);
        let mut drop: Vec<&str> = vec![];
        for (h, keys) in [
            (Hidden::Thumbs, &["Thumb"][..]), (Hidden::Search, &["PieceInfo", "LastModified"]), (Hidden::Scripts, &["AA"]),
            (Hidden::Tags, &["StructParents", "Tabs"]),
        ] {
            if has(h) {
                drop.extend(keys.iter().filter(|k| d.has(k)));
            }
        }
        if !drop.is_empty() {
            doc.edit(p, |d| {
                for k in drop {
                    d.remove(k);
                }
            });
        }
        let gone: Vec<Id> = doc
            .annots(p)
            .iter()
            .filter(|a| match a.kind {
                Kind::Widget => has(Hidden::Fields),
                Kind::Link => has(Hidden::Links),
                Kind::File => has(Hidden::Attachments) || has(Hidden::Comments),
                _ => has(Hidden::Comments),
            })
            .map(|a| a.id)
            .collect();
        if !gone.is_empty() {
            doc.delete_annots(p, &gone);
        }
        if has(Hidden::HiddenText) || has(Hidden::Outside) || !off.is_empty() {
            clean_page(doc, painter, p, has(Hidden::HiddenText), has(Hidden::Outside), &off);
        }
    }
    if !off.is_empty() {
        // The layers that were on have become plain parts of the pages.
        doc.edit(root, |d| d.remove("OCProperties"));
    }
}

fn clean_page(doc: &mut Doc, painter: &mut Painter, page: Id, hidden: bool, outside: bool, off: &FxHashSet<Id>) {
    let all = painter.scene(doc, page, true, &Default::default());
    let crop = doc.crop_box(page);
    let mut gone: FxHashSet<u32> = FxHashSet::default();
    if hidden {
        gone.extend(invisible(&all, crop));
    }
    let mut items = vec![];
    if outside {
        gone.extend(all.glyphs.iter().enumerate().filter(|(_, g)| !crop.inflate(6., 6.).contains(g.p)).map(|(i, _)| i as u32));
        items.extend((0..all.items.len()).filter(|i| {
            let it = &all.items[*i];
            !matches!(it.kind, ItemKind::Form { .. }) && it.bbox.area() > 0. && it.bbox.intersect(crop).area() <= 0.
        }));
    }
    if !off.is_empty() {
        // What is missing when the layers are off belongs to them.
        let seen = painter.scene(doc, page, true, off);
        let here: FxHashSet<(u16, usize)> = seen.runs.iter().map(|r| (r.stream, r.span.start)).collect();
        for r in &all.runs {
            if !here.contains(&(r.stream, r.span.start)) {
                gone.extend(r.glyphs.clone());
            }
        }
        let here: FxHashSet<(u16, usize)> = seen.items.iter().map(|r| (r.stream, r.span.start)).collect();
        items.extend((0..all.items.len()).filter(|i| !here.contains(&(all.items[*i].stream, all.items[*i].span.start))));
    }
    if gone.is_empty() && items.is_empty() {
        return;
    }
    let mut by_run: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
    for g in gone {
        let g = &all.glyphs[g as usize];
        by_run.entry(g.run).or_default().insert(g.nth);
    }
    let mut ed = Editor::new(doc, page, &all);
    for (run, nth) in by_run {
        ed.drop_letters(run as usize, &|n| nth.contains(&n));
    }
    items.sort_unstable();
    items.dedup();
    for i in items {
        ed.drop_item(i);
    }
    ed.finish();
}

impl Painter {
    /// The pixels of a picture in the document, as it is seen, at its own size.
    pub fn image(&mut self, doc: &Doc, id: Id) -> Option<Pixels> {
        let o = doc.get(id);
        let d = o.as_dict()?;
        let (w, h) = (doc.int(d, "Width")?, doc.int(d, "Height")?);
        if !(1..=65_000).contains(&w) || !(1..=65_000).contains(&h) {
            return None;
        }
        let clear = d.has("SMask") || d.has("Mask");
        let mut tmp = doc.clone();
        let c = tmp.add(Stream::new(Dict::new(), format!("{w} 0 0 {h} 0 0 cm /I Do").as_bytes()));
        let p = tmp.add(dict! {
            "Type" => name("Page"), "MediaBox" => Rect::new(0., 0., w as f64, h as f64), "Contents" => c,
            "Resources" => dict!{"XObject" => dict!{"I" => id}},
        });
        self.pixels(&tmp, p, w as u16, h as u16, clear)
    }
    /// One drawing of a picture, by itself.
    fn item(&mut self, doc: &Doc, page: Id, scene: &Scene, it: &Item, w: u32, h: u32) -> Option<Pixels> {
        let i = scene.items.iter().position(|x| std::ptr::eq(x, it))?;
        let (one, _) = crate::edit::take_items(doc, page, scene, &[i])?;
        let p = one.page_ids()[0];
        let (w, h) = (w.clamp(1, 60_000) as f64, h.clamp(1, 60_000) as f64);
        // From the page back into the picture's own square.
        let m = Affine::new([w, 0., 0., -h, 0., h]) * it.ctm.inverse() * one.page_matrix(p).inverse();
        let t = self.draw(&one, p, m, w as u16, h as u16, &Paint { paper: false, notes: false, ..Paint::default() });
        Some(plain(t.w, t.h, &t.rgba, true))
    }
    fn pixels(&mut self, doc: &Doc, page: Id, w: u16, h: u16, clear: bool) -> Option<Pixels> {
        let t = self.draw(doc, page, Affine::IDENTITY, w, h, &Paint { paper: !clear, notes: false, ..Paint::default() });
        Some(plain(t.w, t.h, &t.rgba, clear))
    }
}

/// Premultiplied pixels as plain ones, in gray when there is no color, with alpha only when needed.
fn plain(w: usize, h: usize, rgba: &[u8], clear: bool) -> Pixels {
    let clear = clear && rgba.chunks_exact(4).any(|p| p[3] != 255);
    let gray = !clear && rgba.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]);
    let n = if clear { 4 } else if gray { 1 } else { 3 };
    let mut data = Vec::with_capacity(w * h * n);
    for p in rgba.chunks_exact(4) {
        match n {
            1 => data.push(p[0]),
            3 => data.extend(&p[..3]),
            _ => {
                let a = p[3] as u32;
                let u = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a / 2) / a).min(255) as u8 };
                data.extend([u(p[0]), u(p[1]), u(p[2]), p[3]]);
            }
        }
    }
    Pixels { w: w as u32, h: h as u32, n, data }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::{Std, StdFont};
    #[test]
    fn words_and_pixels_are_gone() {
        let mut d = Doc::blank();
        let f = d.std_font(StdFont { family: Std::Sans, bold: false, italic: false });
        let mut px = Pixels { w: 100, h: 100, n: 3, data: vec![0; 30_000] };
        for (i, c) in px.data.chunks_mut(3).enumerate() {
            c.copy_from_slice(&[(i % 100) as u8 * 2, 200, 40]);
        }
        let im = d.add_pixels(&px);
        let c = d.add(Stream::new(
            Dict::new(),
            b"BT /F1 12 Tf 20 150 Td (Name: John Secret, age 44) Tj ET q 100 0 0 100 50 20 cm /I Do Q /Span <</ActualText (John Secret)>> BDC EMC",
        ));
        let p = d.insert_page(0, dict! {
            "MediaBox" => Rect::new(0., 0., 200., 200.),
            "Resources" => dict!{"Font" => dict!{"F1" => f}, "XObject" => dict!{"I" => im}}, "Contents" => c,
        });
        let mut pt = Painter::new();
        let (t, s) = pt.text(&d, p, &Default::default());
        let plain = t.plain();
        let at = plain.find("John").unwrap();
        let q = t.quads(at..at + 11);
        let r = bounds(&q[0]).inflate(0.2, 0.2);
        drop(s);
        let got = clear(&mut d, &mut pt, p, &[(r, Cover::default()), (Rect::new(60., 30., 90., 60.), Cover { fill: None, ..Cover::default() })]);
        assert!(got.letters >= 11 && got.pictures == 1 && got.left == 0, "{got:?}");
        let o = crate::write::SaveOptions { rewrite: true, ..Default::default() };
        let bytes = d.to_bytes(&o);
        let e = Doc::open(bytes, "").unwrap();
        let p = e.page_ids()[0];
        let t = pt.text(&e, p, &Default::default()).0.plain();
        assert!(t.contains("Name:") && t.contains("age 44") && !t.contains("John") && !t.contains("Secret"), "{t}");
        // Nothing of it in any object of the file.
        for id in e.used_objects() {
            if let Some(b) = e.data(id) {
                assert!(!b.windows(6).any(|w| w == b"Secret"));
            }
        }
        let g = pt.whole(&e, p, 1., &Paint::default());
        let px = |x: usize, y: usize| g.rgba[((200 - y) * g.w + x) * 4 + 1];
        assert_eq!(px(75, 45), 255);
        assert_eq!(px(120, 90), 200);
    }
}
