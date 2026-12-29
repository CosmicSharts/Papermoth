//! One open document: its state, its history, and what has been read from it.

use crate::act::{Act, Sel};
use crate::command::Panel;
use crate::popup::NoteBox;
use crate::service::{Job, Service, fresh};
use crate::view::{Spot, View};
use papermoth_core::annots::Annot;
use papermoth_core::content::Scene;
use papermoth_core::forms::Form;
use papermoth_core::outline::{self, Outline};
use papermoth_core::search::{Folded, Query};
use papermoth_core::text::PageText;
use papermoth_core::{Doc, Id, Obj};
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

/// Which pages a change shows on.
#[derive(Clone, Debug, PartialEq)]
pub enum Touch {
    None,
    Pages(Vec<Id>),
    /// Pages whose size or turn changed too.
    Shape(Vec<Id>),
    /// Pages came, went or moved, but look the same.
    Order,
    All,
}
impl From<Id> for Touch {
    fn from(p: Id) -> Self {
        Touch::Pages(vec![p])
    }
}

/// A step in the history: the state before it.
pub struct Step {
    pub name: String,
    pub doc: Doc,
    pub touch: Touch,
    pub spot: Spot,
    pub when: i64,
    /// Steps with the same number run into one, as when a box is nudged several times.
    pub merge: u64,
}

/// A picture that stays over a page until the page itself has been drawn again.
pub struct Ghost {
    pub page: Id,
    pub rev: u64,
    pub tex: egui::TextureHandle,
    pub rect: kurbo::Rect,
    pub back: Vec<egui::Shape>,
    pub seen: kurbo::Affine,
}

type Hits = Arc<Vec<Range<usize>>>;

/// Looking for a hit page after page, in as many frames as it takes.
#[derive(Clone, Copy, Debug)]
pub struct Seek {
    /// The page it began with, and how many have been looked at since.
    pub from: usize,
    pub done: usize,
    /// Which hit of a page to stop at.
    pub nth: usize,
    pub on: bool,
    /// The page that was in sight: who has gone elsewhere since is not taken away again.
    pub here: usize,
}
/// Words before a hit, the hit, and words after it.
pub type Around = Arc<Vec<(String, String, String)>>;

#[derive(Default)]
pub struct Find {
    pub words: String,
    pub whole: bool,
    pub case: bool,
    /// How often the words occur on each page, for the state it was counted in.
    pub hits: Vec<(usize, usize)>,
    pub total: usize,
    /// What was counted: the words, the order of the pages, and how many texts had come in. And whether that
    /// was all of them.
    counted: (Query, u64, u64),
    pub all: bool,
    counts: FxHashMap<Id, (u64, u32)>,
    came: u64,
    /// The words around the hits, for pages in the list.
    around: FxHashMap<Id, (u64, Around)>,
    /// The hit that is shown now: page and place.
    pub at: Option<(usize, Range<usize>)>,
    /// The next one is still being looked for.
    pub seek: Option<Seek>,
    /// Pages looked through so far.
    pub ready: usize,
    /// The keyboard goes to the field on the toolbar, or to the one in the panel.
    pub focus: bool,
    pub panel_focus: bool,
    pub missed: bool,
    pub open: bool,
    /// Places on pages that have been shown.
    places: FxHashMap<Id, (u64, Query, Hits)>,
}
impl Find {
    /// Where the words stand on a page.
    pub fn on_page(&mut self, page: Id, rev: u64, t: &PageText) -> Hits {
        let q = self.query();
        if let Some(h) = self.places.get(&page).filter(|h| h.0 == rev && h.1 == q) {
            return h.2.clone();
        }
        let v: Hits = Arc::new(papermoth_core::search::find(t, &q));
        if self.places.len() > 400 {
            self.places.clear();
        }
        self.places.insert(page, (rev, q, v.clone()));
        v
    }
    pub fn query(&self) -> Query {
        Query { words: self.words.clone(), whole: self.whole, case: self.case, exact: false }
    }
}

pub struct Tab {
    pub id: u64,
    pub doc: Doc,
    pub name: String,
    pub path: Option<PathBuf>,
    pub password: String,
    /// The state that is on disk.
    saved: u64,
    /// Written once since opening: a copy of the file as it was has been kept.
    pub kept: bool,
    pub undo: Vec<Step>,
    pub redo: Vec<Step>,
    base: u64,
    revs: FxHashMap<Id, u64>,
    pub shape: u64,
    sizes: (u64, Arc<Vec<(f32, f32)>>),
    pub text: FxHashMap<Id, (u64, Arc<PageText>, Arc<Scene>)>,
    pub folded: FxHashMap<Id, (u64, Arc<Folded>)>,
    notes: FxHashMap<Id, (u64, Arc<Vec<Annot>>)>,
    form: Option<(u64, Arc<Form>)>,
    outline: (u64, Arc<Vec<Outline>>),
    /// Changed by everything that may touch the bookmarks.
    marked: u64,
    /// The bookmarks as lines, as shown last.
    pub mark_lines: crate::panels::MarkLines,
    labels: (u64, Option<Arc<Vec<String>>>),
    place: (u64, Arc<FxHashMap<Id, usize>>),
    pub layers: Arc<FxHashMap<Id, bool>>,
    pub off: Arc<FxHashSet<Id>>,
    pub layer_list: (u64, Arc<Vec<papermoth_core::info::Layer>>),
    pub views: Vec<View>,
    pub focus: usize,
    pub act: Act,
    pub sel: Sel,
    /// What is chosen of the page itself, as it was before it was moved.
    pub held: Option<Box<crate::content_edit::Held>>,
    pub ghosts: Vec<Ghost>,
    pub popup: Option<NoteBox>,
    pub find: Find,
    pub panel: Option<Panel>,
    pub list: bool,
    /// Pages chosen in the thumbnails.
    pub picked: std::collections::BTreeSet<usize>,
    pub pick_from: usize,
    pub thumb_goto: Option<usize>,
    /// Comments hidden for now.
    pub hide_notes: bool,
    pub index: bool,
    /// The text of every page is there as it is now.
    indexed: bool,
    /// The size on disk.
    pub bytes: usize,
    /// How the file looked from outside the last time.
    pub disk: Option<crate::watch::Stamp>,
    /// Another program has changed the file, and this is not its new version.
    pub outside: bool,
    /// It is being written now; what has to wait for that comes after it.
    pub saving: bool,
    pub after_save: Vec<crate::service::After>,
    pub opened: web_time::Instant,
    /// Rows of the comments list, as last sorted.
    pub list_rows: crate::panels::Rows,
    pub reading: Option<crate::speak::Reading>,
    pub signs: crate::signing::Checked,
    /// Lines above the pages that were closed.
    pub hushed: FxHashSet<&'static str>,
    /// How the pages stood before the full screen.
    pub in_window: Option<(crate::view::Mode, crate::view::Zoom)>,
    /// Whether the pages are only pictures; `None`: not looked at yet.
    pub scan: Option<bool>,
    /// How many places are marked for redaction, and for which state that was counted.
    pub marks: (u64, usize),
    pub dirty_backup: u64,
    /// The field that was written in last.
    pub last_field: Option<Id>,
    /// A page shown without the part that is being changed: its state and the document to draw.
    lifted: Option<(Id, u64, Doc)>,
    items: Option<(Id, u64, Arc<Scene>)>,
}

impl Tab {
    pub fn new(doc: Doc, name: &str, path: Option<PathBuf>, view: View) -> Self {
        let rev = doc.rev();
        let bytes = doc.file().as_ref().len();
        let mut t = Self {
            id: fresh(),
            doc,
            name: name.into(),
            path,
            password: String::new(),
            saved: rev,
            kept: false,
            undo: vec![],
            redo: vec![],
            base: fresh(),
            revs: Default::default(),
            shape: fresh(),
            sizes: Default::default(),
            text: Default::default(),
            folded: Default::default(),
            notes: Default::default(),
            form: None,
            outline: Default::default(),
            marked: fresh(),
            mark_lines: Default::default(),
            labels: Default::default(),
            place: Default::default(),
            layers: Default::default(),
            off: Default::default(),
            layer_list: Default::default(),
            views: vec![view],
            focus: 0,
            act: Act::Idle,
            sel: Sel::None,
            ghosts: vec![],
            popup: None,
            find: Find::default(),
            panel: None,
            list: false,
            picked: Default::default(),
            pick_from: 0,
            thumb_goto: None,
            hide_notes: false,
            index: false,
            indexed: false,
            bytes,
            disk: None,
            outside: false,
            saving: false,
            after_save: vec![],
            opened: web_time::Instant::now(),
            list_rows: Default::default(),
            reading: None,
            signs: Default::default(),
            hushed: Default::default(),
            in_window: None,
            scan: None,
            marks: (0, 0),
            dirty_backup: 0,
            last_field: None,
            lifted: None,
            items: None,
            held: None,
        };
        t.relayer();
        t
    }

    pub fn view(&mut self) -> &mut View {
        let i = self.focus.min(self.views.len() - 1);
        &mut self.views[i]
    }
    pub fn page(&self) -> usize {
        self.views[self.focus.min(self.views.len() - 1)].page
    }
    pub fn page_id(&self, i: usize) -> Id {
        self.doc.page_ids().get(i).copied().unwrap_or_default()
    }
    pub fn is_dirty(&self) -> bool {
        self.doc.rev() != self.saved
    }
    /// The present state is now on disk.
    pub fn mark_saved(&mut self) {
        self.saved = self.doc.rev();
    }
    /// Put the document in place as it was read again from disk, without steps to undo.
    pub fn reload(&mut self, d: Doc) {
        self.doc = d;
        self.undo.clear();
        self.redo.clear();
        self.touch(&Touch::All);
        self.act = Act::Idle;
        self.lifted = None;
        self.sel = Sel::None;
        self.popup = None;
        self.ghosts.clear();
        self.relayer();
    }
    /// Take the version that is on disk now. One step back leads to how it was; a file that is
    /// written again and again leaves only one such step.
    pub fn renew(&mut self, name: &str, d: Doc) {
        self.undo.retain(|s| s.name != name);
        self.change(name, Touch::All, |x| *x = d);
        self.mark_saved();
        self.bytes = self.doc.file().as_ref().len();
        self.outside = false;
        self.scan = None;
        self.act = Act::Idle;
        self.lifted = None;
        self.sel = Sel::None;
        self.popup = None;
        self.picked.clear();
        self.ghosts.clear();
        self.relayer();
    }
    /// A new document that has never been saved counts as changed.
    pub fn mark_new(&mut self) {
        self.saved = 0;
    }

    /// The state of a page's looks.
    pub fn rev(&self, page: Id) -> u64 {
        self.revs.get(&page).copied().unwrap_or(0).max(self.base)
    }
    pub fn touch(&mut self, t: &Touch) {
        self.indexed = false;
        if !matches!(t, Touch::Pages(_)) {
            self.marked = fresh();
        }
        match t {
            Touch::None => {}
            Touch::Pages(v) | Touch::Shape(v) => {
                let r = fresh();
                for p in v {
                    self.revs.insert(*p, r);
                }
                if matches!(t, Touch::Shape(_)) {
                    self.shape = fresh();
                }
            }
            Touch::Order => self.shape = fresh(),
            Touch::All => {
                self.base = fresh();
                self.shape = fresh();
            }
        }
    }

    /// Change the document as one step that can be taken back.
    pub fn change<R>(&mut self, name: &str, touch: impl Into<Touch>, f: impl FnOnce(&mut Doc) -> R) -> R {
        self.change_as(name, touch, 0, f)
    }
    pub fn change_as<R>(&mut self, name: &str, touch: impl Into<Touch>, merge: u64, f: impl FnOnce(&mut Doc) -> R) -> R {
        let touch = touch.into();
        let before = self.doc.clone();
        let r = f(&mut self.doc);
        if self.doc.rev() == before.rev() {
            return r;
        }
        self.touch(&touch);
        self.redo.clear();
        let now = papermoth_core::unix_time();
        if let Some(s) = self.undo.last_mut()
            && merge != 0
            && s.merge == merge
            && now - s.when < 3
            && before.rev() != self.saved
        {
            s.when = now;
            if s.touch != touch {
                s.touch = Touch::All;
            }
            return r;
        }
        let spot = self.view().spot();
        self.undo.push(Step { name: name.into(), doc: before, touch, spot, when: now, merge });
        // Each step is small, but not for ever.
        if self.undo.len() > 400 {
            self.undo.remove(0);
        }
        r
    }
    pub fn step_back(&mut self) -> Option<String> {
        let s = self.undo.pop()?;
        Some(self.swap(s, true))
    }
    pub fn step_on(&mut self) -> Option<String> {
        let s = self.redo.pop()?;
        Some(self.swap(s, false))
    }
    fn swap(&mut self, s: Step, back: bool) -> String {
        let now = std::mem::replace(&mut self.doc, s.doc);
        self.touch(&s.touch);
        let spot = self.view().spot();
        let other = Step { name: s.name.clone(), doc: now, touch: s.touch, spot, when: s.when, merge: 0 };
        if back { &mut self.redo } else { &mut self.undo }.push(other);
        self.act = Act::Idle;
        self.lifted = None;
        self.popup = None;
        // What was moved stays chosen on the way back.
        if self.held.as_ref().is_none_or(|k| k.moved_in(self.doc.rev()).is_none()) {
            self.sel.check(&self.doc);
        }
        self.picked.clear();
        self.relayer();
        // Show where it happened, if that is out of sight.
        let v = self.view();
        if back && !v.shows(&s.spot) {
            v.go(s.spot, false);
        }
        s.name
    }

    /// Put a value into a field, with everything that is worked out from it, as one step.
    pub fn fill(&mut self, i: usize, value: Vec<String>) {
        let mut form = (*self.form()).clone();
        let before = self.doc.clone();
        let done = self.doc.fill(&mut form, i, value);
        let mut pages: Vec<Id> = done.iter().flat_map(|f| form.fields[*f].widgets.iter().map(|w| w.page)).collect();
        pages.sort_unstable();
        pages.dedup();
        let after = std::mem::replace(&mut self.doc, before);
        self.change("Fill In", Touch::Pages(pages), |d| *d = after);
        self.put_form(form);
    }

    pub fn open_popup(&mut self, page: Id, id: Id, write: bool) {
        let text = self.note(page, id).map_or(String::new(), |a| a.contents);
        self.popup = Some(NoteBox::new(page, id, text, write));
    }

    /// Page sizes as seen, in points.
    pub fn sizes(&mut self) -> Arc<Vec<(f32, f32)>> {
        if self.sizes.0 != self.shape {
            let ids = self.doc.page_ids();
            let v = ids
                .iter()
                .map(|i| {
                    let (w, h) = self.doc.page_size(*i);
                    (w.clamp(1., 1e6) as f32, h.clamp(1., 1e6) as f32)
                })
                .collect();
            self.sizes = (self.shape, Arc::new(v));
        }
        self.sizes.1.clone()
    }
    /// The number of each page by its identifier.
    pub fn places(&mut self) -> Arc<FxHashMap<Id, usize>> {
        if self.place.0 != self.shape {
            let m = self.doc.page_ids().iter().enumerate().map(|(i, p)| (*p, i)).collect();
            self.place = (self.shape, Arc::new(m));
        }
        self.place.1.clone()
    }
    pub fn labels(&mut self) -> Option<Arc<Vec<String>>> {
        if self.labels.0 != self.shape {
            self.labels = (self.shape, self.doc.page_labels().map(Arc::new));
        }
        self.labels.1.clone()
    }
    /// What a page is called: its label if it has one, or its number.
    pub fn page_name(&mut self, i: usize) -> String {
        self.labels().and_then(|l| l.get(i).cloned()).filter(|l| !l.is_empty()).unwrap_or_else(|| (i + 1).to_string())
    }

    pub fn notes(&mut self, page: Id) -> Arc<Vec<Annot>> {
        let rev = self.rev(page);
        if let Some(n) = self.notes.get(&page).filter(|n| n.0 == rev) {
            return n.1.clone();
        }
        let v = Arc::new(self.doc.annots(page));
        self.notes.insert(page, (rev, v.clone()));
        v
    }
    pub fn note(&mut self, page: Id, id: Id) -> Option<Annot> {
        self.notes(page).iter().find(|a| a.id == id).cloned()
    }

    pub fn form(&mut self) -> Arc<Form> {
        let rev = self.doc.rev();
        if let Some(f) = self.form.as_ref().filter(|f| f.0 == rev) {
            return f.1.clone();
        }
        let f = Arc::new(if self.doc.has_form() { self.doc.form() } else { Form::default() });
        self.form = Some((rev, f.clone()));
        f
    }
    /// The form as changed together with the document, to save reading it again.
    pub fn put_form(&mut self, f: Form) {
        self.form = Some((self.doc.rev(), Arc::new(f)));
    }

    pub fn outline(&mut self) -> &Arc<Vec<Outline>> {
        if self.outline.0 != self.marked {
            let mut v = outline::read(&self.doc);
            keep_open(&mut v, &self.outline.1);
            self.outline = (self.marked, Arc::new(v));
        }
        &self.outline.1
    }
    pub fn put_outline(&mut self, v: Vec<Outline>) {
        self.outline = (self.marked, Arc::new(v));
    }
    pub fn names(&self) -> Arc<FxHashMap<Vec<u8>, Obj>> {
        outline::named_dests(&self.doc)
    }

    /// Work out again which layers are hidden.
    pub fn relayer(&mut self) {
        self.off = Arc::new(self.doc.layers_off(&self.layers));
        self.layer_list = (self.doc.rev(), Arc::new(self.doc.layers()));
    }
    pub fn set_layer(&mut self, id: Id, on: bool) {
        Arc::make_mut(&mut self.layers).insert(id, on);
        self.relayer();
        self.base = fresh();
        self.indexed = false;
    }

    /// Show a page from another document while part of it is being changed.
    pub fn lift(&mut self, page: Id, d: Doc) {
        self.lifted = Some((page, fresh(), d));
    }
    pub fn unlift(&mut self) {
        self.lifted = None;
    }
    /// The state and the document to draw a page from.
    pub fn drawn(&self, page: Id) -> (u64, &Doc) {
        match &self.lifted {
            Some((p, r, d)) if *p == page => (*r, d),
            _ => (self.rev(page), &self.doc),
        }
    }
    /// Everything a page draws, pictures and shapes included.
    pub fn items_now(&mut self, s: &mut Service, page: Id) -> Arc<Scene> {
        let rev = self.rev(page);
        if let Some(i) = self.items.as_ref().filter(|i| i.0 == page && i.1 == rev) {
            return i.2.clone();
        }
        let c = Arc::new(s.painter.scene(&self.doc, page, true, &self.off));
        self.items = Some((page, rev, c.clone()));
        c
    }

    pub fn has_text(&self, page: Id) -> Option<&(u64, Arc<PageText>, Arc<Scene>)> {
        let rev = self.rev(page);
        self.text.get(&page).filter(|t| t.0 == rev)
    }
    /// The text of a page now, even if it has to be read first.
    pub fn text_now(&mut self, s: &mut Service, page: Id) -> (Arc<PageText>, Arc<Scene>) {
        if let Some(t) = self.has_text(page) {
            return (t.1.clone(), t.2.clone());
        }
        let (t, c) = s.painter.text(&self.doc, page, &self.off);
        let v = (self.rev(page), Arc::new(t), Arc::new(c));
        self.put_text(page, v.clone());
        (v.1, v.2)
    }
    pub fn put_text(&mut self, page: Id, v: (u64, Arc<PageText>, Arc<Scene>)) {
        // Text of pages passed long ago can be read again when needed.
        if self.text.len() > 80 {
            let near: FxHashSet<Id> = self.views.iter().flat_map(|v| v.seen.iter().map(|p| p.id)).collect();
            self.text.retain(|k, _| near.contains(k));
        }
        self.text.insert(page, v);
    }

    /// Jobs to fill the search index, nearest pages first.
    pub fn index_jobs(&mut self, out: &mut Vec<(i32, Job)>, max: usize) {
        if !self.index || self.indexed {
            return;
        }
        let ids = self.doc.page_ids();
        let here = self.page();
        let mut n = 0;
        for d in 0..ids.len() {
            // From here to the end, then from the start.
            let i = (here + d) % ids.len();
            let (p, rev) = (ids[i], self.rev(ids[i]));
            if self.folded.get(&p).is_none_or(|f| f.0 != rev) {
                out.push((-1000 - d.min(1 << 20) as i32, Job::Index { tab: self.id, page: p, rev, doc: self.doc.clone(), off: self.off.clone() }));
                n += 1;
                if n >= max {
                    break;
                }
            }
        }
        self.indexed = n == 0;
    }

    /// The text of a page for searching has come in.
    pub fn put_folded(&mut self, page: Id, rev: u64, f: Arc<Folded>) {
        self.folded.insert(page, (rev, f));
        self.find.came += 1;
    }
    /// Whether the words are to be counted at all.
    pub fn searching(&self) -> bool {
        self.find.open && !self.find.words.trim().is_empty() || self.index || self.panel == Some(Panel::Search)
    }

    /// Count the words sought on the pages that have been read. The window does not wait for a long document:
    /// it takes a few frames, and the answer is `false` as long as there are more to count.
    pub fn count_hits(&mut self) -> bool {
        let q = self.find.query();
        let f = &mut self.find;
        if f.all && f.counted.1 == self.shape && f.counted.2 == f.came && f.counted.0 == q {
            return true;
        }
        if f.counted.0 != q {
            f.counts.clear();
            f.around.clear();
        }
        let none = q.words.trim().is_empty();
        let start = web_time::Instant::now();
        let mut hits = vec![];
        let (mut total, mut ready, mut all) = (0, 0, true);
        for (i, p) in self.doc.page_ids().iter().enumerate() {
            let Some((rev, t)) = self.folded.get(p) else { continue };
            let n = match f.counts.get(p) {
                _ if none => 0,
                Some((r, n)) if r == rev => *n as usize,
                _ if start.elapsed().as_millis() > 8 => {
                    all = false;
                    continue;
                }
                _ => {
                    let n = t.count(&q);
                    f.counts.insert(*p, (*rev, n as u32));
                    n
                }
            };
            ready += 1;
            if n > 0 {
                hits.push((i, n));
                total += n;
            }
        }
        (f.hits, f.total, f.ready, f.all) = (hits, total, ready, all);
        f.counted = (q, self.shape, f.came);
        all
    }
    /// The words around the hits of a page, for the list.
    pub fn around(&mut self, page: usize) -> Around {
        let id = self.page_id(page);
        let Some((rev, t)) = self.folded.get(&id) else { return Default::default() };
        if let Some(a) = self.find.around.get(&id).filter(|a| a.0 == *rev) {
            return a.1.clone();
        }
        let v = Arc::new(t.snippets(&self.find.query(), LISTED));
        if self.find.around.len() > 300 {
            self.find.around.clear();
        }
        self.find.around.insert(id, (*rev, v.clone()));
        v
    }
}
/// No more hits than this are listed for one page.
pub const LISTED: usize = 200;

/// Keep branches open that were open before.
fn keep_open(new: &mut [Outline], old: &[Outline]) {
    let mut by: Option<FxHashMap<Id, usize>> = None;
    for (i, n) in new.iter_mut().enumerate() {
        // Mostly each of them is where it was.
        let o = old.get(i).filter(|o| o.id.is_some() && o.id == n.id);
        let o = o.or_else(|| {
            let m = by.get_or_insert_with(|| old.iter().enumerate().filter_map(|(i, o)| Some((o.id?, i))).collect());
            n.id.and_then(|id| m.get(&id)).map(|i| &old[*i])
        });
        let o = o.or_else(|| old.get(i).filter(|o| o.title == n.title));
        if let Some(o) = o {
            n.open = o.open;
            keep_open(&mut n.kids, &o.kids);
        }
    }
}
