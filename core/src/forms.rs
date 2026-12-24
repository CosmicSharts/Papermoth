//! Form fields: reading, filling, formatting, adding up, drawing and making them.

use crate::annots::{color_of, read_da};
use crate::doc::Doc;
use crate::draw::{Pen, Rgb};
use crate::fonts::{Align, Font, Laid, Std, StdFont, ins, shape_line};
use crate::obj::*;
use crate::script_calc as calc;
use kurbo::{Affine, Point, Rect};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum FieldKind {
    Text,
    Check,
    Radio,
    Button,
    Combo,
    List,
    Sign,
}

impl FieldKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Text => "Text field",
            Self::Check => "Check box",
            Self::Radio => "Radio button",
            Self::Button => "Button",
            Self::Combo => "Drop-down list",
            Self::List => "List box",
            Self::Sign => "Signature field",
        }
    }
    pub fn stem(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Check => "Check Box",
            Self::Radio => "Group",
            Self::Button => "Button",
            Self::Combo => "Dropdown",
            Self::List => "List Box",
            Self::Sign => "Signature",
        }
    }
}

pub mod flag {
    pub const READ_ONLY: u32 = 1;
    pub const REQUIRED: u32 = 2;
    pub const NO_EXPORT: u32 = 4;
    pub const MULTILINE: u32 = 1 << 12;
    pub const PASSWORD: u32 = 1 << 13;
    pub const NO_TOGGLE_OFF: u32 = 1 << 14;
    pub const RADIO: u32 = 1 << 15;
    pub const PUSH: u32 = 1 << 16;
    pub const COMBO: u32 = 1 << 17;
    pub const EDIT: u32 = 1 << 18;
    pub const MULTI_SELECT: u32 = 1 << 21;
    pub const COMB: u32 = 1 << 24;
    pub const IN_UNISON: u32 = 1 << 25;
}

/// Small programs attached to a field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scripts {
    pub key: String,
    pub format: String,
    pub check: String,
    pub calc: String,
}

/// A place where a field is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Widget {
    pub id: Id,
    pub page: Id,
    pub rect: Rect,
    /// For check boxes and radio buttons: the value it stands for.
    pub on: String,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub id: Id,
    pub name: String,
    pub tip: String,
    pub kind: FieldKind,
    pub flags: u32,
    pub value: Vec<String>,
    pub default: Vec<String>,
    /// What is stored and what is shown.
    pub options: Vec<(String, String)>,
    pub max_len: Option<usize>,
    pub align: Align,
    pub widgets: Vec<Widget>,
    pub scripts: Scripts,
}

impl Field {
    pub fn is(&self, f: u32) -> bool {
        self.flags & f != 0
    }
    pub fn text(&self) -> &str {
        self.value.first().map_or("", String::as_str)
    }
    /// The words to show for the value.
    pub fn shown(&self) -> String {
        let v = self.text();
        match self.kind {
            FieldKind::Combo => {
                self.options.iter().find(|o| o.0 == v).map_or_else(|| calc::format(&self.scripts.format, v).0, |o| o.1.clone())
            }
            _ => calc::format(&self.scripts.format, v).0,
        }
    }
}

/// All the fields of a document.
#[derive(Clone, Debug, Default)]
pub struct Form {
    pub fields: Vec<Field>,
    /// Which field and which of its places a widget is.
    pub of: FxHashMap<Id, (usize, usize)>,
    /// Fields worked out from others, in order.
    pub order: Vec<usize>,
    /// It also holds an Adobe XFA form.
    pub xfa: bool,
    /// Only XFA programs can show it.
    pub xfa_only: bool,
    /// The first field of each name, as they were when the form was read.
    names: FxHashMap<String, usize>,
    /// The fields in the order of their names.
    sorted: Vec<usize>,
}

impl Form {
    pub fn find(&self, name: &str) -> Option<usize> {
        // Sums ask for names again and again. A name that was changed since is looked for among all fields.
        match self.names.get(name) {
            Some(i) if self.fields.get(*i).is_some_and(|f| f.name == name) => Some(*i),
            _ => self.fields.iter().position(|f| f.name == name),
        }
    }
    /// A field and those of a group: `cost` stands for `cost.food` and `cost.rent`, too.
    pub fn under(&self, name: &str) -> Vec<usize> {
        let group = format!("{name}.");
        let of = |i: usize| self.fields[i].name.as_str();
        if self.sorted.len() != self.fields.len() {
            return (0..self.fields.len()).filter(|i| of(*i) == name || of(*i).starts_with(&group)).collect();
        }
        let from = |w: &str| self.sorted[self.sorted.partition_point(|i| of(*i) < w)..].iter().copied();
        let mut v: Vec<usize> = from(name).take_while(|i| of(*i) == name).chain(from(&group).take_while(|i| of(*i).starts_with(&group))).collect();
        v.sort_unstable();
        v
    }
}

/// The room for the words of a field: from its top left corner, y going down, to the page.
pub struct Place {
    pub m: Affine,
    pub width: f64,
    pub height: f64,
    pub size: f64,
    pub align: Align,
    pub multi: bool,
    /// Letters stand in this many boxes side by side.
    pub cells: Option<usize>,
    pub font: Font,
    pub dress: Dress,
}

/// Colors, border and text of a field.
#[derive(Clone, Debug, PartialEq)]
pub struct Dress {
    pub paper: Option<Rgb>,
    pub border: Option<Rgb>,
    pub width: f64,
    /// `S` solid, `D` dashed, `B` raised, `I` sunken, `U` underlined.
    pub style: char,
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// 0 chooses a size that fits.
    pub size: f64,
    pub color: Rgb,
    pub caption: String,
    pub turn: i32,
}

impl Default for Dress {
    fn default() -> Self {
        Self {
            paper: None, border: None, width: 1., style: 'S', family: "Helvetica".into(), bold: false, italic: false,
            size: 0., color: [0.; 3], caption: String::new(), turn: 0,
        }
    }
}

pub fn form_id(doc: &mut Doc) -> Id {
    let root = doc.root();
    let id = doc.own(root, "AcroForm", || Obj::Dict(dict! {"Fields" => Vec::<Obj>::new()}));
    let d = doc.get(id);
    let d = d.as_dict().cloned().unwrap_or_default();
    let mut dr = doc.dict_of(&d, "DR");
    let mut f = doc.dict_of(&dr, "Font");
    let mut changed = false;
    for (k, fam) in [("Helv", Std::Sans), ("ZaDb", Std::Dingbats)] {
        if !f.has(k) {
            let i = doc.std_font(StdFont { family: fam, bold: false, italic: false });
            f.set(k, i);
            changed = true;
        }
    }
    if changed || !d.has("DA") || !d.has("Fields") {
        dr.set("Font", f);
        doc.edit(id, |d| {
            d.set("DR", dr);
            if !d.has("DA") {
                d.set("DA", text("/Helv 0 Tf 0 g"));
            }
            if !d.has("Fields") {
                d.set("Fields", Vec::<Obj>::new());
            }
        });
    }
    id
}

/// Put a field that came with a page or a copy into the list of the form.
pub fn hook_field(doc: &mut Doc, f: Id) {
    let form = form_id(doc);
    doc.list_field(form, f);
}

/// The names at the top of the tree of fields.
pub fn top_names(doc: &Doc) -> FxHashSet<String> {
    let form = doc.dict_of(&doc.catalog_dict(), "AcroForm");
    let f = doc.key(&form, "Fields");
    f.as_arr()
        .unwrap_or(&[])
        .iter()
        .filter_map(|o| doc.res(o).as_dict().and_then(|d| doc.text(d, "T")))
        .collect()
}

#[derive(Clone, Default)]
struct Passed {
    name: String,
    ft: Option<String>,
    ff: Option<u32>,
    v: Option<Obj>,
    dv: Option<Obj>,
    da: Option<String>,
    q: Option<i64>,
    opt: Option<Obj>,
    max: Option<i64>,
}

impl Doc {
    pub fn has_form(&self) -> bool {
        self.catalog().as_dict().is_some_and(|d| d.has("AcroForm"))
    }

    /// Read all form fields.
    pub fn form(&self) -> Form {
        let mut out = Form::default();
        let cat = self.catalog_dict();
        let form = self.dict_of(&cat, "AcroForm");
        if form.is_empty() {
            return out;
        }
        out.xfa = form.has("XFA");
        out.xfa_only = out.xfa && self.key(&cat, "NeedsRendering").as_bool() == Some(true);
        let mut pages: FxHashMap<Id, Id> = FxHashMap::default();
        for p in self.page_ids().iter() {
            let o = self.get(*p);
            let Some(d) = o.as_dict() else { continue };
            if d.has("Annots") {
                for a in self.key(d, "Annots").as_arr().unwrap_or(&[]).iter().filter_map(Obj::as_ref_id) {
                    pages.insert(a, *p);
                }
            }
        }
        let start = Passed { da: self.text(&form, "DA"), q: self.int(&form, "Q"), ..Default::default() };
        let mut seen = FxHashSet::default();
        let tops: Vec<Id> = self.key(&form, "Fields").as_arr().unwrap_or(&[]).iter().filter_map(Obj::as_ref_id).collect();
        for t in tops {
            self.walk_field(t, &start, &pages, &mut seen, &mut out.fields, 0);
        }
        // Widgets that nobody listed still work in other programs.
        let mut lost: Vec<(Id, Id)> = pages.iter().filter(|(a, _)| !seen.contains(*a)).map(|(a, p)| (*a, *p)).collect();
        lost.sort();
        for (a, _) in lost {
            let o = self.get(a);
            if o.as_dict().is_some_and(|d| d.is("Subtype", "Widget") && d.has("FT") && d.has("T")) {
                self.walk_field(a, &start, &pages, &mut seen, &mut out.fields, 0);
            }
        }
        for (i, f) in out.fields.iter().enumerate() {
            out.names.entry(f.name.clone()).or_insert(i);
            for (k, w) in f.widgets.iter().enumerate() {
                out.of.insert(w.id, (i, k));
            }
        }
        let mut v: Vec<usize> = (0..out.fields.len()).collect();
        v.sort_by(|a, b| out.fields[*a].name.cmp(&out.fields[*b].name));
        out.sorted = v;
        let at: FxHashMap<Id, usize> = out.fields.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        out.order = self.key(&form, "CO").as_arr().unwrap_or(&[]).iter().filter_map(|o| at.get(&o.as_ref_id()?).copied()).collect();
        let listed: FxHashSet<usize> = out.order.iter().copied().collect();
        out.order.extend((0..out.fields.len()).filter(|i| !out.fields[*i].scripts.calc.is_empty() && !listed.contains(i)));
        out
    }

    fn walk_field(
        &self, id: Id, up: &Passed, pages: &FxHashMap<Id, Id>, seen: &mut FxHashSet<Id>, out: &mut Vec<Field>, depth: u32,
    ) {
        if depth > 40 || !seen.insert(id) {
            return;
        }
        let o = self.get(id);
        let Some(d) = o.as_dict() else { return };
        let mut p = up.clone();
        if let Some(t) = self.text(d, "T") {
            p.name = if up.name.is_empty() { t } else { format!("{}.{t}", up.name) };
        }
        p.ft = self.name_of(d, "FT").or(p.ft);
        p.ff = self.int(d, "Ff").map(|v| v as u32).or(p.ff);
        let val = |k: &str| d.get(k).map(|v| self.res(v).clone());
        p.v = val("V").or(p.v);
        p.dv = val("DV").or(p.dv);
        p.da = self.text(d, "DA").or(p.da);
        p.q = self.int(d, "Q").or(p.q);
        p.opt = val("Opt").or(p.opt);
        p.max = self.int(d, "MaxLen").or(p.max);
        let kids: Vec<Id> = self.key(d, "Kids").as_arr().unwrap_or(&[]).iter().filter_map(Obj::as_ref_id).collect();
        let named = kids.iter().any(|k| self.get(*k).as_dict().is_some_and(|d| d.has("T")));
        if named {
            for k in kids {
                self.walk_field(k, &p, pages, seen, out, depth + 1);
            }
            return;
        }
        let ff = p.ff.unwrap_or(0);
        let kind = match p.ft.as_deref() {
            Some("Tx") => FieldKind::Text,
            Some("Btn") if ff & flag::PUSH != 0 => FieldKind::Button,
            Some("Btn") if ff & flag::RADIO != 0 => FieldKind::Radio,
            Some("Btn") => FieldKind::Check,
            Some("Ch") if ff & flag::COMBO != 0 => FieldKind::Combo,
            Some("Ch") => FieldKind::List,
            Some("Sig") => FieldKind::Sign,
            _ => return,
        };
        let words = |o: &Option<Obj>| -> Vec<String> {
            match o {
                Some(Obj::Arr(a)) => a.iter().filter_map(|x| self.res(x).text()).collect(),
                Some(Obj::Stream(s)) => self.stream_data(s).map(|d| decode_text(&d)).into_iter().collect(),
                Some(Obj::Dict(_)) if kind == FieldKind::Sign => vec!["signed".into()],
                Some(o) => o.text().map(|t| t.replace("\r\n", "\n").replace('\r', "\n")).into_iter().collect(),
                None => vec![],
            }
        };
        let options: Vec<(String, String)> = match &p.opt {
            Some(Obj::Arr(a)) => a
                .iter()
                .filter_map(|x| match &*self.res(x) {
                    Obj::Arr(p) => {
                        let a = self.res(p.first()?).text()?;
                        let b = p.get(1).and_then(|o| self.res(o).text()).unwrap_or_else(|| a.clone());
                        Some((a, b))
                    }
                    o => o.text().map(|t| (t.clone(), t)),
                })
                .collect(),
            _ => vec![],
        };
        let shown_at: Vec<Id> = if kids.is_empty() { vec![id] } else { kids };
        let widgets: Vec<Widget> = shown_at
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                seen.insert(*w);
                let o = self.get(*w);
                let wd = o.as_dict()?;
                let page = pages.get(w).copied()?;
                let mut on = String::new();
                if matches!(kind, FieldKind::Check | FieldKind::Radio) {
                    let ap = self.dict_of(wd, "AP");
                    let states = |k: &str| {
                        self.key(&ap, k).as_dict().map(|d| d.keys().map(Name::text).filter(|n| n != "Off").collect::<Vec<_>>())
                    };
                    on = states("N").into_iter().chain(states("D")).flatten().next().unwrap_or_else(|| {
                        if kind == FieldKind::Check { "Yes".into() } else { i.to_string() }
                    });
                }
                Some(Widget {
                    id: *w, page, rect: self.rect(wd, "Rect").unwrap_or_default(), on,
                    hidden: self.int(wd, "F").unwrap_or(0) & 2 != 0,
                })
            })
            .collect();
        let aa = self.dict_of(d, "AA");
        let first_aa = shown_at.first().map(|w| self.dict_of(self.get(*w).as_dict().unwrap_or(&Dict::new()), "AA")).unwrap_or_default();
        let js = |k: &str| {
            let a = [&aa, &first_aa].into_iter().map(|d| self.dict_of(d, k)).find(|d| !d.is_empty()).unwrap_or_default();
            match &*self.key(&a, "JS") {
                Obj::Stream(s) => self.stream_data(s).map(|d| decode_text(&d)).unwrap_or_default(),
                o => o.text().unwrap_or_default(),
            }
        };
        out.push(Field {
            id, kind, flags: ff,
            name: p.name.clone(),
            tip: self.text(d, "TU").unwrap_or_default(),
            value: words(&p.v), default: words(&p.dv), options,
            max_len: p.max.filter(|m| *m > 0).map(|m| m as usize),
            align: match p.q {
                Some(1) => Align::Center,
                Some(2) => Align::Right,
                _ => Align::Left,
            },
            widgets,
            scripts: Scripts { key: js("K"), format: js("F"), check: js("V"), calc: js("C") },
        });
    }

    /// Put a value into a field, draw it, and work out what depends on it.
    ///
    /// Returns the fields whose value changed.
    pub fn fill(&mut self, form: &mut Form, i: usize, value: Vec<String>) -> Vec<usize> {
        self.put_value(form, i, value);
        let mut changed = vec![i];
        changed.extend(self.work_out(form));
        changed
    }

    /// Work out every field that depends on others. Returns those that changed.
    fn work_out(&mut self, form: &mut Form) -> Vec<usize> {
        let mut changed = vec![];
        for c in form.order.clone() {
            let f = &form.fields[c];
            let Some(v) = calc::run(&f.scripts.calc, form) else { continue };
            if v != form.fields[c].text() {
                self.put_value(form, c, vec![v]);
                changed.push(c);
            }
        }
        changed
    }

    fn put_value(&mut self, form: &mut Form, i: usize, value: Vec<String>) {
        // A form kept twice, once for old Adobe programs, would now disagree with itself.
        if form.xfa && !form.xfa_only {
            let id = form_id(self);
            self.edit(id, |d| {
                d.remove("XFA");
            });
            form.xfa = false;
        }
        form.fields[i].value = value;
        let f = form.fields[i].clone();
        let on_off = matches!(f.kind, FieldKind::Check | FieldKind::Radio);
        let v = if on_off {
            Some(name(if f.text().is_empty() { "Off" } else { f.text() }))
        } else {
            match f.value.len() {
                0 => None,
                1 => Some(text(&f.value[0])),
                _ => Some(f.value.iter().map(|v| text(v)).collect::<Vec<_>>().into()),
            }
        };
        self.edit(f.id, |d| {
            match v {
                Some(v) => d.set("V", v),
                None => d.set("V", Obj::Null),
            };
            if d.get("V").is_some_and(Obj::is_null) {
                d.remove("V");
            }
            d.remove("RV");
            d.remove("I");
        });
        self.draw_field(&f);
    }

    /// Draw a field anew in all the places it is shown.
    pub fn draw_field(&mut self, f: &Field) {
        for w in &f.widgets {
            let dress = self.dress(w.id, f);
            match f.kind {
                FieldKind::Check | FieldKind::Radio => {
                    let o = self.get(w.id);
                    let has = o.as_dict().is_some_and(|d| {
                        let ap = self.dict_of(d, "AP");
                        self.key(&ap, "N").as_dict().is_some_and(|n| n.has(&w.on))
                    });
                    if !has {
                        self.draw_tick(f, w, &dress);
                    }
                    let on = f.text() == w.on;
                    self.edit(w.id, |d| {
                        d.set("AS", name(if on { &w.on } else { "Off" }));
                    });
                }
                FieldKind::Sign => {}
                _ => self.draw_words(f, w, &dress),
            }
        }
    }

    /// Change how a field looks, and draw it.
    pub fn set_dress(&mut self, f: &Field, dress: &Dress) {
        let mut fonts = None;
        let font = Font::pick(&dress.family, dress.bold, dress.italic);
        let key = match &font {
            Font::Std(s) if *s == (StdFont { family: Std::Sans, bold: false, italic: false }) => "Helv".to_string(),
            f => {
                let obj = match f {
                    Font::Std(s) => self.std_font(*s),
                    Font::Face(f) => self.embed(f, &[]).0,
                    Font::Own(_) => unreachable!("picked by name"),
                };
                let (b, i) = (dress.bold, dress.italic);
                let k = format!("{}{}", f.name().replace(' ', ""), match (b, i) {
                    (true, true) => ",BoldItalic",
                    (true, false) => ",Bold",
                    (false, true) => ",Italic",
                    _ => "",
                });
                fonts = Some((k.clone(), obj));
                k
            }
        };
        if let Some((k, o)) = fonts {
            let id = form_id(self);
            let d = self.get(id).as_dict().cloned().unwrap_or_default();
            let mut dr = self.dict_of(&d, "DR");
            let mut f = self.dict_of(&dr, "Font");
            f.set(&k, o);
            dr.set("Font", f);
            self.edit(id, |d| {
                d.set("DR", dr);
            });
        }
        let [r, g, b] = dress.color;
        let da = format!("/{} {} Tf {r:.3} {g:.3} {b:.3} rg", key.replace(' ', "#20"), dress.size);
        for w in &f.widgets {
            let mut mk = self.dict_of(self.get(w.id).as_dict().unwrap_or(&Dict::new()), "MK");
            let c = |c: Rgb| nums(&c.map(|v| (v as f64 * 1000.).round() / 1000.));
            for (k, v) in [("BG", dress.paper), ("BC", dress.border)] {
                match v {
                    Some(v) => mk.set(k, c(v)),
                    None => {
                        mk.remove(k);
                        &mut mk
                    }
                };
            }
            if dress.caption.is_empty() { mk.remove("CA"); } else { mk.set("CA", text(&dress.caption)); }
            if dress.turn != 0 { mk.set("R", dress.turn); } else { mk.remove("R"); }
            let mut bs = dict! {"W" => dress.width, "S" => name(&dress.style.to_string())};
            if dress.style == 'D' {
                bs.set("D", nums(&[3.]));
            }
            self.edit(w.id, |d| {
                if mk.is_empty() { d.remove("MK"); } else { d.set("MK", mk); }
                d.set("BS", bs);
                d.set("DA", text(&da));
                if matches!(f.kind, FieldKind::Check | FieldKind::Radio) {
                    d.remove("AP");
                }
            });
        }
        self.draw_field(f);
    }

    /// Where the words of a text field or list stand while they are being written.
    pub fn place_in(&self, f: &Field, w: &Widget, words: &str) -> Place {
        let d = self.dress(w.id, f);
        let (m, bw, bh) = crate::annots::turned_box(w.rect, d.turn as f64);
        let edge = if d.border.is_some() { d.width * if matches!(d.style, 'B' | 'I') { 2. } else { 1. } } else { 0. };
        let pad = edge.max(1.) + 1.;
        let font = Font::pick(&d.family, d.bold, d.italic);
        let tall = font.ascent() - font.descent();
        let multi = f.kind == FieldKind::Text && f.is(flag::MULTILINE);
        let room = (bw - 2. * pad).max(1.);
        let cells = f.max_len.filter(|_| f.is(flag::COMB) && !multi);
        let mut size = d.size;
        let mut top = bh - pad;
        if multi {
            if size <= 0. {
                size = 12.;
                while size > 4. && Laid::new(words, &font, size, room, f.align, 1.16).height() > bh - 2. * pad {
                    size -= 0.5;
                }
            }
        } else {
            if size <= 0. {
                size = (bh - 2. * edge.max(0.5)) / tall;
                size = match cells {
                    Some(n) => size.min(bw / n.max(1) as f64 * 1.1).min(24.),
                    None => {
                        let r = shape_line(words, 0..words.len(), &font);
                        size.min(room / r.width.max(0.01)).clamp(4., 144.)
                    }
                };
            }
            top = (bh + tall * size) / 2.;
        }
        let x = if cells.is_some() { 0. } else { pad };
        Place {
            m: m * Affine::new([1., 0., 0., -1., x, top]),
            width: if cells.is_some() { bw } else { room },
            height: if multi { bh - 2. * pad } else { tall * size },
            size, align: f.align, multi, cells, font, dress: d,
        }
    }

    /// How a widget is dressed now.
    pub fn dress(&self, w: Id, f: &Field) -> Dress {
        let o = self.get(w);
        let empty = Dict::new();
        let d = o.as_dict().unwrap_or(&empty);
        let mk = self.dict_of(d, "MK");
        let bs = self.dict_of(d, "BS");
        let col = |k: &str| color_of(&self.floats(&self.key(&mk, k)));
        let form = self.dict_of(&self.catalog_dict(), "AcroForm");
        // The style is passed down from the field and from the form.
        let mut da = None;
        let mut at = Some(w);
        for _ in 0..20 {
            let Some(i) = at else { break };
            let o = self.get(i);
            let Some(d) = o.as_dict() else { break };
            da = self.text(d, "DA");
            if da.is_some() {
                break;
            }
            at = d.id("Parent");
        }
        let da = da.or_else(|| self.text(&form, "DA")).unwrap_or_else(|| "/Helv 0 Tf 0 g".into());
        let (key, size, color) = read_da(&da);
        let key = key.replace("#20", " ");
        let fonts = self.dict_of(&self.dict_of(&form, "DR"), "Font");
        let base = self.name_of(&self.dict_of(&fonts, &key), "BaseFont").unwrap_or_else(|| key.clone());
        let base = base.split_once('+').map_or(base.clone(), |b| b.1.to_string());
        let low = base.to_lowercase();
        let family = if low.starts_with("helv") || low.is_empty() || low.contains("zapf") || key == "ZaDb" {
            "Helvetica".to_string()
        } else if low.starts_with("times") || low == "tiro" {
            "Times".to_string()
        } else if low == "courier" || low.starts_with("courier-") || low == "cour" {
            "Courier".to_string()
        } else {
            let b = low.contains("bold");
            let i = low.contains("italic") || low.contains("oblique");
            crate::fonts::library().named(&base, b, i).map_or("Helvetica".to_string(), |f| f.family.clone())
        };
        let width = self.num(&bs, "W").or_else(|| self.floats(&self.key(d, "Border")).get(2).copied());
        let border = col("BC");
        Dress {
            paper: col("BG"),
            width: width.unwrap_or(if border.is_some() || f.kind == FieldKind::Button { 1. } else { 1. }),
            border,
            style: self.name_of(&bs, "S").and_then(|s| s.chars().next()).unwrap_or('S'),
            bold: low.contains("bold") || key == "HeBo" || key == "TiBo",
            italic: low.contains("italic") || low.contains("oblique"),
            family, size, color,
            caption: self.text(&mk, "CA").unwrap_or_default(),
            turn: self.int(&mk, "R").unwrap_or(0) as i32,
        }
    }

    fn backdrop(p: &mut Pen, w: f64, h: f64, d: &Dress, round: bool) {
        let r = Rect::new(0., 0., w, h);
        if let Some(c) = d.paper {
            p.fill(c);
            if round { p.shape(&kurbo::Circle::new(r.center(), w.min(h) / 2.)); } else { p.rect(r); }
            p.paint(true, false);
        }
        let (Some(c), true) = (d.border, d.width > 0.) else { return };
        let bw = d.width;
        if round {
            p.line(c).width(bw).shape(&kurbo::Circle::new(r.center(), w.min(h) / 2. - bw / 2.)).paint(false, true);
            return;
        }
        if d.style == 'U' {
            p.line(c).width(bw).poly(&[Point::new(0., bw / 2.), Point::new(w, bw / 2.)], false).paint(false, true);
            return;
        }
        if matches!(d.style, 'B' | 'I') {
            let (a, b) = if d.style == 'B' {
                ([1.; 3], d.paper.map_or([0.5; 3], |c| c.map(|v| v * 0.7)))
            } else {
                ([0.5; 3], [0.75; 3])
            };
            let (i, o) = (bw * 2., bw);
            p.fill(a).poly(
                &[Point::new(o, o), Point::new(o, h - o), Point::new(w - o, h - o), Point::new(w - i, h - i), Point::new(i, h - i), Point::new(i, i)],
                true,
            );
            p.paint(true, false);
            p.fill(b).poly(
                &[Point::new(w - o, h - o), Point::new(w - o, o), Point::new(o, o), Point::new(i, i), Point::new(w - i, i), Point::new(w - i, h - i)],
                true,
            );
            p.paint(true, false);
        }
        if d.style == 'D' {
            p.dash(&[3., 3.]);
        }
        p.line(c).width(bw).rect(r.inset(-bw / 2.)).paint(false, true);
        if d.style == 'D' {
            p.dash(&[]);
        }
    }

    fn put_form(&mut self, w: &Widget, p: &Pen, d: &Dress, size: (f64, f64)) -> Id {
        let mut s = p.form(Rect::new(0., 0., size.0, size.1));
        let (rw, rh) = (w.rect.width(), w.rect.height());
        let m = match d.turn.rem_euclid(360) {
            90 => Some(Affine::new([0., 1., -1., 0., rw, 0.])),
            180 => Some(Affine::new([-1., 0., 0., -1., rw, rh])),
            270 => Some(Affine::new([0., -1., 1., 0., 0., rh])),
            _ => None,
        };
        if let Some(m) = m {
            s.dict.set("Matrix", m);
        }
        self.add(s)
    }

    fn draw_tick(&mut self, f: &Field, w: &Widget, d: &Dress) {
        let (bw, bh) = (w.rect.width(), w.rect.height());
        let radio = f.kind == FieldKind::Radio;
        let sign = d.caption.chars().next().unwrap_or(if radio { 'l' } else { '4' });
        let round = radio && sign == 'l';
        let mut states = Dict::new();
        for on in [true, false] {
            let mut p = Pen::new();
            Self::backdrop(&mut p, bw, bh, d, round);
            if on {
                let font = Font::Std(StdFont { family: Std::Dingbats, bold: false, italic: false });
                let row = shape_line(&sign.to_string(), 0..sign.len_utf8(), &font);
                let size = if d.size > 0. { d.size } else { bw.min(bh) * if sign == 'l' { 0.62 } else { 0.8 } };
                p.fill(d.color);
                p.say(self, &sign.to_string(), &font, size, (bw - row.width * size) / 2., (bh - size * 0.7) / 2. + size * 0.01);
            }
            let id = self.put_form(w, &p, d, (bw, bh));
            states.set(if on { &w.on } else { "Off" }, id);
        }
        self.edit(w.id, |d| {
            d.set("AP", dict! {"N" => states});
        });
    }

    fn draw_words(&mut self, f: &Field, w: &Widget, d: &Dress) {
        let (mut bw, mut bh) = (w.rect.width(), w.rect.height());
        if d.turn % 180 != 0 {
            std::mem::swap(&mut bw, &mut bh);
        }
        let mut p = Pen::new();
        Self::backdrop(&mut p, bw, bh, d, false);
        let edge = if d.border.is_some() { d.width * if matches!(d.style, 'B' | 'I') { 2. } else { 1. } } else { 0. };
        let pad = edge.max(1.) + 1.;
        let font = Font::pick(&d.family, d.bold, d.italic);
        let tall = font.ascent() - font.descent();
        let mut shown = if f.kind == FieldKind::Button { d.caption.clone() } else { f.shown() };
        let (_, red) = calc::format(&f.scripts.format, f.text());
        let color = if red { [0.85, 0., 0.] } else { d.color };
        if f.is(flag::PASSWORD) && f.kind == FieldKind::Text {
            shown = "*".repeat(shown.chars().count());
        }
        let multi = f.kind == FieldKind::Text && f.is(flag::MULTILINE);
        if f.kind != FieldKind::Button {
            p.out.extend(b"/Tx BMC\n");
        }
        p.save();
        ins(&mut p.out, &[edge, edge, (bw - 2. * edge).max(0.), (bh - 2. * edge).max(0.)], "re");
        p.out.extend(b"W n\n");
        if f.kind == FieldKind::List {
            let size = if d.size > 0. { d.size } else { 12. };
            let lead = size * 1.16;
            let top = f.options.iter().position(|o| f.value.contains(&o.0)).unwrap_or(0);
            let rows = ((bh - 2. * edge) / lead).floor().max(1.) as usize;
            let from = if top >= rows { top + 1 - rows } else { 0 };
            for (k, (v, t)) in f.options.iter().enumerate().skip(from).take(rows + 1) {
                let y = bh - edge - lead * (k - from + 1) as f64;
                if f.value.contains(v) {
                    p.fill([0.6, 0.757, 0.855]).rect(Rect::new(edge, y, bw - edge, y + lead)).paint(true, false);
                }
                p.fill(color);
                p.say(self, t, &font, size, pad, y - font.descent() * size + (lead - tall * size) / 2.);
            }
        } else if !shown.is_empty() {
            p.fill(color);
            let room = (bw - 2. * pad).max(1.);
            if let (true, Some(n)) = (f.is(flag::COMB) && !multi, f.max_len) {
                let cell = bw / n as f64;
                let size = if d.size > 0. { d.size } else { ((bh - 2. * edge) / tall).min(cell * 1.1).min(24.) };
                let y = (bh - tall * size) / 2. - font.descent() * size;
                let count = shown.chars().count().min(n);
                let first = match f.align {
                    Align::Center => (n - count) / 2,
                    Align::Right => n - count,
                    _ => 0,
                };
                for (k, c) in shown.chars().take(n).enumerate() {
                    let s = c.to_string();
                    let r = shape_line(&s, 0..s.len(), &font);
                    p.say(self, &s, &font, size, cell * ((k + first) as f64 + 0.5) - r.width * size / 2., y);
                }
            } else if multi {
                let mut size = d.size;
                if size <= 0. {
                    size = 12.;
                    while size > 4. && Laid::new(&shown, &font, size, room, f.align, 1.16).height() > bh - 2. * pad {
                        size -= 0.5;
                    }
                }
                let l = Laid::new(&shown, &font, size, room, f.align, 1.16);
                p.text(self, &l, &shown, pad, bh - pad - font.ascent() * size);
            } else {
                let one = shown.replace('\n', " ");
                let mut size = d.size;
                let r = shape_line(&one, 0..one.len(), &font);
                if size <= 0. {
                    size = ((bh - 2. * edge.max(0.5)) / tall).min(room / r.width.max(0.01)).clamp(4., 144.);
                    if f.kind == FieldKind::Button {
                        size = size.min(12.);
                    }
                }
                let align = if f.kind == FieldKind::Button { Align::Center } else { f.align };
                let wide = r.width * size;
                let x = match align {
                    Align::Center => (bw - wide) / 2.,
                    Align::Right => bw - pad - wide,
                    _ if r.rtl => bw - pad - wide,
                    _ => pad,
                };
                p.say(self, &one, &font, size, x, (bh - tall * size) / 2. - font.descent() * size);
            }
        }
        p.restore();
        if f.kind != FieldKind::Button {
            p.out.extend(b"EMC\n");
        }
        let id = self.put_form(w, &p, d, (bw, bh));
        self.edit(w.id, |d| {
            d.set("AP", dict! {"N" => id});
            d.remove("AS");
        });
    }

    /// A field name nobody uses yet, such as `Text 3`.
    pub fn free_field_name(&self, stem: &str) -> String {
        let have = top_names(self);
        (1..).map(|i| format!("{stem} {i}")).find(|n| !have.contains(n)).expect("a free name")
    }

    /// Make a new field.
    pub fn add_field(&mut self, page: Id, rect: Rect, kind: FieldKind, named: &str, dress: &Dress) -> Id {
        let form = form_id(self);
        let (ft, ff) = match kind {
            FieldKind::Text => ("Tx", 0),
            FieldKind::Check => ("Btn", 0),
            FieldKind::Radio => ("Btn", flag::RADIO | flag::NO_TOGGLE_OFF),
            FieldKind::Button => ("Btn", flag::PUSH),
            FieldKind::Combo => ("Ch", flag::COMBO),
            FieldKind::List => ("Ch", 0),
            FieldKind::Sign => ("Sig", 0),
        };
        // Another button of a group joins its field.
        if kind == FieldKind::Radio {
            let have = self.form();
            if let Some(i) = have.find(named).filter(|i| have.fields[*i].kind == FieldKind::Radio) {
                return self.join_radio(page, rect, &have.fields[i], dress);
            }
        }
        let mut d = dict! {
            "Type" => name("Annot"), "Subtype" => name("Widget"), "Rect" => rect, "P" => page, "F" => 4,
            "FT" => name(ft), "T" => text(named),
        };
        if ff != 0 {
            d.set("Ff", ff);
        }
        if kind == FieldKind::Radio {
            // The field holds the value; each button is a place where it is shown.
            for k in ["FT", "T", "Ff"] {
                d.remove(k);
            }
            let id = self.reserve();
            let f = self.add(dict! {
                "FT" => name("Btn"), "T" => text(named), "Ff" => ff, "Kids" => vec![Obj::Ref(id)], "V" => name("Off"),
            });
            d.set("Parent", f);
            d.set("AS", name("Off"));
            d.set("AP", dict! {"N" => dict! {"Choice1" => Obj::Null, "Off" => Obj::Null}});
            self.set(id, d);
            self.list_widget(page, id);
            self.list_field(form, f);
            self.redress(id, dress);
            return id;
        }
        let id = self.add(d);
        self.list_widget(page, id);
        self.list_field(form, id);
        self.redress(id, dress);
        id
    }

    fn join_radio(&mut self, page: Id, rect: Rect, f: &Field, dress: &Dress) -> Id {
        let used: Vec<&str> = f.widgets.iter().map(|w| w.on.as_str()).collect();
        let on = (1..).map(|i| format!("Choice{i}")).find(|n| !used.contains(&n.as_str())).expect("a free name");
        let id = self.add(dict! {
            "Type" => name("Annot"), "Subtype" => name("Widget"), "Rect" => rect, "P" => page, "F" => 4,
            "Parent" => f.id, "AS" => name("Off"),
            "AP" => dict! {"N" => dict! {on.as_str() => Obj::Null, "Off" => Obj::Null}},
        });
        let mut kids: Vec<Obj> = self.key(self.get(f.id).as_dict().unwrap_or(&Dict::new()), "Kids").as_arr().unwrap_or(&[]).to_vec();
        kids.push(Obj::Ref(id));
        self.edit(f.id, |d| {
            d.set("Kids", kids);
        });
        self.list_widget(page, id);
        self.redress(id, dress);
        id
    }

    fn list_field(&mut self, form: Id, f: Id) {
        let mut v = self.key(self.get(form).as_dict().unwrap_or(&Dict::new()), "Fields").as_arr().unwrap_or(&[]).to_vec();
        v.push(Obj::Ref(f));
        self.edit(form, |d| {
            d.set("Fields", v);
        });
    }
    fn list_widget(&mut self, page: Id, id: Id) {
        self.number_annots(page);
        let d = self.page_dict(page);
        let mut v = self.key(&d, "Annots").as_arr().unwrap_or(&[]).to_vec();
        v.push(Obj::Ref(id));
        self.edit(page, |d| {
            d.set("Annots", v);
        });
    }

    /// Dress one widget and draw it.
    pub fn redress(&mut self, widget: Id, dress: &Dress) {
        let form = self.form();
        let Some((i, k)) = form.of.get(&widget).copied() else { return };
        let mut f = form.fields[i].clone();
        if matches!(f.kind, FieldKind::Radio) {
            f.widgets = vec![f.widgets[k].clone()];
        }
        if f.kind == FieldKind::Sign {
            return;
        }
        let on = f.widgets.first().map(|w| w.on.clone()).unwrap_or_default();
        self.set_dress(&f, dress);
        if matches!(f.kind, FieldKind::Check | FieldKind::Radio) && on.is_empty() {
            return;
        }
    }

    /// Change the rules of a field: its name, options, flags and small programs.
    pub fn set_field(&mut self, f: &Field) {
        let last = f.name.rsplit('.').next().unwrap_or(&f.name).to_string();
        let co_needed = !f.scripts.calc.is_empty();
        let js = |s: &str| dict! {"S" => name("JavaScript"), "JS" => text(s)};
        let mut aa = self.dict_of(self.get(f.id).as_dict().unwrap_or(&Dict::new()), "AA");
        for (k, s) in [("K", &f.scripts.key), ("F", &f.scripts.format), ("V", &f.scripts.check), ("C", &f.scripts.calc)] {
            if s.is_empty() { aa.remove(k); } else { aa.set(k, js(s)); }
        }
        self.edit(f.id, |d| {
            d.set("T", text(&last));
            if f.tip.is_empty() { d.remove("TU"); } else { d.set("TU", text(&f.tip)); }
            d.set("Ff", f.flags);
            d.set("Q", match f.align { Align::Center => 1, Align::Right => 2, _ => 0 });
            match f.max_len { Some(m) => { d.set("MaxLen", m); } None => { d.remove("MaxLen"); } }
            if f.options.is_empty() { d.remove("Opt"); } else {
                d.set("Opt", f.options.iter().map(|(a, b)| if a == b { text(a) } else { vec![text(a), text(b)].into() }).collect::<Vec<_>>());
            }
            match f.default.first() { Some(v) => { d.set("DV", text(v)); } None => { d.remove("DV"); } }
            if aa.is_empty() { d.remove("AA"); } else { d.set("AA", aa); }
        });
        if co_needed {
            let form = form_id(self);
            let mut co = self.key(self.get(form).as_dict().unwrap_or(&Dict::new()), "CO").as_arr().unwrap_or(&[]).to_vec();
            if !co.contains(&Obj::Ref(f.id)) {
                co.push(Obj::Ref(f.id));
                self.edit(form, |d| {
                    d.set("CO", co);
                });
            }
        }
        self.draw_field(f);
    }

    /// Give a widget of a check box or radio button the value it stands for.
    pub fn set_on_value(&mut self, w: &Widget, on: &str) {
        let o = self.get(w.id);
        let Some(d) = o.as_dict() else { return };
        let mut ap = self.dict_of(d, "AP");
        let on = on.trim();
        if on.is_empty() || on == "Off" || on == w.on {
            return;
        }
        for k in ["N", "D"] {
            let mut n = self.dict_of(&ap, k);
            if let Some(v) = n.remove(&w.on) {
                n.set(on, v);
                ap.set(k, n);
            }
        }
        self.edit(w.id, |d| {
            if d.is("AS", &w.on) {
                d.set("AS", name(on));
            }
            d.set("AP", ap);
        });
    }

    /// Take a widget out of the form (the page still lists it until it is deleted there).
    pub fn drop_widget(&mut self, id: Id) {
        let o = self.get(id);
        let Some(d) = o.as_dict().filter(|d| d.is("Subtype", "Widget")) else { return };
        let mut child = id;
        let mut up = d.id("Parent");
        while let Some(p) = up {
            let po = self.get(p);
            let Some(pd) = po.as_dict() else { break };
            let kids: Vec<Obj> =
                self.key(pd, "Kids").as_arr().unwrap_or(&[]).iter().filter(|k| k.as_ref_id() != Some(child)).cloned().collect();
            if !kids.is_empty() {
                self.edit(p, |d| {
                    d.set("Kids", kids);
                });
                return;
            }
            child = p;
            up = pd.id("Parent");
            self.delete(p);
        }
        let Some(form) = self.catalog().as_dict().and_then(|d| d.id("AcroForm")) else {
            let root = self.root();
            let mut f = self.dict_of(&self.catalog_dict(), "AcroForm");
            if let Some(Obj::Arr(a)) = f.get_mut("Fields") {
                a.retain(|k| k.as_ref_id() != Some(child));
                self.edit(root, |d| {
                    d.set("AcroForm", f);
                });
            }
            return;
        };
        let fo = self.get(form);
        let Some(fd) = fo.as_dict() else { return };
        let not = |k: &str| -> Vec<Obj> {
            self.key(fd, k).as_arr().unwrap_or(&[]).iter().filter(|k| k.as_ref_id() != Some(child)).cloned().collect()
        };
        let (fields, co) = (not("Fields"), not("CO"));
        self.edit(form, |d| {
            d.set("Fields", fields);
            if d.has("CO") {
                d.set("CO", co);
            }
        });
    }

    /// Set every field back to its starting value.
    pub fn reset_form(&mut self, form: &mut Form) {
        for i in 0..form.fields.len() {
            let f = &form.fields[i];
            if matches!(f.kind, FieldKind::Button | FieldKind::Sign) {
                continue;
            }
            let v = f.default.clone();
            if v != f.value {
                self.put_value(form, i, v);
            }
        }
    }

    /// Draw fields whose look is missing, as files made by other programs sometimes leave them.
    pub fn draw_missing_fields(&mut self) -> usize {
        let form = self.form();
        let need = self.key(&self.dict_of(&self.catalog_dict(), "AcroForm"), "NeedAppearances").as_bool() == Some(true);
        let mut n = 0;
        for f in &form.fields {
            if matches!(f.kind, FieldKind::Button | FieldKind::Sign) {
                continue;
            }
            let bare = f.widgets.iter().any(|w| {
                self.get(w.id).as_dict().is_some_and(|d| self.key(&self.dict_of(d, "AP"), "N").is_null())
            });
            let tick = matches!(f.kind, FieldKind::Check | FieldKind::Radio);
            if bare && (!f.value.is_empty() || tick) || need && !tick && !f.value.is_empty() {
                self.draw_field(f);
                n += 1;
            }
        }
        if need {
            let id = form_id(self);
            self.edit(id, |d| {
                d.remove("NeedAppearances");
            });
        }
        n
    }

    /// The filled-in data, as FDF, XFDF or comma-separated text.
    pub fn export_form(&self, form: &Form, kind: Data) -> Vec<u8> {
        let fields = form.fields.iter().filter(|f| !matches!(f.kind, FieldKind::Button | FieldKind::Sign) && !f.is(flag::NO_EXPORT));
        match kind {
            Data::Csv => {
                let q = |s: &str| if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
                let mut o = String::from("\u{feff}Field,Value\r\n");
                for f in fields {
                    o += &format!("{},{}\r\n", q(&f.name), q(&f.value.join("; ")));
                }
                o.into_bytes()
            }
            Data::Xfdf => {
                let e = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
                let mut o = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\">\n<fields>\n");
                for f in fields {
                    // Names with dots are nested.
                    let parts: Vec<&str> = f.name.split('.').collect();
                    for p in &parts {
                        o += &format!("<field name=\"{}\">", e(p));
                    }
                    for v in &f.value {
                        o += &format!("<value>{}</value>", e(v));
                    }
                    o += &"</field>".repeat(parts.len());
                    o.push('\n');
                }
                o += "</fields>\n</xfdf>\n";
                o.into_bytes()
            }
            Data::Fdf => {
                let mut v = vec![];
                for f in fields {
                    let tick = matches!(f.kind, FieldKind::Check | FieldKind::Radio);
                    let val: Obj = match f.value.len() {
                        1 if tick => name(&f.value[0]),
                        0 => continue,
                        1 => text(&f.value[0]),
                        _ => f.value.iter().map(|v| text(v)).collect::<Vec<_>>().into(),
                    };
                    v.push(Obj::Dict(dict! {"T" => text(&f.name), "V" => val}));
                }
                let mut o = b"%FDF-1.2\n1 0 obj\n".to_vec();
                crate::write::write_obj(&mut o, &Obj::Dict(dict! {"FDF" => dict! {"Fields" => v}}), None);
                o.extend(b"\nendobj\ntrailer\n<</Root 1 0 R>>\n%%EOF\n");
                o
            }
        }
    }

    /// Fill in from FDF, XFDF or comma-separated text. Returns how many fields were found.
    pub fn import_form(&mut self, form: &mut Form, data: &[u8]) -> usize {
        let mut n = 0;
        let mut list = read_data(data);
        if !list.iter().any(|x| form.find(&x.0).is_some()) {
            list = read_across(data);
        }
        for (k, v) in list {
            if let Some(i) = form.find(&k) {
                if form.fields[i].value != v {
                    self.put_value(form, i, v);
                }
                n += 1;
            }
        }
        self.work_out(form);
        n
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Data {
    Fdf,
    Xfdf,
    Csv,
}

/// Read names and values from FDF, XFDF or comma-separated text.
pub fn read_data(data: &[u8]) -> Vec<(String, Vec<String>)> {
    let head = &data[..data.len().min(400)];
    let has = |w: &[u8]| head.windows(w.len()).any(|x| x == w);
    if has(b"%FDF") {
        return read_fdf(data);
    }
    let s = String::from_utf8_lossy(data);
    if has(b"<xfdf") {
        return read_xfdf(&s);
    }
    csv(s.trim_start_matches('\u{feff}'))
        .into_iter()
        .skip(1)
        .filter(|r| r.len() >= 2)
        .map(|r| (r[0].clone(), if r[1].is_empty() { vec![] } else { vec![r[1].clone()] }))
        .collect()
}

/// Comma-separated text with the names on top and the values below them, as spreadsheets have it.
/// The first line of values counts.
fn read_across(data: &[u8]) -> Vec<(String, Vec<String>)> {
    let s = String::from_utf8_lossy(data);
    let mut rows = csv(s.trim_start_matches('\u{feff}')).into_iter();
    let (Some(names), Some(values)) = (rows.next(), rows.next()) else { return vec![] };
    names.into_iter().zip(values).map(|(k, v)| (k.trim().to_string(), if v.is_empty() { vec![] } else { vec![v] })).collect()
}

pub fn csv(s: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell) = (vec![], vec![], String::new());
    let mut quoted = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                cell.push('"');
                it.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

fn read_fdf(data: &[u8]) -> Vec<(String, Vec<String>)> {
    use hayro_syntax::object::FromBytes;
    // Every object of the file, by number.
    let mut objs: FxHashMap<u32, Obj> = FxHashMap::default();
    let file: hayro_syntax::PdfData = data.to_vec().into();
    let mut at = 0;
    while let Some(i) = data[at..].windows(4).position(|w| w == b" obj").map(|i| i + at) {
        at = i + 4;
        let head: String = data[..i].iter().rev().take(20).map(|b| *b as char).collect::<Vec<_>>().into_iter().rev().collect();
        let num = head.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).rev().nth(1).and_then(|n| n.parse().ok());
        let rest = data[at..].trim_ascii_start();
        if let (Some(n), Some(o)) = (num, hayro_syntax::object::Object::from_bytes(rest)) {
            objs.insert(n, Obj::from_h(&o, &file));
        }
    }
    let get = |o: &Obj| -> Obj {
        match o {
            Obj::Ref(i) => objs.get(&i.num).cloned().unwrap_or_default(),
            o => o.clone(),
        }
    };
    fn walk(v: &Obj, up: &str, get: &dyn Fn(&Obj) -> Obj, out: &mut Vec<(String, Vec<String>)>, depth: u32) {
        for f in v.as_arr().unwrap_or(&[]) {
            let f = get(f);
            let Some(d) = f.as_dict() else { continue };
            let t = d.get("T").and_then(|t| get(t).text()).unwrap_or_default();
            let name = if up.is_empty() { t } else { format!("{up}.{t}") };
            if let Some(v) = d.get("V") {
                let v = match get(v) {
                    Obj::Arr(a) => a.iter().filter_map(|x| get(x).text()).collect(),
                    o => o.text().filter(|t| t != "Off").into_iter().collect(),
                };
                out.push((name.clone(), v));
            }
            if let Some(k) = d.get("Kids").filter(|_| depth < 30) {
                walk(&get(k), &name, get, out, depth + 1);
            }
        }
    }
    let mut out = vec![];
    for o in objs.values() {
        if let Some(f) = o.as_dict().and_then(|d| d.get("FDF")).map(&get)
            && let Some(d) = f.as_dict()
        {
            walk(&get(d.get("Fields").unwrap_or(&Obj::Null)), "", &get, &mut out, 0);
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#xA;", "\n")
        .replace("&#13;", "\n").replace("&#10;", "\n").replace("&amp;", "&")
}

fn read_xfdf(s: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = vec![];
    let mut path: Vec<String> = vec![];
    let mut at = 0;
    while let Some(i) = s[at..].find('<').map(|i| i + at) {
        let Some(e) = s[i..].find('>').map(|e| e + i) else { break };
        let tag = &s[i + 1..e];
        at = e + 1;
        if tag.starts_with("field ") {
            let n = tag.find("name=").and_then(|k| {
                let q = tag[k + 5..].chars().next()?;
                let r = &tag[k + 6..];
                Some(unescape(&r[..r.find(q)?]))
            });
            path.push(n.unwrap_or_default());
            if tag.ends_with('/') {
                path.pop();
            }
        } else if tag == "/field" {
            path.pop();
        } else if tag == "value" {
            let Some(end) = s[at..].find("</value>").map(|e| e + at) else { break };
            let (n, v) = (path.join("."), unescape(&s[at..end]));
            match out.iter_mut().find(|o| o.0 == n) {
                Some(o) => o.1.push(v),
                None => out.push((n, vec![v])),
            }
            at = end + 8;
        }
    }
    for o in &mut out {
        o.1.retain(|v| v != "Off");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Painter;
    #[test]
    fn a_name_stands_for_its_group() {
        let field = |n: &str| Field {
            id: Id { num: 1, gen_: 0 }, name: n.into(), tip: String::new(), kind: FieldKind::Text, flags: 0, value: vec![], default: vec![],
            options: vec![], max_len: None, align: Align::Left, widgets: vec![], scripts: Scripts::default(),
        };
        let names = ["b", "cost.rent", "cost", "costs", "cost.food.fruit", "a", "cost-x", "cost.food"];
        let mut f = Form { fields: names.iter().map(|n| field(n)).collect(), ..Default::default() };
        let slow: Vec<Vec<usize>> = ["cost", "cost.food", "a", "none"].iter().map(|n| f.under(n)).collect();
        assert_eq!(slow, [vec![1, 2, 4, 7], vec![4, 7], vec![5], vec![]]);
        f.sorted = (0..names.len()).collect();
        f.sorted.sort_by_key(|i| names[*i]);
        let quick: Vec<Vec<usize>> = ["cost", "cost.food", "a", "none"].iter().map(|n| f.under(n)).collect();
        assert_eq!(slow, quick);
    }
    #[test]
    fn make_fill_add_up_save() {
        let mut d = Doc::blank();
        let p = d.insert_blank(0, 400., 400.);
        let dress = Dress { border: Some([0.; 3]), ..Default::default() };
        let r = |y: f64| Rect::new(20., y, 220., y + 22.);
        let a = d.add_field(p, r(340.), FieldKind::Text, "net", &dress);
        d.add_field(p, r(300.), FieldKind::Text, "vat", &dress);
        let t = d.add_field(p, r(260.), FieldKind::Text, "total", &dress);
        d.add_field(p, r(220.), FieldKind::Check, "agree", &dress);
        d.add_field(p, Rect::new(20., 180., 40., 200.), FieldKind::Radio, "size", &dress);
        d.add_field(p, Rect::new(60., 180., 80., 200.), FieldKind::Radio, "size", &dress);
        d.add_field(p, r(140.), FieldKind::Combo, "city", &dress);
        let mut f = d.form();
        assert_eq!(f.fields.len(), 6);
        let mut total = f.fields[f.find("total").unwrap()].clone();
        assert_eq!(total.id, t);
        total.scripts.calc = "AFSimple_Calculate(\"SUM\", new Array (\"net\", \"vat\"));".into();
        total.scripts.format = "AFNumber_Format(2, 0, 0, 0, \"AED \", true);".into();
        d.set_field(&total);
        let mut city = f.fields[f.find("city").unwrap()].clone();
        city.options = vec![("dxb".into(), "Dubai".into()), ("auh".into(), "Abu Dhabi".into())];
        d.set_field(&city);
        f = d.form();
        let i = f.find("net").unwrap();
        assert_eq!(f.fields[i].id, a);
        d.fill(&mut f, i, vec!["1200".into()]);
        let i = f.find("vat").unwrap();
        d.fill(&mut f, i, vec!["60.5".into()]);
        for (n, v) in [("agree", "Yes"), ("size", "Choice2"), ("city", "auh")] {
            let i = f.find(n).unwrap();
            d.fill(&mut f, i, vec![v.into()]);
        }
        let e = Doc::open(d.to_bytes(&Default::default()), "").unwrap();
        let g = e.form();
        let v = |n: &str| g.fields[g.find(n).unwrap()].clone();
        assert_eq!(v("total").text(), "1260.5");
        assert_eq!(v("total").shown(), "AED 1,260.50");
        assert_eq!(v("city").shown(), "Abu Dhabi");
        assert_eq!(v("agree").text(), "Yes");
        assert_eq!(v("size").widgets.len(), 2);
        // The words are drawn: flatten and read the page.
        let mut e = e;
        let p = e.page_ids()[0];
        e.flatten(p, &|_| true);
        let s = Painter::new().text(&e, p, &Default::default()).0.plain();
        assert!(s.contains("AED 1,260.50") && s.contains("Abu Dhabi"), "{s}");
        // Data goes out and comes back in every form.
        for k in [Data::Fdf, Data::Xfdf, Data::Csv] {
            let out = d.export_form(&f, k);
            let v = read_data(&out);
            assert!(v.contains(&("vat".to_string(), vec!["60.5".to_string()])), "{k:?} {v:?}");
        }
        // Also from a table with the names on top.
        assert_eq!(d.import_form(&mut f, b"\xef\xbb\xbfcity,vat,elsewhere\r\ndxb,\"7,5\",x\r\n"), 2);
        assert_eq!(f.fields[f.find("city").unwrap()].text(), "dxb");
        d.delete_annots(p, &[a]);
        assert_eq!(d.form().fields.iter().filter(|f| f.name == "net").count(), 0);
    }
}
