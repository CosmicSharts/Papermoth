//! Changing what a page draws: pictures, shapes and groups, and the instructions themselves.
//!
//! Every change is a patch: some instructions give way to others, and all the rest of the page
//! stays byte for byte as it was.

use crate::content::{Ins, Item, ItemKind, Lexer, Scene, op};
use crate::doc::Doc;
use crate::draw::Pen;
use crate::fonts::ins;
use crate::obj::*;
use kurbo::{Affine, Rect};
use rustc_hash::{FxHashMap, FxHashSet};
use std::io::Write as _;
use std::ops::Range;
use std::sync::Arc;

struct Patch {
    at: Range<usize>,
    new: Vec<u8>,
}

/// A set of changes to a page and to the groups drawn on it.
pub struct Editor<'a> {
    pub doc: &'a mut Doc,
    pub page: Id,
    pub scene: &'a Scene,
    patches: FxHashMap<u16, Vec<Patch>>,
    res: FxHashMap<u16, Dict>,
    data: FxHashMap<u16, Arc<Vec<u8>>>,
    /// What the page itself does no longer reaches what is added at its end.
    kept: bool,
}

/// A stretch between `q` and `Q`.
struct Group {
    at: Range<usize>,
    /// From its inside, as it begins, to the page.
    m: Affine,
}

impl<'a> Editor<'a> {
    pub fn new(doc: &'a mut Doc, page: Id, scene: &'a Scene) -> Self {
        Self { doc, page, scene, patches: Default::default(), res: Default::default(), data: Default::default(), kept: false }
    }

    /// The instructions of the page (0) or of a group on it.
    pub fn content(&mut self, stream: u16) -> Arc<Vec<u8>> {
        if let Some(d) = self.data.get(&stream) {
            return d.clone();
        }
        let v = match self.scene.sources[stream as usize].id {
            Some(id) if stream > 0 => self.doc.data(id).unwrap_or_default(),
            _ => self.doc.page_content(self.page),
        };
        let v = Arc::new(v);
        self.data.insert(stream, v.clone());
        v
    }
    /// Put other instructions in a place. An empty place inserts.
    pub fn put(&mut self, stream: u16, at: Range<usize>, new: impl Into<Vec<u8>>) {
        self.patches.entry(stream).or_default().push(Patch { at, new: new.into() });
    }
    /// Add instructions after all others of the page, in the page's own measure. Some pages leave
    /// their scale, a clip or an open `q` behind; those are kept to themselves first.
    pub fn put_last(&mut self, new: impl Into<Vec<u8>>) {
        let data = self.content(0);
        let n = data.len();
        if !std::mem::replace(&mut self.kept, true) {
            let (mut open, mut loose, mut stray) = (0usize, false, vec![]);
            let mut lx = Lexer::new(&data);
            let mut i = Ins::default();
            while lx.next(&mut i) {
                match i.op {
                    op::q => open += 1,
                    // One too many: readers pass over it, but it would end what is put around the page.
                    op::Q if open == 0 => stray.push(i.span.clone()),
                    op::Q => open -= 1,
                    op::cm | op::gs | op::W | op::W_star => loose |= open == 0,
                    _ => {}
                }
            }
            if loose || open > 0 {
                self.put(0, 0..0, b"q\n".to_vec());
                for at in stray {
                    self.put(0, at, b"\n".to_vec());
                }
                self.put(0, n..n, "\nQ".repeat(open + 1) + "\n");
            }
        }
        self.put(0, n..n, new);
    }
    pub fn resources(&self, stream: u16) -> Dict {
        if let Some(r) = self.res.get(&stream) {
            return r.clone();
        }
        let src = &self.scene.sources[stream as usize];
        match src.id {
            Some(id) if stream > 0 => {
                let o = self.doc.get(id);
                match o.as_dict() {
                    Some(d) if d.has("Resources") => self.doc.dict_of(d, "Resources"),
                    // Old files let a group use what the page has.
                    _ => self.resources(src.parent),
                }
            }
            _ => self.doc.resources(self.page),
        }
    }
    /// The name by which instructions of a stream can call an object, given out when there is none.
    pub fn name(&mut self, stream: u16, kind: &str, obj: impl Into<Obj>, prefix: &str) -> Name {
        let obj = obj.into();
        let mut r = self.resources(stream);
        let mut sub = self.doc.dict_of(&r, kind);
        if let Some((k, _)) = sub.iter().find(|(_, v)| **v == obj) {
            return k.clone();
        }
        let key = (1..)
            .map(|i| Name::from(format!("{prefix}{i}").as_str()))
            .find(|k| sub.get_name(k).is_none())
            .expect("a free name");
        sub.set_name(key.clone(), obj);
        r.set(kind, sub);
        self.res.insert(stream, r);
        key
    }

    /// Carry out the changes. Groups that change get a copy, so that other pages keep theirs.
    pub fn finish(mut self) {
        for n in (1..self.scene.sources.len()).rev() {
            let n = n as u16;
            if !self.patches.contains_key(&n) && !self.res.contains_key(&n) {
                continue;
            }
            let src = self.scene.sources[n as usize].clone();
            let (Some(id), Some(via)) = (src.id, src.via) else { continue };
            let o = self.doc.get(id);
            let Some(d) = o.as_dict() else { continue };
            let mut d = d.clone();
            for k in ["Filter", "DecodeParms", "Length"] {
                d.remove(k);
            }
            let new = apply(&self.content(n), self.patches.remove(&n).unwrap_or_default());
            if let Some(r) = self.res.remove(&n) {
                d.set("Resources", r);
            }
            let form = self.doc.add(Stream::new(d, &new));
            let key = self.name(src.parent, "XObject", form, "Fe");
            let at = self.scene.items[via as usize].span.clone();
            self.put(src.parent, at, format!("/{} Do", key.text()));
        }
        let page = self.page;
        if let Some(p) = self.patches.remove(&0) {
            let new = apply(&self.content(0), p);
            self.doc.set_page_content(page, &new);
        }
        if let Some(r) = self.res.remove(&0) {
            self.doc.edit(page, |d| {
                d.set("Resources", r);
            });
        }
    }

    // ---- Letters -------------------------------------------------------------------------

    /// Take letters out of a run. What stays does not move.
    pub fn drop_letters(&mut self, run: usize, gone: &dyn Fn(u32) -> bool) {
        let r = &self.scene.runs[run];
        let g = &self.scene.glyphs[r.glyphs.start as usize..r.glyphs.end as usize];
        if !g.iter().any(|g| gone(g.nth)) {
            return;
        }
        let data = self.content(r.stream);
        let mut lx = Lexer::new(&data[..r.span.end.min(data.len())]);
        lx.at = r.span.start;
        let mut i = Ins::default();
        if !lx.next(&mut i) {
            return;
        }
        let mut out = vec![];
        match i.op {
            op::quote => out.extend(b"T* "),
            op::dquote => {
                let n = |k: usize| i.args.get(k).and_then(Obj::as_f64).unwrap_or(0.);
                ins(&mut out, &[n(0)], "Tw");
                ins(&mut out, &[n(1)], "Tc");
                out.extend(b"T* ");
            }
            _ => {}
        }
        let parts: Vec<Obj> = match i.args.last() {
            Some(Obj::Arr(a)) => a.clone(),
            Some(s) => vec![s.clone()],
            None => return,
        };
        fn flush(out: &mut Vec<u8>, keep: &mut Vec<u8>) {
            if !keep.is_empty() {
                crate::write::write_obj(out, &Obj::Str(std::mem::take(keep)), None);
            }
        }
        out.push(b'[');
        let mut gap = 0f64;
        let mut keep = vec![];
        let mut k = 0;
        for p in &parts {
            match p {
                Obj::Str(s) => {
                    let mut at = 0;
                    while at < s.len() {
                        let Some(l) = g.get(k) else { break };
                        let end = (at + l.code_len.max(1) as usize).min(s.len());
                        if gone(l.nth) {
                            flush(&mut out, &mut keep);
                            gap -= l.step as f64 * 1000.;
                        } else {
                            if gap != 0. {
                                crate::fonts::num(&mut out, gap);
                                gap = 0.;
                            }
                            keep.extend(&s[at..end]);
                        }
                        at = end;
                        k += 1;
                    }
                }
                o => {
                    flush(&mut out, &mut keep);
                    gap += o.as_f64().unwrap_or(0.);
                }
            }
        }
        flush(&mut out, &mut keep);
        if gap != 0. {
            crate::fonts::num(&mut out, gap);
        }
        out.extend(b"]TJ");
        let (s, at) = (r.stream, r.span.clone());
        self.put(s, at, out);
    }

    /// Where the text object that holds this place ends.
    pub fn after_text(&mut self, stream: u16, from: usize) -> usize {
        let data = self.content(stream);
        let mut lx = Lexer::new(&data);
        lx.at = from.min(data.len());
        let mut i = Ins::default();
        while lx.next(&mut i) {
            if i.op == op::ET {
                return i.span.end;
            }
        }
        data.len()
    }

    // ---- Pictures, shapes, groups --------------------------------------------------------

    fn groups(&mut self, stream: u16) -> Vec<Group> {
        let data = self.content(stream);
        let mut m = self.scene.sources[stream as usize].matrix;
        let mut open: Vec<(usize, Affine)> = vec![];
        let mut out = vec![];
        let mut lx = Lexer::new(&data);
        let mut i = Ins::default();
        while lx.next(&mut i) {
            match i.op {
                op::q => open.push((i.span.start, m)),
                op::Q => {
                    if let Some((s, was)) = open.pop() {
                        out.push(Group { at: s..i.span.end, m: was });
                        m = was;
                    }
                }
                op::cm => m *= Affine::new(std::array::from_fn(|k| i.args.get(k).and_then(Obj::as_f64).unwrap_or(0.))),
                _ => {}
            }
        }
        out
    }
    /// The largest `q … Q` around an item that holds nothing else, with its matrix. It carries the
    /// item's own clip, which has to move along.
    fn own_group(&mut self, item: usize) -> Option<Group> {
        let it = &self.scene.items[item];
        let (s, at) = (it.stream, it.span.clone());
        let others: Vec<Range<usize>> = self
            .scene
            .items
            .iter()
            .enumerate()
            .filter(|(i, o)| *i != item && o.stream == s)
            .map(|(_, o)| o.span.clone())
            .chain(self.scene.runs.iter().filter(|r| r.stream == s).map(|r| r.span.clone()))
            .collect();
        self.groups(s)
            .into_iter()
            .filter(|g| g.at.start <= at.start && g.at.end >= at.end)
            .filter(|g| !others.iter().any(|o| o.start >= g.at.start && o.end <= g.at.end))
            .max_by_key(|g| g.at.len())
    }

    /// Move, turn or scale an item; `by` acts on the page.
    pub fn turn_item(&mut self, item: usize, by: Affine) {
        let it = self.scene.items[item].clone();
        let (at, m) = match self.own_group(item) {
            Some(g) => (g.at, g.m),
            None => (it.span.clone(), it.ctm),
        };
        if m.determinant().abs() < 1e-12 {
            return;
        }
        let x = m.inverse() * by * m;
        let mut a = b"q\n".to_vec();
        ins(&mut a, &x.as_coeffs(), "cm");
        self.put(it.stream, at.start..at.start, a);
        self.put(it.stream, at.end..at.end, b"\nQ\n".to_vec());
    }
    pub fn drop_item(&mut self, item: usize) {
        let it = self.scene.items[item].clone();
        let data = self.content(it.stream);
        // A shape that also cuts what follows must go on cutting.
        if matches!(it.kind, ItemKind::Path { .. }) {
            let mut lx = Lexer::new(&data[..it.span.end.min(data.len())]);
            lx.at = it.span.start;
            let mut i = Ins::default();
            let mut cuts = false;
            let mut last = 0..0;
            while lx.next(&mut i) {
                cuts |= matches!(i.op, op::W | op::W_star);
                last = i.span.clone();
            }
            if cuts {
                return self.put(it.stream, last, b"n".to_vec());
            }
        }
        self.put(it.stream, it.span, b"\n".to_vec());
    }
    /// Other colors, line width and opacity for a shape.
    pub fn dye_item(&mut self, item: usize, fill: Option<[f32; 3]>, line: Option<[f32; 3]>, width: Option<f64>, alpha: Option<f32>) {
        let it = self.scene.items[item].clone();
        let mut a = b"q\n".to_vec();
        let c = |v: [f32; 3]| v.map(|x| x as f64);
        if let Some(f) = fill {
            ins(&mut a, &c(f), "rg");
        }
        if let Some(l) = line {
            ins(&mut a, &c(l), "RG");
        }
        if let Some(w) = width {
            let k = it.ctm.determinant().abs().sqrt().max(1e-6);
            ins(&mut a, &[w / k], "w");
        }
        if let Some(o) = alpha {
            let k = self.name(it.stream, "ExtGState", dict! {"ca" => o as f64, "CA" => o as f64}, "Ge");
            a.extend(format!("/{} gs\n", k.text()).as_bytes());
        }
        self.put(it.stream, it.span.start..it.span.start, a);
        self.put(it.stream, it.span.end..it.span.end, b"\nQ\n".to_vec());
    }
    /// Another picture in the place of this one, as large as fits without stretching it.
    pub fn swap_image(&mut self, item: usize, new: Id, w: f64, h: f64) {
        let it = self.scene.items[item].clone();
        let c = it.ctm.as_coeffs();
        let (bw, bh) = ((c[0] * c[0] + c[1] * c[1]).sqrt(), (c[2] * c[2] + c[3] * c[3]).sqrt());
        let k = (bw / w).min(bh / h);
        let (fw, fh) = (w * k / bw.max(1e-9), h * k / bh.max(1e-9));
        let key = self.name(it.stream, "XObject", new, "Im");
        let mut a = b"q\n".to_vec();
        ins(&mut a, &[fw, 0., 0., fh, (1. - fw) / 2., (1. - fh) / 2.], "cm");
        a.extend(format!("/{} Do\nQ\n", key.text()).as_bytes());
        self.put(it.stream, it.span, a);
    }
    /// Draw an item again over (or under) all others, free of any clip, moved by `by`.
    pub fn lift_item(&mut self, item: usize, by: Affine, under: bool) {
        let it = self.scene.items[item].clone();
        let one = self.alone(item, by);
        self.drop_item(item);
        if let Some((data, res)) = one {
            let mut pen = Pen::new();
            pen.out = data;
            let mut form = pen.form(it.bbox.inflate(1., 1.).union(by.transform_rect_bbox(it.bbox)).inflate(5., 5.));
            form.dict.set("Resources", res);
            let id = self.doc.add(form);
            let key = self.name(0, "XObject", id, "Fe");
            let draw = format!("\nq /{} Do Q\n", key.text());
            if under {
                self.put(0, 0..0, draw);
            } else {
                self.put_last(draw);
            }
        }
    }
    /// The instructions that draw one item by itself in page space, and what they use.
    fn alone(&mut self, item: usize, by: Affine) -> Option<(Vec<u8>, Dict)> {
        let it = self.scene.items[item].clone();
        let data = self.content(it.stream);
        let mut out = b"q\n".to_vec();
        ins(&mut out, &(by * it.ctm).as_coeffs(), "cm");
        let c = |v: [u8; 3]| v.map(|x| x as f64 / 255.);
        ins(&mut out, &c(it.fill), "rg");
        ins(&mut out, &c(it.line), "RG");
        let k = it.ctm.determinant().abs().sqrt().max(1e-6);
        ins(&mut out, &[if matches!(it.kind, ItemKind::Path { .. }) { it.line_width / k } else { it.line_width }], "w");
        out.extend(data.get(it.span.clone())?);
        out.extend(b"\nQ\n");
        let all = self.resources(it.stream);
        let mut used = Dict::new();
        let pick = |kind: &str, key: &Name, used: &mut Dict| {
            let sub = self.doc.dict_of(&all, kind);
            if let Some(o) = sub.get_name(key) {
                let mut d = Dict::new();
                d.set_name(key.clone(), o.clone());
                used.set(kind, d);
            }
        };
        match &it.kind {
            ItemKind::Image { key: Some(k), .. } | ItemKind::Form { key: k, .. } => pick("XObject", k, &mut used),
            ItemKind::Shade => {
                let mut lx = Lexer::new(&data[it.span.clone()]);
                let mut i = Ins::default();
                if lx.next(&mut i)
                    && let Some(n) = i.args.first().and_then(Obj::as_name)
                {
                    pick("Shading", n, &mut used);
                }
            }
            _ => {}
        }
        Some((out, used))
    }
}

fn apply(old: &[u8], mut p: Vec<Patch>) -> Vec<u8> {
    p.sort_by_key(|p| (p.at.start, p.at.end));
    let mut out: Vec<u8> = Vec::with_capacity(old.len() + p.iter().map(|p| p.new.len() + 2).sum::<usize>());
    let mut at = 0;
    for p in p {
        // Something inside a part that is already gone.
        if p.at.start < at || p.at.end > old.len() {
            continue;
        }
        out.extend(&old[at..p.at.start]);
        if out.last().is_some_and(|b| !b.is_ascii_whitespace()) {
            out.push(b'\n');
        }
        out.extend(&p.new);
        at = p.at.end;
        if old.get(at).is_some_and(|b| !b.is_ascii_whitespace()) && out.last().is_some_and(|b| !b.is_ascii_whitespace()) {
            out.push(b'\n');
        }
    }
    out.extend(&old[at.min(old.len())..]);
    out
}

/// Items drawn by themselves, as a page of a document of their own.
pub fn take_items(doc: &Doc, page: Id, scene: &Scene, items: &[usize]) -> Option<(Doc, Rect)> {
    let mut from = doc.clone();
    let mut ed = Editor::new(&mut from, page, scene);
    let mut pen = Pen::new();
    let mut objects = Dict::new();
    let mut area: Option<Rect> = None;
    let mut out = vec![];
    for (n, i) in items.iter().enumerate() {
        let it: &Item = scene.items.get(*i)?;
        let (data, res) = ed.alone(*i, Affine::IDENTITY)?;
        let half = it.line_width / 2. + 0.5;
        let r = if matches!(it.kind, ItemKind::Path { .. }) { it.bbox.inflate(half, half) } else { it.bbox };
        area = Some(area.map_or(r, |a| a.union(r)));
        pen.out = data;
        let mut f = pen.form(r);
        f.dict.set("Resources", res);
        let id = ed.doc.add(f);
        objects.set(&format!("I{n}"), id);
        let _ = writeln!(out, "/I{n} Do");
    }
    let area = area?;
    let mut to = Doc::blank();
    let mut im = crate::write::Importer::new(&from);
    let res = im.value(&mut to, &Obj::Dict(dict! {"XObject" => objects}));
    let c = to.add(Stream::new(Dict::new(), &out));
    to.insert_page(0, dict! {"MediaBox" => area, "Resources" => res, "Contents" => c});
    Some((to, area))
}

/// Items at a place, the uppermost first. Groups come after what they hold.
pub fn items_at(scene: &Scene, p: kurbo::Point, near: f64) -> Vec<usize> {
    let mut v: Vec<usize> = scene
        .items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.bbox.inflate(near, near).contains(p) && !matches!(i.kind, ItemKind::Form { .. }))
        .map(|(i, _)| i)
        .collect();
    v.reverse();
    // A small thing on a large one is what people mean.
    if v.len() > 1 {
        let size = |i: usize| scene.items[i].bbox.area();
        let top = v[0];
        if let Some(k) = v.iter().position(|i| size(*i) < size(top) * 0.02)
            && matches!(scene.items[top].kind, ItemKind::Shade)
        {
            v.swap(0, k);
        }
    }
    v
}

/// Runs of the page whose letters lie (for more than half) inside an area.
pub fn letters_in(scene: &Scene, areas: &[Rect], all: bool) -> FxHashSet<u32> {
    let mut out = FxHashSet::default();
    if areas.is_empty() {
        return out;
    }
    let any = areas.iter().skip(1).fold(areas[0], |a, b| a.union(*b)).inflate(50., 50.);
    for (i, g) in scene.glyphs.iter().enumerate() {
        if !any.contains(g.p) {
            continue;
        }
        let q = scene.quad(g);
        let b = q.iter().skip(1).fold(Rect::from_points(q[0], q[0]), |r, p| r.union_pt(*p));
        let mid = b.center();
        let hit = areas.iter().any(|a| {
            if all {
                // Whatever is touched at all.
                let x = a.intersect(b);
                x.width() > b.width() * 0.08 && x.height() > b.height() * 0.12 || a.contains(mid)
            } else {
                a.contains(mid)
            }
        });
        if hit {
            out.insert(i as u32);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Paint, Painter};
    fn page() -> (Doc, Id) {
        let mut d = Doc::blank();
        let f = d.std_font(crate::fonts::StdFont { family: crate::fonts::Std::Sans, bold: false, italic: false });
        let inner = d.add(Stream::new(
            dict! {"Type" => name("XObject"), "Subtype" => name("Form"), "BBox" => Rect::new(0., 0., 50., 50.),
                "Resources" => dict!{"Font" => dict!{"F1" => f}}},
            b"0 0 1 rg 5 5 20 20 re f BT /F1 10 Tf 5 30 Td (in group) Tj ET",
        ));
        let c = d.add(Stream::new(
            Dict::new(),
            b"q 10 10 40 40 re W n 1 0 0 rg 10 10 40 40 re f Q BT /F1 12 Tf 20 150 Td [(Hel)-20(lo wor)30(ld)]TJ ET q 1 0 0 1 100 100 cm /G Do Q",
        ));
        let p = d.insert_page(0, dict! {
            "MediaBox" => Rect::new(0., 0., 200., 200.),
            "Resources" => dict!{"Font" => dict!{"F1" => f}, "XObject" => dict!{"G" => inner}}, "Contents" => c,
        });
        (d, p)
    }
    fn at(d: &Doc, p: Id, x: usize, y: usize) -> [u8; 3] {
        let t = Painter::new().whole(d, p, 1., &Paint::default());
        let i = ((200 - y) * t.w + x) * 4;
        [t.rgba[i], t.rgba[i + 1], t.rgba[i + 2]]
    }
    #[test]
    fn move_and_delete() {
        let (mut d, p) = page();
        let s = Painter::new().scene(&d, p, true, &Default::default());
        assert_eq!(at(&d, p, 30, 30), [255, 0, 0]);
        let red = s.items.iter().position(|i| matches!(i.kind, ItemKind::Path { .. }) && i.stream == 0).unwrap();
        let blue = s.items.iter().position(|i| matches!(i.kind, ItemKind::Path { .. }) && i.stream > 0).unwrap();
        let mut e = Editor::new(&mut d, p, &s);
        // Its clip moves along.
        e.turn_item(red, Affine::translate((100., 0.)));
        e.turn_item(blue, Affine::translate((0., 20.)));
        e.finish();
        assert_eq!(at(&d, p, 30, 30), [255; 3]);
        assert_eq!(at(&d, p, 130, 30), [255, 0, 0]);
        assert_eq!(at(&d, p, 110, 110), [255; 3]);
        assert_eq!(at(&d, p, 110, 140), [0, 0, 255]);
        let s = Painter::new().scene(&d, p, true, &Default::default());
        let mut e = Editor::new(&mut d, p, &s);
        for i in 0..s.items.len() {
            if matches!(s.items[i].kind, ItemKind::Path { .. }) {
                e.drop_item(i);
            }
        }
        e.finish();
        assert_eq!(at(&d, p, 130, 30), [255; 3]);
        assert_eq!(at(&d, p, 110, 140), [255; 3]);
    }
    #[test]
    fn letters_go_and_the_rest_stays() {
        let (mut d, p) = page();
        let mut pt = Painter::new();
        let s = pt.scene(&d, p, false, &Default::default());
        let r = s.runs.iter().position(|r| r.stream == 0).unwrap();
        let before: Vec<f64> = s.glyphs[s.runs[r].glyphs.start as usize..s.runs[r].glyphs.end as usize].iter().map(|g| g.p.x).collect();
        let inner = s.runs.iter().position(|r| r.stream > 0).unwrap();
        let mut e = Editor::new(&mut d, p, &s);
        e.drop_letters(r, &|n| (2..5).contains(&n));
        e.drop_letters(inner, &|n| n < 3);
        e.finish();
        let (t, s2) = pt.text(&d, p, &Default::default());
        assert!(t.plain().contains("He") && t.plain().contains("world") && t.plain().contains("group") && !t.plain().contains("in "), "{}", t.plain());
        let r = &s2.runs[0];
        let after: Vec<f64> = s2.glyphs[r.glyphs.start as usize..r.glyphs.end as usize].iter().map(|g| g.p.x).collect();
        for (a, b) in after.iter().zip(before[..2].iter().chain(&before[5..])) {
            assert!((a - b).abs() < 1e-3, "{after:?} {before:?}");
        }
    }
    #[test]
    fn copy_items() {
        let (d, p) = page();
        let s = Painter::new().scene(&d, p, true, &Default::default());
        let v: Vec<usize> = (0..s.items.len()).filter(|i| matches!(s.items[*i].kind, ItemKind::Path { .. })).collect();
        let (t, r) = take_items(&d, p, &s, &v).unwrap();
        assert!(r.width() > 90. && t.page_count() == 1);
        let g = Painter::new().whole(&t, t.page_ids()[0], 1., &Paint::default());
        assert!(g.rgba.chunks(4).any(|c| c[0] == 255 && c[1] == 0) && g.rgba.chunks(4).any(|c| c[2] == 255 && c[1] == 0));
    }
}
