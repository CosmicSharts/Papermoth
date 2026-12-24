//! Adding, removing, moving, turning and combining pages.

use crate::doc::Doc;
use crate::obj::*;
use crate::outline::{self, Dest, Outline, Target, View};
use crate::write::Importer;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

const INHERITED: [&str; 4] = ["Resources", "MediaBox", "CropBox", "Rotate"];

impl Doc {
    fn tree_root(&self) -> Id {
        self.catalog().as_dict().and_then(|d| d.id("Pages")).unwrap_or_default()
    }

    /// The tree node that lists a page.
    fn parent_of(&self, page: Id) -> Option<Id> {
        let lists = |n: Id| {
            let o = self.get(n);
            o.as_dict().is_some_and(|d| {
                self.key(d, "Kids").as_arr().is_some_and(|k| k.contains(&Obj::Ref(page)))
            })
        };
        if let Some(p) = self.get(page).as_dict().and_then(|d| d.id("Parent"))
            && lists(p)
        {
            return Some(p);
        }
        // The page points at the wrong parent: search the tree.
        let mut stack = vec![self.tree_root()];
        let mut seen = FxHashSet::default();
        while let Some(n) = stack.pop() {
            if !seen.insert(n) {
                continue;
            }
            if lists(n) {
                return Some(n);
            }
            if let Some(d) = self.get(n).as_dict() {
                stack.extend(self.key(d, "Kids").as_arr().iter().flat_map(|k| k.iter()).filter_map(Obj::as_ref_id));
            }
        }
        None
    }

    fn kids(&self, node: Id) -> Vec<Obj> {
        self.get(node)
            .as_dict()
            .map(|d| self.key(d, "Kids").as_arr().unwrap_or(&[]).to_vec())
            .unwrap_or_default()
    }

    fn add_count(&mut self, node: Id, by: i64) {
        let mut at = Some(node);
        let mut seen = FxHashSet::default();
        while let Some(n) = at.filter(|n| seen.insert(*n)) {
            let c = self.get(n).as_dict().and_then(|d| self.int(d, "Count")).unwrap_or(0);
            at = self.edit(n, |d| {
                d.set("Count", (c + by).max(0));
                d.id("Parent")
            })
            .flatten();
        }
    }

    /// Give the page its own copy of everything it takes from the tree above it.
    pub(crate) fn settle(&mut self, page: Id) {
        let d = self.page_dict(page);
        let own: Vec<_> = INHERITED
            .iter()
            .filter(|k| !d.has(k))
            .map(|k| (*k, self.page_attr(page, k)))
            .filter(|(_, v)| !v.is_null())
            .collect();
        if !own.is_empty() {
            self.edit(page, |d| {
                for (k, v) in own {
                    d.set(k, v);
                }
            });
        }
    }

    fn set_page_list(&mut self, v: Vec<Id>) {
        self.put_pages(v);
    }

    /// Take pages out of the tree without deleting them.
    fn unhook(&mut self, pages: &[Id]) {
        let mut by: FxHashMap<Id, Vec<Id>> = FxHashMap::default();
        for p in pages {
            self.settle(*p);
            if let Some(n) = self.parent_of(*p) {
                by.entry(n).or_default().push(*p);
            }
        }
        for (node, gone) in by {
            let before = self.kids(node);
            let gone: FxHashSet<Id> = gone.into_iter().collect();
            let kids: Vec<Obj> =
                before.iter().filter(|k| !k.as_ref_id().is_some_and(|i| gone.contains(&i))).cloned().collect();
            let n = before.len() - kids.len();
            let empty = kids.is_empty();
            self.edit(node, |d| {
                d.set("Kids", kids);
            });
            self.add_count(node, -(n as i64));
            // Drop branches that have become empty.
            let mut at = node;
            let mut empty = empty;
            while empty && at != self.tree_root() {
                let Some(up) = self.get(at).as_dict().and_then(|d| d.id("Parent")) else { break };
                let kids: Vec<Obj> =
                    self.kids(up).into_iter().filter(|k| k.as_ref_id() != Some(at)).collect();
                empty = kids.is_empty();
                self.edit(up, |d| {
                    d.set("Kids", kids);
                });
                self.delete(at);
                at = up;
            }
        }
    }

    /// Put loose pages into the tree so that the first is at position `at`.
    fn hook(&mut self, at: usize, pages: &[Id]) {
        if pages.is_empty() {
            return;
        }
        let mut list = self.page_ids().to_vec();
        let at = at.min(list.len());
        let (node, slot) = if list.is_empty() {
            (self.tree_root(), 0)
        } else {
            let near = if at < list.len() { list[at] } else { list[at - 1] };
            let n = self.parent_of(near).unwrap_or(self.tree_root());
            let i = self.kids(n).iter().position(|k| k.as_ref_id() == Some(near)).unwrap_or(0);
            (n, if at < list.len() { i } else { i + 1 })
        };
        let mut new = vec![];
        if pages.len() <= 40 {
            for p in pages {
                self.edit(*p, |d| {
                    d.set("Parent", node);
                });
                new.push(Obj::Ref(*p));
            }
        } else {
            for c in pages.chunks(40) {
                let g = self.reserve();
                for p in c {
                    self.edit(*p, |d| {
                        d.set("Parent", g);
                    });
                }
                let kids: Vec<Obj> = c.iter().map(|p| Obj::Ref(*p)).collect();
                self.set(g, dict! {"Type" => name("Pages"), "Parent" => node, "Count" => c.len(), "Kids" => kids});
                new.push(Obj::Ref(g));
            }
        }
        let mut kids = self.kids(node);
        let slot = slot.min(kids.len());
        kids.splice(slot..slot, new);
        self.edit(node, |d| {
            d.set("Kids", kids);
        });
        self.add_count(node, pages.len() as i64);
        list.splice(at..at, pages.iter().copied());
        self.set_page_list(list);
    }

    /// Remove pages for good (undo keeps the older document).
    pub fn delete_pages(&mut self, pages: &[Id]) {
        let gone: FxHashSet<Id> = pages.iter().copied().collect();
        let left: Vec<Id> = self.page_ids().iter().copied().filter(|p| !gone.contains(p)).collect();
        if left.is_empty() {
            return;
        }
        // Form fields shown only on these pages go too.
        for p in pages {
            for a in self.annot_ids(*p) {
                self.drop_widget(a);
            }
        }
        self.unhook(pages);
        for p in pages {
            self.delete(*p);
        }
        self.set_page_list(left);
    }

    /// Move pages so that they stand before what is now at position `to`.
    pub fn move_pages(&mut self, pages: &[Id], to: usize) {
        let moving: FxHashSet<Id> = pages.iter().copied().collect();
        let list = self.page_ids();
        let order: Vec<Id> = list.iter().copied().filter(|p| moving.contains(p)).collect();
        let at = list.iter().take(to).filter(|p| !moving.contains(p)).count();
        let left: Vec<Id> = list.iter().copied().filter(|p| !moving.contains(p)).collect();
        if left.is_empty() || order.is_empty() {
            return;
        }
        self.unhook(&order);
        self.set_page_list(left);
        self.hook(at, &order);
    }

    /// Put all pages in a new order.
    pub fn reorder(&mut self, order: Vec<Id>) {
        let root = self.tree_root();
        for p in &order {
            self.settle(*p);
        }
        self.edit(root, |d| {
            d.set("Kids", Vec::<Obj>::new());
            d.set("Count", 0);
            for k in INHERITED {
                d.remove(k);
            }
        });
        self.set_page_list(vec![]);
        self.hook(0, &order);
    }

    pub fn rotate_page(&mut self, page: Id, by: i32) {
        let r = (self.rotation(page) + by).rem_euclid(360);
        self.edit(page, |d| {
            d.set("Rotate", r);
        });
    }

    /// Set the visible area, in page space.
    pub fn crop_page(&mut self, page: Id, r: kurbo::Rect) {
        let r = r.abs().intersect(self.media_box(page));
        if r.width() < 1. || r.height() < 1. {
            return;
        }
        self.edit(page, |d| {
            d.set("CropBox", r);
            for k in ["TrimBox", "BleedBox", "ArtBox"] {
                d.remove(k);
            }
        });
    }
    pub fn uncrop_page(&mut self, page: Id) {
        let m = self.media_box(page);
        self.edit(page, |d| {
            d.set("CropBox", m);
        });
    }

    /// Give a page another size (as seen); what is on it is scaled to fit and set in the middle.
    pub fn fit_page(&mut self, page: Id, w: f64, h: f64) {
        let (pw, ph) = self.page_size(page);
        if (pw - w).abs() < 0.5 && (ph - h).abs() < 0.5 {
            return;
        }
        let k = (w / pw).min(h / ph);
        let crop = self.crop_box(page);
        // The page may be turned; its own width is then the height that is seen.
        let (nw, nh) = if self.rotation(page) % 180 != 0 { (h, w) } else { (w, h) };
        let m = kurbo::Affine::translate((nw / 2., nh / 2.)) * kurbo::Affine::scale(k) * kurbo::Affine::translate(-crop.center().to_vec2());
        let mut a = b"q\n".to_vec();
        // Nothing that was cut off before may show again.
        crate::fonts::ins(&mut a, &m.as_coeffs(), "cm");
        crate::fonts::ins(&mut a, &[crop.x0, crop.y0, crop.width(), crop.height()], "re W n");
        let mut v = self.contents(page);
        let (a, b) = (self.add(Stream::new(Dict::new(), &a)), self.add(Stream::new(Dict::new(), b"\nQ\n")));
        v.insert(0, a.into());
        v.push(b.into());
        let area = kurbo::Rect::new(0., 0., nw, nh);
        self.edit(page, |d| {
            d.set("Contents", v);
            d.set("MediaBox", area);
            for k in ["CropBox", "TrimBox", "BleedBox", "ArtBox"] {
                d.remove(k);
            }
        });
        self.move_annots(page, m);
    }

    /// Turn what is on a page by a few degrees around its middle, clockwise as seen. The page itself stays.
    pub fn tilt_page(&mut self, page: Id, degrees: f64) {
        if degrees.abs() < 0.01 {
            return;
        }
        let m = kurbo::Affine::rotate_about(-degrees.to_radians(), self.crop_box(page).center());
        let mut a = b"q\n".to_vec();
        crate::fonts::ins(&mut a, &m.as_coeffs(), "cm");
        let mut v = self.contents(page);
        let (a, b) = (self.add(Stream::new(Dict::new(), &a)), self.add(Stream::new(Dict::new(), b"\nQ\n")));
        v.insert(0, a.into());
        v.push(b.into());
        self.edit(page, |d| {
            d.set("Contents", v);
        });
        self.move_annots(page, m);
    }

    /// Move and scale all annotations of a page.
    pub fn move_annots(&mut self, page: Id, m: kurbo::Affine) {
        fn pairs(doc: &Doc, o: &Obj, m: kurbo::Affine) -> Obj {
            let v = doc.res(o);
            let Some(a) = v.as_arr() else { return o.clone() };
            if a.iter().any(|x| doc.res(x).as_arr().is_some()) {
                return Obj::Arr(a.iter().map(|x| pairs(doc, x, m)).collect());
            }
            let n: Vec<f64> = a.iter().filter_map(|x| doc.res(x).as_f64()).collect();
            Obj::Arr(n.chunks_exact(2).flat_map(|c| {
                let p = m * kurbo::Point::new(c[0], c[1]);
                [Obj::from(p.x), Obj::from(p.y)]
            }).collect())
        }
        for id in self.annot_ids(page) {
            let o = self.get(id);
            let Some(d) = o.as_dict() else { continue };
            let new: Vec<(&str, Obj)> = ["Rect", "QuadPoints", "L", "Vertices", "InkList", "CL"]
                .into_iter()
                .filter_map(|k| Some((k, pairs(self, d.get(k)?, m))))
                .collect();
            self.edit(id, |d| {
                for (k, v) in new {
                    d.set(k, v);
                }
            });
        }
    }

    /// A new empty page.
    pub fn insert_blank(&mut self, at: usize, w: f64, h: f64) -> Id {
        let id = self.add(dict! {
            "Type" => name("Page"),
            "MediaBox" => kurbo::Rect::new(0., 0., w, h),
            "Resources" => Dict::new(),
        });
        self.hook(at, &[id]);
        id
    }

    /// Insert a page object made elsewhere (its dictionary needs no Parent).
    pub fn insert_page(&mut self, at: usize, page: Dict) -> Id {
        let id = self.add(page.with("Type", name("Page")));
        self.hook(at, &[id]);
        id
    }
    pub fn insert_pages(&mut self, at: usize, pages: &[Id]) {
        self.hook(at, pages);
    }

    pub fn duplicate_page(&mut self, page: Id) -> Id {
        let src = self.clone();
        let at = self.page_ids().iter().position(|p| *p == page).map_or(usize::MAX, |i| i + 1);
        let mut d = src.page_dict(page);
        for k in INHERITED {
            let v = src.page_attr(page, k);
            if !v.is_null() {
                d.set(k, v);
            }
        }
        d.remove("Parent");
        d.remove("StructParents");
        // Annotations belong to one page, so they are copied; form fields stay behind.
        let annots: Vec<Obj> = src
            .annot_ids(page)
            .into_iter()
            .filter(|a| !src.get(*a).as_dict().is_some_and(|d| d.is("Subtype", "Widget")))
            .map(|a| {
                let mut o = (*src.get(a)).clone();
                if let Some(d) = o.as_dict_mut() {
                    d.remove("Popup");
                    d.remove("P");
                    d.remove("IRT");
                    d.remove("StructParent");
                }
                Obj::Ref(self.add(o))
            })
            .collect();
        d.remove("Annots");
        if !annots.is_empty() {
            d.set("Annots", annots);
        }
        let id = self.add(d);
        self.hook(at, &[id]);
        id
    }

    /// Bring a page of another document in as a drawing that can be placed anywhere.
    /// Its corner is at 0, 0 and it stands upright, whatever the turn of the page.
    pub fn import_page_form(&mut self, from: &Doc, page: Id) -> Id {
        self.import_page_form_with(&mut Importer::for_pages(from), page)
    }

    /// The same for many pages of one document, which then share their fonts and pictures.
    pub fn import_page_form_with(&mut self, im: &mut Importer, page: Id) -> Id {
        let from = im.from;
        let data = from.page_content(page);
        let res = im.value(self, &Obj::from(from.resources(page)));
        let r = from.crop_box(page);
        let (_, h) = from.page_size(page);
        // `page_matrix` ends with y down; a drawing has y up.
        let m = kurbo::Affine::new([1., 0., 0., -1., 0., h]) * from.page_matrix(page);
        let mut d = dict! {"Type" => name("XObject"), "Subtype" => name("Form"), "BBox" => r, "Matrix" => m, "Resources" => res};
        let own = from.page_dict(page);
        let g = from.key(&own, "Group");
        if !g.is_null() {
            let g = im.value(self, &g);
            d.set("Group", g);
        }
        self.add(Stream::new(d, &data))
    }

    /// The size of a drawing as it stands.
    pub fn form_size(&self, form: Id) -> (f64, f64) {
        let o = self.get(form);
        let Some(s) = o.as_stream() else { return (0., 0.) };
        let b = self.rect(&s.dict, "BBox").unwrap_or_default();
        let m = self.floats(&self.key(&s.dict, "Matrix"));
        let m = if m.len() == 6 { kurbo::Affine::new([m[0], m[1], m[2], m[3], m[4], m[5]]) } else { kurbo::Affine::IDENTITY };
        let r = m.transform_rect_bbox(b);
        (r.width(), r.height())
    }

    /// The same drawing turned against the clock.
    pub fn turned_form(&mut self, form: Id, turn: f64) -> Id {
        let o = self.get(form);
        let Some(s) = o.as_stream() else { return form };
        let b = self.rect(&s.dict, "BBox").unwrap_or_default();
        let m = self.floats(&self.key(&s.dict, "Matrix"));
        let m = if m.len() == 6 { kurbo::Affine::new([m[0], m[1], m[2], m[3], m[4], m[5]]) } else { kurbo::Affine::IDENTITY };
        let r = m.transform_rect_bbox(b);
        let key = name("Fm0");
        let mut res = Dict::new();
        res.set("XObject", dict! {"Fm0" => form});
        let _ = key;
        let d = dict! {
            "Type" => name("XObject"), "Subtype" => name("Form"), "BBox" => r,
            "Matrix" => kurbo::Affine::rotate(turn.to_radians()), "Resources" => res
        };
        self.add(Stream::new(d, b"/Fm0 Do"))
    }

    /// Copy pages of another document into this one. Returns the new pages.
    ///
    /// Links, bookmarks, form fields and layers that belong to the pages come along.
    pub fn import_pages(&mut self, from: &Doc, pages: &[Id], at: usize) -> Vec<Id> {
        self.import(from, pages, at, None)
    }

    /// The same, adding a bookmark with this title over the bookmarks of the other document.
    pub fn import_document(&mut self, from: &Doc, pages: &[Id], at: usize, title: Option<&str>) -> Vec<Id> {
        self.import(from, pages, at, title)
    }

    fn import(&mut self, from: &Doc, pages: &[Id], at: usize, title: Option<&str>) -> Vec<Id> {
        let all = from.page_ids();
        let mut im = Importer::new(from);
        // Everything that leads back into the other document's page tree is cut off.
        for p in all.iter() {
            im.skip.insert(*p);
            let mut up = from.get(*p).as_dict().and_then(|d| d.id("Parent"));
            while let Some(u) = up.filter(|u| im.skip.insert(*u)) {
                up = from.get(u).as_dict().and_then(|d| d.id("Parent"));
            }
        }
        im.skip.insert(from.root());
        let struct_root = from.catalog().as_dict().and_then(|d| d.id("StructTreeRoot"));
        im.skip.extend(struct_root);
        let mut new = vec![];
        let mut first: FxHashMap<Id, Id> = FxHashMap::default();
        for p in pages {
            let n = self.reserve();
            new.push(n);
            if !first.contains_key(p) {
                first.insert(*p, n);
                im.map.insert(*p, n);
            }
        }
        let names = outline::named_dests(from);
        for (p, n) in pages.iter().zip(&new) {
            let mut d = from.page_dict(*p);
            for k in INHERITED {
                let v = from.page_attr(*p, k);
                if !v.is_null() {
                    d.set(k, v);
                }
            }
            for k in ["Parent", "StructParents", "B"] {
                d.remove(k);
            }
            let v = im.value(self, &Obj::Dict(d));
            self.set(*n, v);
        }
        // Links by name become links to the page itself, since the names stay behind.
        for (p, n) in pages.iter().zip(&new) {
            let old = from.annot_ids(*p);
            for o in old {
                let Some(a) = im.map.get(&o).copied() else { continue };
                let src = from.get(o);
                let Some(sd) = src.as_dict() else { continue };
                let dest = outline::target_of(from, sd, &names);
                self.edit(a, |d| {
                    d.set("P", *n);
                    d.remove("StructParent");
                });
                if sd.is("Subtype", "Link")
                    && let Some(Target::Page(mut t)) = dest
                {
                    match first.get(&t.page) {
                        Some(np) => {
                            t.page = *np;
                            let v = t.to_obj();
                            self.edit(a, |d| {
                                d.remove("A");
                                d.set("Dest", v);
                            });
                        }
                        None => {
                            self.edit(a, |d| {
                                d.remove("A");
                                d.remove("Dest");
                            });
                        }
                    }
                }
            }
        }
        self.import_fields(from, &mut im);
        self.import_layers(from, &im);
        self.hook(at, &new);
        // Bookmarks.
        let marks = outline::read(from);
        let mut marks = outline::keep_pages(&marks, &first);
        if let Some(t) = title {
            let top = Outline {
                title: t.to_string(),
                target: new.first().map(|p| Target::Page(Dest { page: *p, view: View::Fit })),
                kids: marks,
                open: false,
                ..Default::default()
            };
            marks = vec![top];
        }
        if !marks.is_empty() {
            let mut cur = outline::read(self);
            cur.extend(marks);
            outline::write(self, &cur);
        }
        new
    }

    /// Bring the form fields behind imported widgets into this document's form.
    fn import_fields(&mut self, from: &Doc, im: &mut Importer<'_>) {
        let cat = from.catalog_dict();
        let form = from.key(&cat, "AcroForm");
        let Some(form) = form.as_dict() else { return };
        let fields = from.key(form, "Fields");
        let tops: Vec<Id> = fields
            .as_arr()
            .unwrap_or(&[])
            .iter()
            .filter_map(Obj::as_ref_id)
            .filter(|i| im.map.contains_key(i))
            .collect();
        if tops.is_empty() {
            return;
        }
        let mut taken: FxHashSet<String> = crate::forms::top_names(self);
        let mut add = vec![];
        for t in tops {
            let n = im.map[&t];
            let o = self.get(n);
            let Some(d) = o.as_dict() else { continue };
            let nm = self.text(d, "T").unwrap_or_default();
            let mut free = nm.clone();
            let mut i = 2;
            while taken.contains(&free) {
                free = format!("{nm} {i}");
                i += 1;
            }
            if free != nm {
                self.edit(n, |d| {
                    d.set("T", text(&free));
                });
            }
            taken.insert(free);
            add.push(Obj::Ref(n));
            // Kids on pages left behind are dropped.
            self.prune_field(n);
        }
        let dr = im.value(self, form.get("DR").unwrap_or(&Obj::Null));
        let id = crate::forms::form_id(self);
        let had = self.get(id);
        let had = had.as_dict().cloned().unwrap_or_default();
        let mut fields = self.key(&had, "Fields").as_arr().unwrap_or(&[]).to_vec();
        fields.extend(add);
        // Fonts named by the other form.
        let mut mine = self.dict_of(&had, "DR");
        if let Some(theirs) = self.res(&dr).as_dict() {
            for (k, v) in theirs.iter() {
                let sub = self.res(v).as_dict().cloned().unwrap_or_default();
                let mut have = self.key(&mine, &k.text()).as_dict().cloned().unwrap_or_default();
                for (n, v) in sub.iter() {
                    if have.get_name(n).is_none() {
                        have.set_name(n.clone(), v.clone());
                    }
                }
                mine.set_name(k.clone(), have);
            }
        }
        let da = form.get("DA").cloned();
        self.edit(id, |d| {
            d.set("Fields", fields);
            d.set("DR", mine);
            if let (None, Some(da)) = (d.get("DA"), da) {
                d.set("DA", da);
            }
        });
    }

    /// Remove kids that no longer exist, and fields left with nothing to show.
    fn prune_field(&mut self, f: Id) -> bool {
        let o = self.get(f);
        let Some(d) = o.as_dict() else { return false };
        let Some(k) = self.key(d, "Kids").as_arr().map(<[Obj]>::to_vec) else {
            return !d.is("Subtype", "Widget") || d.get("P").is_some_and(|p| !self.res(p).is_null());
        };
        let keep: Vec<Obj> =
            k.iter().filter(|k| k.as_ref_id().is_some_and(|i| self.prune_field(i))).cloned().collect();
        let any = !keep.is_empty();
        self.edit(f, |d| {
            d.set("Kids", keep);
        });
        any
    }

    fn import_layers(&mut self, from: &Doc, im: &Importer<'_>) {
        let cat = from.catalog_dict();
        let props = from.key(&cat, "OCProperties");
        let Some(p) = props.as_dict() else { return };
        let ids = |k: &Obj| -> Vec<Obj> {
            from.res(k)
                .as_arr()
                .unwrap_or(&[])
                .iter()
                .filter_map(Obj::as_ref_id)
                .filter_map(|i| im.map.get(&i).copied())
                .map(Obj::Ref)
                .collect()
        };
        let new = ids(p.get("OCGs").unwrap_or(&Obj::Null));
        if new.is_empty() {
            return;
        }
        let d = from.dict_of(p, "D");
        let off = ids(d.get("OFF").unwrap_or(&Obj::Null));
        let root = self.root();
        let mut mine = self.dict_of(&self.catalog_dict(), "OCProperties");
        let mut all = self.key(&mine, "OCGs").as_arr().unwrap_or(&[]).to_vec();
        all.extend(new.iter().cloned());
        let mut cfg = self.dict_of(&mine, "D");
        for (k, add) in [("Order", new), ("OFF", off)] {
            let mut v = self.key(&cfg, k).as_arr().unwrap_or(&[]).to_vec();
            v.extend(add);
            cfg.set(k, v);
        }
        mine.set("OCGs", all);
        mine.set("D", cfg);
        self.edit(root, |d| {
            d.set("OCProperties", mine);
        });
    }

    /// A new document with only these pages.
    pub fn extract(&self, pages: &[Id]) -> Doc {
        let mut d = Doc::blank();
        // Only what these pages show, not everything that some program listed for all of them.
        let mut from = self.clone();
        crate::optimize::lean(&mut from, pages);
        d.import_pages(&from, pages, 0);
        let info = self.dict_of(&self.trailer, "Info");
        if !info.is_empty() {
            let v = Importer::new(self).value(&mut d, &Obj::Dict(info));
            let i = d.add(v);
            d.set_trailer("Info", i);
        }
        d
    }

    /// Swap what is printed on a page for that of a page of another document, keeping the
    /// comments, links and form fields that lie on it.
    pub fn replace_page(&mut self, page: Id, from: &Doc, with: Id) {
        let mut im = Importer::new(from);
        im.skip.extend(from.page_ids().iter().copied());
        let mut d = self.page_dict(page);
        for k in ["Contents", "Resources", "MediaBox", "CropBox", "Rotate", "Group"] {
            let v = if INHERITED.contains(&k) {
                from.page_attr(with, k)
            } else {
                from.page_dict(with).get(k).cloned().unwrap_or_default()
            };
            d.remove(k);
            if !v.is_null() {
                let v = im.value(self, &v);
                d.set(k, v);
            }
        }
        d.remove("Thumb");
        self.set(page, d);
        self.import_layers(from, &im);
    }
}

/// Read `1-3, 8, 12-` as page numbers counted from 0.
pub fn read_pages(t: &str, n: usize) -> Result<Vec<usize>, String> {
    let mut out = vec![];
    for part in t.split([',', ';', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        let one = |x: &str, or: usize| -> Result<usize, String> {
            if x.is_empty() {
                return Ok(or);
            }
            let k: usize = x.parse().map_err(|_| format!("“{part}” is not a page number."))?;
            if k == 0 || k > n { Err(format!("There is no page {k}. The last one is {n}.")) } else { Ok(k) }
        };
        match part.split_once(['-', '–']) {
            Some((a, b)) => {
                let (a, b) = (one(a, 1)?, one(b, n)?);
                // Backwards is allowed, to turn a pile around.
                if a <= b { out.extend(a - 1..b) } else { out.extend((b - 1..a).rev()) }
            }
            None => out.push(one(part, 1)? - 1),
        }
    }
    if out.is_empty() { Err("Type the pages, such as 1-3, 8.".into()) } else { Ok(out) }
}
/// The opposite: page numbers from 0 as `1-3, 8`.
pub fn show_pages(v: &[usize]) -> String {
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j + 1 < v.len() && v[j + 1] == v[j] + 1 {
            j += 1;
        }
        out.push(if j > i { format!("{}-{}", v[i] + 1, v[j] + 1) } else { (v[i] + 1).to_string() });
        i = j + 1;
    }
    out.join(", ")
}

/// How to cut a document into parts.
#[derive(Clone, Debug, PartialEq)]
pub enum Split {
    /// So many pages in each part.
    Every(usize),
    /// A new part begins at each of these page positions.
    At(Vec<usize>),
    /// Parts no larger than about this many bytes.
    Size(usize),
    /// A part for each top-level bookmark.
    Bookmarks,
}

/// Cut a document into parts, each with a suggested name.
pub fn split(doc: &Doc, how: &Split) -> Vec<(String, Vec<Id>)> {
    let pages = doc.page_ids();
    let n = pages.len();
    let mut starts: Vec<(usize, Option<String>)> = match how {
        Split::Every(k) => (0..n).step_by((*k).max(1)).map(|i| (i, None)).collect(),
        Split::At(v) => std::iter::once(0).chain(v.iter().copied()).map(|i| (i, None)).collect(),
        Split::Size(max) => {
            let mut v = vec![(0, None)];
            // Each part will carry only what its pages show.
            let mut lean = doc.clone();
            crate::optimize::lean(&mut lean, &pages);
            let doc = &lean;
            let mut seen: FxHashSet<Id> = FxHashSet::default();
            let mut sum = 0;
            for (i, p) in pages.iter().enumerate() {
                let mut add = page_weight(doc, *p, &mut seen);
                if sum + add > *max && i > v.last().map_or(0, |x| x.0) {
                    v.push((i, None));
                    seen.clear();
                    sum = 0;
                    add = page_weight(doc, *p, &mut seen);
                }
                sum += add;
            }
            v
        }
        Split::Bookmarks => {
            let at: FxHashMap<Id, usize> = pages.iter().enumerate().map(|(i, p)| (*p, i)).collect();
            outline::read(doc)
                .iter()
                .filter_map(|o| match &o.target {
                    Some(Target::Page(d)) => Some((*at.get(&d.page)?, Some(o.title.clone()))),
                    _ => None,
                })
                .collect()
        }
    };
    starts.sort_by_key(|s| s.0);
    starts.dedup_by_key(|s| s.0);
    starts.retain(|s| s.0 < n);
    if starts.first().is_none_or(|s| s.0 > 0) {
        starts.insert(0, (0, None));
    }
    let ends: Vec<usize> = starts.iter().skip(1).map(|s| s.0).chain([n]).collect();
    starts
        .into_iter()
        .zip(ends)
        .map(|((a, t), b)| {
            let nm = t.unwrap_or_else(|| {
                if b == a + 1 { format!("page {}", a + 1) } else { format!("pages {}-{b}", a + 1) }
            });
            (nm, pages[a..b].to_vec())
        })
        .collect()
}

fn page_weight(doc: &Doc, page: Id, seen: &mut FxHashSet<Id>) -> usize {
    let mut sum = 0;
    let mut stack = vec![page];
    let mut d = doc.page_dict(page);
    d.remove("Parent");
    let push = |o: &Obj, stack: &mut Vec<Id>| o.refs(&mut |i| stack.push(i));
    push(&Obj::Dict(d), &mut stack);
    push(&doc.page_attr(page, "Resources"), &mut stack);
    while let Some(i) = stack.pop() {
        if !seen.insert(i) {
            continue;
        }
        let o = doc.get_once(i);
        if i != page && o.as_dict().is_some_and(|d| d.is("Type", "Page") || d.is("Type", "Pages")) {
            continue;
        }
        sum += 60 + o.as_stream().map_or(0, |s| s.data.len());
        if i != page {
            push(&o, &mut stack);
        }
    }
    sum
}

/// Put the pages of several documents one after another.
pub fn combine(parts: &[(Arc<Doc>, Vec<Id>, String)], bookmarks: bool) -> Doc {
    let mut out = Doc::blank();
    for (d, pages, title) in parts {
        let at = out.page_count();
        out.import_document(d, pages, at, bookmarks.then_some(title.as_str()));
    }
    out
}

/// Weave fronts and backs that were scanned separately.
pub fn interleave(fronts: &[Id], backs: &[Id], backs_reversed: bool) -> Vec<Id> {
    let backs: Vec<Id> =
        if backs_reversed { backs.iter().rev().copied().collect() } else { backs.to_vec() };
    let n = fronts.len().max(backs.len());
    (0..n).flat_map(|i| fronts.get(i).copied().into_iter().chain(backs.get(i).copied())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annots::{Annot, Kind};
    use crate::render::Painter;
    fn words(d: &Doc) -> Vec<String> {
        let mut p = Painter::new();
        d.page_ids().iter().map(|i| p.text(d, *i, &Default::default()).0.plain().trim().to_string()).collect()
    }
    fn book(n: usize, stem: &str) -> Doc {
        let mut d = Doc::blank();
        for i in 0..n {
            let mut p = crate::draw::Pen::new();
            p.say(&mut d, &format!("{stem}{}", i + 1), &crate::fonts::Font::SANS, 20., 20., 40.);
            let c = d.add(Stream::new(Dict::new(), &p.out));
            d.insert_page(i, dict! {"MediaBox" => kurbo::Rect::new(0., 0., 200., 100.), "Resources" => p.resources(), "Contents" => c});
        }
        d
    }
    #[test]
    fn straight_again() {
        // A bar that rises to the right by 5 degrees lies flat after turning the page clockwise by as much.
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 200., 100.);
        d.set_page_content(p, b"q 0.99619 0.08716 -0.08716 0.99619 100 50 cm -60 -2 120 4 re f Q");
        let rows = |d: &Doc| {
            let t = Painter::new().whole(d, p, 1., &Default::default());
            t.rgba.chunks_exact(t.w * 4).filter(|r| r.chunks_exact(4).any(|c| c[0] < 128)).count()
        };
        assert!(rows(&d) > 11);
        d.tilt_page(p, 5.);
        assert!(rows(&d) <= 5, "{}", rows(&d));
    }

    #[test]
    fn page_work() {
        let mut d = book(100, "a");
        let v = d.page_ids();
        // A link to page 50, and a bookmark.
        d.add_annot(v[0], &Annot {
            kind: Kind::Link, rect: kurbo::Rect::new(0., 0., 50., 20.),
            target: Some(Target::Page(Dest { page: v[49], view: View::Fit })), ..Default::default()
        });
        outline::write(&mut d, &[Outline { title: "Half way".into(), target: Some(Target::Page(Dest { page: v[49], view: View::Fit })), ..Default::default() }]);
        d.delete_pages(&v[1..40]);
        assert_eq!(d.page_count(), 61);
        d.move_pages(&v[49..51], 0);
        let e = Doc::open(d.to_bytes(&Default::default()), "").unwrap();
        let w = words(&e);
        assert_eq!(w[..4], ["a50", "a51", "a1", "a41"]);
        assert_eq!(w.len(), 61);
        // Bring pages into another document, with the link between them.
        let mut f = book(3, "b");
        let ids = e.page_ids();
        f.import_pages(&e, &[ids[2], ids[0]], 1);
        assert_eq!(words(&f), ["b1", "a1", "a50", "b2", "b3"]);
        let g = Doc::open(f.to_bytes(&SaveOptions { rewrite: true, ..Default::default() }), "").unwrap();
        let p = g.page_ids();
        let l = &g.annots(p[1])[0];
        assert_eq!(l.target, Some(Target::Page(Dest { page: p[2], view: View::Fit })));
        assert!(matches!(&outline::read(&g)[0].target, Some(Target::Page(t)) if t.page == p[2]));
        assert_eq!(words(&g.extract(&[p[4], p[0]])), ["b3", "b1"]);
        let parts = split(&g, &Split::Every(2));
        assert_eq!(parts.iter().map(|p| p.1.len()).collect::<Vec<_>>(), [2, 2, 1]);
        let mut h = g.clone();
        h.reorder(p.iter().rev().copied().collect());
        h.rotate_page(p[0], -90);
        let i = Doc::open(h.to_bytes(&Default::default()), "").unwrap();
        assert_eq!(words(&i), ["b3", "b2", "a50", "a1", "b1"]);
        assert_eq!(i.page_size(i.page_ids()[4]), (100., 200.));
        let c = combine(&[(Arc::new(g.clone()), p.to_vec(), "One".into()), (Arc::new(i.clone()), i.page_ids()[..1].to_vec(), "Two".into())], true);
        assert_eq!(c.page_count(), 6);
        assert_eq!(outline::read(&c).iter().map(|o| o.title.clone()).collect::<Vec<_>>(), ["One", "Two"]);
    }
    use crate::SaveOptions;
}
