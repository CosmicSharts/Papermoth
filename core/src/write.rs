//! Writing PDF files: adding changes to the end of a file, or writing it anew.

use crate::crypt::{Locker, NewLock, md5};
use crate::doc::Doc;
use crate::obj::*;
use hayro_syntax::object::{FromBytes, Object as HObject};
use rustc_hash::{FxHashMap, FxHashSet};
use std::io::{self, Write};
use std::sync::Arc;

fn write_num(o: &mut Vec<u8>, f: f64) {
    if !f.is_finite() {
        return o.push(b'0');
    }
    if f.fract() == 0. && f.abs() < 1e15 {
        let _ = write!(o, "{}", f as i64);
        return;
    }
    // Numbers read from a file come out as they were; long computed ones are rounded.
    let exact = format!("{f}");
    let digits = if f.abs() < 0.001 { 10 } else { 6 };
    let round = format!("{f:.digits$}");
    let s = if exact.len() <= 13 { &exact } else { round.trim_end_matches('0').trim_end_matches('.') };
    o.extend(if s.is_empty() || s == "-0" { "0" } else { s }.as_bytes());
}

pub(crate) fn write_name(o: &mut Vec<u8>, n: &Name) {
    o.push(b'/');
    for &b in n.as_bytes() {
        if (33..=126).contains(&b) && !b"#/%()<>[]{}".contains(&b) {
            o.push(b);
        } else {
            let _ = write!(o, "#{b:02X}");
        }
    }
}

pub(crate) fn write_string(o: &mut Vec<u8>, s: &[u8]) {
    let odd = s.iter().filter(|&&b| !(32..127).contains(&b) && !b"\n\r\t".contains(&b)).count();
    if odd * 3 > s.len() {
        o.push(b'<');
        for b in s {
            let _ = write!(o, "{b:02X}");
        }
        o.push(b'>');
    } else {
        o.push(b'(');
        for &b in s {
            match b {
                b'(' | b')' | b'\\' => o.extend([b'\\', b]),
                b'\n' => o.extend(b"\\n"),
                b'\r' => o.extend(b"\\r"),
                b'\t' => o.extend(b"\\t"),
                32..=126 => o.push(b),
                _ => {
                    let _ = write!(o, "\\{b:03o}");
                }
            }
        }
        o.push(b')');
    }
}

fn delimited(o: &Obj) -> bool {
    matches!(o, Obj::Str(_) | Obj::Name(_) | Obj::Arr(_) | Obj::Dict(_) | Obj::Stream(_))
}

/// Write an object; with a locker, its strings and stream are encrypted.
pub fn write_obj(o: &mut Vec<u8>, v: &Obj, lock: Option<(&Locker, Id)>) {
    match v {
        Obj::Null => o.extend(b"null"),
        Obj::Bool(b) => o.extend(if *b { &b"true"[..] } else { b"false" }),
        Obj::Int(i) => {
            let _ = write!(o, "{i}");
        }
        Obj::Real(f) => write_num(o, *f),
        Obj::Str(s) => match lock {
            Some((l, id)) => write_string(o, &l.string(id, s)),
            None => write_string(o, s),
        },
        Obj::Name(n) => write_name(o, n),
        Obj::Arr(a) => {
            o.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 && !delimited(x) {
                    o.push(b' ');
                }
                write_obj(o, x, lock);
            }
            o.push(b']');
        }
        Obj::Dict(d) => write_dict(o, d, lock),
        Obj::Stream(s) => {
            let plain_meta = lock.is_some_and(|(l, _)| l.0.plain_metadata) && s.dict.is("Type", "Metadata");
            let locked;
            let data = match lock {
                Some((l, id)) if !plain_meta && !s.dict.is("Type", "XRef") => {
                    locked = l.stream(id, s.data.bytes());
                    &locked[..]
                }
                _ => s.data.bytes(),
            };
            let mut d = s.dict.clone();
            d.set("Length", data.len());
            write_dict(o, &d, lock);
            o.extend(b"\nstream\n");
            o.extend(data);
            o.extend(b"\nendstream");
        }
        Obj::Ref(i) => {
            let _ = write!(o, "{} {} R", i.num, i.gen_);
        }
    }
}

fn write_dict(o: &mut Vec<u8>, d: &Dict, lock: Option<(&Locker, Id)>) {
    o.extend(b"<<");
    for (k, v) in d.iter() {
        write_name(o, k);
        if !delimited(v) {
            o.push(b' ');
        }
        // The seal of a signature is never encrypted.
        if let Obj::Str(s) = v
            && k == "Contents"
            && d.has("ByteRange")
        {
            o.push(b'<');
            for b in s {
                let _ = write!(o, "{b:02X}");
            }
            o.push(b'>');
            continue;
        }
        write_obj(o, v, lock);
    }
    o.extend(b">>");
}

/// What to do about passwords when saving.
#[derive(Clone, Debug, Default)]
pub enum Security {
    #[default]
    Keep,
    Remove,
    Lock(NewLock),
}

#[derive(Clone, Debug, Default)]
pub struct SaveOptions {
    /// Write the whole file again instead of adding the changes at the end.
    pub rewrite: bool,
    pub security: Security,
    /// Put the smaller objects in compressed groups when writing anew.
    pub loose: bool,
}

struct Count<W: Write> {
    w: W,
    at: u64,
}
impl<W: Write> Write for Count<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.w.write(b)?;
        self.at += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}

enum Place {
    Free,
    At(u64, u16),
    In(u32, u32),
}

fn xref_stream(mut entries: Vec<(u32, Place)>, id: Id, at: u64, mut d: Dict) -> Vec<u8> {
    entries.push((id.num, Place::At(at, 0)));
    entries.sort_by_key(|e| e.0);
    entries.dedup_by_key(|e| e.0);
    let mut index = vec![];
    let mut data = vec![];
    let mut run: Option<(u32, u32)> = None;
    let wide = if at > u32::MAX as u64 { 8 } else { 4 };
    let row = wide + 3;
    for (n, p) in &entries {
        match &mut run {
            Some((s, c)) if *s + *c == *n => *c += 1,
            _ => {
                if let Some((s, c)) = run.take() {
                    index.extend([Obj::from(s), Obj::from(c)]);
                }
                run = Some((*n, 1));
            }
        }
        let (t, a, b) = match p {
            Place::Free => (0u8, 0u64, 65535u16 as u32),
            Place::At(a, g) => (1, *a, *g as u32),
            Place::In(s, i) => (2, *s as u64, *i),
        };
        data.push(t);
        data.extend(&a.to_be_bytes()[8 - wide..]);
        data.extend(&b.to_be_bytes()[2..]);
    }
    if let Some((s, c)) = run {
        index.extend([Obj::from(s), Obj::from(c)]);
    }
    // Rows of numbers pack far better when each row holds the difference from the last.
    let mut up = vec![];
    let mut prev = vec![0u8; row];
    for r in data.chunks_exact(row) {
        up.push(2);
        up.extend(r.iter().zip(&prev).map(|(a, b)| a.wrapping_sub(*b)));
        prev.copy_from_slice(r);
    }
    let size = entries.last().map_or(1, |e| e.0 + 1);
    d.set("Type", name("XRef"));
    d.set("Size", d.get("Size").and_then(Obj::as_i64).unwrap_or(0).max(size as i64));
    d.set("W", nums(&[1., wide as f64, 2.]));
    d.set("Index", index);
    d.set("Filter", name("FlateDecode"));
    d.set("DecodeParms", dict! {"Predictor" => 12, "Columns" => row});
    let mut o = vec![];
    let _ = write!(o, "{} 0 obj\n", id.num);
    write_obj(&mut o, &Obj::from(Stream::raw(d, deflate(&up))), None);
    let _ = write!(o, "\nendobj\nstartxref\n{at}\n%%EOF\n");
    o
}

/// Where the last cross-reference section of a file starts.
fn last_startxref(b: &[u8]) -> Option<u64> {
    let i = b.windows(9).rposition(|w| w == b"startxref")?;
    let t: String = b[i + 9..]
        .iter()
        .skip_while(|c| c.is_ascii_whitespace())
        .take_while(|c| c.is_ascii_digit())
        .map(|&c| c as char)
        .collect();
    t.parse().ok()
}

impl Doc {
    /// Whether changes can simply be added to the end of the file.
    pub fn can_append(&self) -> bool {
        !self.is_whole()
            && !self.base.xref.repaired()
            && self.base.data.as_ref().starts_with(b"%PDF-")
            && last_startxref(self.base.data.as_ref()).is_some()
            && self.in_file(self.root())
    }

    fn new_id(&self, seed: &[u8]) -> Vec<u8> {
        md5(&[seed, &self.rev().to_le_bytes(), &crate::crypt::random::<16>()]).to_vec()
    }
    /// The two parts of the file identifier.
    pub fn file_id(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        let ids = self.key(&self.trailer, "ID");
        let a = ids.as_arr()?;
        Some((a.first()?.as_str()?.to_vec(), a.get(1)?.as_str()?.to_vec()))
    }

    pub fn to_bytes(&self, o: &SaveOptions) -> Vec<u8> {
        let mut v = vec![];
        self.save(&mut v, o).expect("writing to memory");
        v
    }

    pub fn save(&self, w: &mut impl Write, o: &SaveOptions) -> io::Result<()> {
        if o.rewrite || !matches!(o.security, Security::Keep) || !self.can_append() {
            self.write_anew(w, o)
        } else {
            w.write_all(self.base.data.as_ref())?;
            w.write_all(&self.additions())
        }
    }

    /// Only the bytes that saving adds after the end of the original file.
    pub fn additions(&self) -> Vec<u8> {
        let file = self.base.data.as_ref();
        if self.edits.is_empty() {
            return vec![];
        }
        let keep = self.wanted();
        let lock = self.base.crypt.clone().map(Locker);
        let mut out = vec![];
        if !file.ends_with(b"\n") {
            out.push(b'\n');
        }
        let start = file.len() as u64;
        let mut entries: Vec<(u32, Place)> = vec![];
        let mut edits: Vec<_> = self.edits.iter().filter(|(i, _)| keep.contains(i)).collect();
        edits.sort_by_key(|e| *e.0);
        for (id, e) in edits {
            match e {
                Some(e) => {
                    entries.push((id.num, Place::At(start + out.len() as u64, id.gen_)));
                    let _ = write!(out, "{} {} obj\n", id.num, id.gen_);
                    match &lock {
                        Some(l) => write_obj(&mut out, &e.obj, Some((l, *id))),
                        None => out.extend(e.bytes().iter()),
                    }
                    out.extend(b"\nendobj\n");
                }
                None => entries.push((id.num, Place::Free)),
            }
        }
        let prev = last_startxref(file).unwrap_or(0);
        let top = self
            .base
            .xref
            .ids()
            .last()
            .map_or(0, |i| i.obj_number)
            .max(entries.iter().map(|e| e.0).max().unwrap_or(0));
        let mut t = self.trailer.as_ref().clone();
        t.set("Prev", prev as i64);
        let id0 = self.file_id().map_or_else(|| self.new_id(b"first"), |i| i.0);
        t.set("ID", vec![Obj::Str(id0), Obj::Str(self.new_id(b"next"))]);
        let at = start + out.len() as u64;
        let table = file
            .get(prev as usize..)
            .is_some_and(|b| b.trim_ascii_start().starts_with(b"xref"));
        if table {
            entries.sort_by_key(|e| e.0);
            out.extend(b"xref\n");
            let mut i = 0;
            while i < entries.len() {
                let mut n = 1;
                while i + n < entries.len() && entries[i + n].0 == entries[i].0 + n as u32 {
                    n += 1;
                }
                let _ = write!(out, "{} {n}\n", entries[i].0);
                for e in &entries[i..i + n] {
                    let _ = match e.1 {
                        Place::At(a, g) => write!(out, "{a:010} {g:05} n \n"),
                        _ => write!(out, "0000000000 65535 f \n"),
                    };
                }
                i += n;
            }
            t.set("Size", top as i64 + 1);
            out.extend(b"trailer\n");
            write_obj(&mut out, &Obj::Dict(t), None);
            let _ = write!(out, "\nstartxref\n{at}\n%%EOF\n");
        } else {
            t.set("Size", top as i64 + 2);
            out.extend(xref_stream(entries, Id::new(top + 1), at, t));
        }
        out
    }

    /// Changed objects that the document still uses.
    fn wanted(&self) -> FxHashSet<Id> {
        let mut keep = FxHashSet::default();
        let mut todo = vec![];
        let see = |id: Id, keep: &mut FxHashSet<Id>, todo: &mut Vec<Id>| {
            if self.edits.contains_key(&id) && keep.insert(id) {
                todo.push(id);
            }
        };
        for (_, o) in self.trailer.iter() {
            o.refs(&mut |i| see(i, &mut keep, &mut todo));
        }
        for (id, _) in &self.edits {
            if self.in_file(*id) {
                see(*id, &mut keep, &mut todo);
            }
        }
        while let Some(id) = todo.pop() {
            if let Some(Some(e)) = self.edits.get(&id) {
                e.obj.refs(&mut |i| see(i, &mut keep, &mut todo));
            }
        }
        keep
    }

    /// Everything the document uses, in reading order.
    pub fn used_objects(&self) -> Vec<Id> {
        let mut seen: FxHashSet<Id> = FxHashSet::default();
        let mut order = vec![];
        let mut stack: Vec<Id> = vec![];
        for (k, o) in self.trailer.iter() {
            if k != "Encrypt" {
                o.refs(&mut |i| stack.push(i));
            }
        }
        stack.reverse();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let o = self.get_once(id);
            if o.is_null() {
                continue;
            }
            order.push(id);
            let from = stack.len();
            o.refs(&mut |i| {
                if !seen.contains(&i) {
                    stack.push(i);
                }
            });
            stack[from..].reverse();
        }
        order
    }

    fn write_anew(&self, w: &mut impl Write, o: &SaveOptions) -> io::Result<()> {
        let mut w = Count { w, at: 0 };
        let order = self.used_objects();
        let mut map: FxHashMap<Id, Id> = FxHashMap::default();
        for (i, id) in order.iter().enumerate() {
            map.insert(*id, Id::new(i as u32 + 1));
        }
        let mut next = order.len() as u32 + 1;
        let id0 = self.file_id().map_or_else(|| self.new_id(b"first"), |i| i.0);
        let (lock, enc) = match &o.security {
            Security::Remove => (None, None),
            Security::Lock(n) => {
                let (d, l) = n.make(&id0);
                (Some(l), Some(d))
            }
            Security::Keep => match (&self.base.crypt, self.base.xref.encrypt_dict_bytes()) {
                (Some(c), Some(b)) => {
                    let d = hayro_syntax::object::Dict::from_bytes(b)
                        .map(|d| Obj::from_h(&HObject::Dict(d), &self.base.data));
                    match d {
                        Some(Obj::Dict(d)) => (Some(Locker(c.clone())), Some(d)),
                        _ => (None, None),
                    }
                }
                _ => (None, None),
            },
        };
        use hayro_syntax::PdfVersion as V;
        let v = match self.base.version {
            _ if matches!(&o.security, Security::Lock(l) if l.strong) => "2.0",
            V::Pdf20 => "2.0",
            _ => "1.7",
        };
        write!(w, "%PDF-{v}\n%\u{e2}\u{e3}\u{cf}\u{d3}\n")?;
        let mut entries = vec![(0, Place::Free)];
        let mut group: Vec<(u32, Vec<u8>)> = vec![];
        let mut buf = vec![];
        let root = self.root();
        let flush = |group: &mut Vec<(u32, Vec<u8>)>,
                         entries: &mut Vec<(u32, Place)>,
                         w: &mut Count<_>,
                         next: &mut u32|
         -> io::Result<()> {
            if group.is_empty() {
                return Ok(());
            }
            let id = Id::new(*next);
            *next += 1;
            let mut head = vec![];
            let mut body = vec![];
            for (i, (n, b)) in group.iter().enumerate() {
                let _ = write!(head, "{n} {} ", body.len());
                body.extend(b);
                body.push(b'\n');
                entries.push((*n, Place::In(id.num, i as u32)));
            }
            let first = head.len();
            head.extend(body);
            let d = dict! {"Type" => name("ObjStm"), "N" => group.len(), "First" => first};
            entries.push((id.num, Place::At(w.at, 0)));
            let mut b = vec![];
            let _ = write!(b, "{} 0 obj\n", id.num);
            write_obj(&mut b, &Obj::from(Stream::new(d, &head)), lock.as_ref().map(|l| (l, id)));
            b.extend(b"\nendobj\n");
            w.write_all(&b)?;
            group.clear();
            Ok(())
        };
        for id in &order {
            let n = map[id];
            let ob = self.get_once(*id).map_refs(&mut |i| map.get(&i).map_or(Obj::Null, |i| Obj::Ref(*i)));
            let alone = o.loose || matches!(ob, Obj::Stream(_)) || ob.as_dict().is_some_and(|d| d.has("ByteRange")) || (*id == root && enc.is_some());
            if alone {
                buf.clear();
                let _ = write!(buf, "{} 0 obj\n", n.num);
                write_obj(&mut buf, &ob, lock.as_ref().map(|l| (l, n)));
                buf.extend(b"\nendobj\n");
                entries.push((n.num, Place::At(w.at, 0)));
                w.write_all(&buf)?;
            } else {
                let mut b = vec![];
                write_obj(&mut b, &ob, None);
                group.push((n.num, b));
                if group.len() == 200 {
                    flush(&mut group, &mut entries, &mut w, &mut next)?;
                }
            }
        }
        flush(&mut group, &mut entries, &mut w, &mut next)?;
        let mut t = Dict::new();
        for (k, v) in self.trailer.iter() {
            if k == "Root" || k == "Info" {
                let v = v.map_refs(&mut |i| map.get(&i).map_or(Obj::Null, |i| Obj::Ref(*i)));
                if !v.is_null() {
                    t.set_name(k.clone(), v);
                }
            }
        }
        t.set("ID", vec![Obj::Str(id0), Obj::Str(self.new_id(b"anew"))]);
        if let Some(d) = enc {
            let id = Id::new(next);
            next += 1;
            entries.push((id.num, Place::At(w.at, 0)));
            let mut b = vec![];
            let _ = write!(b, "{} 0 obj\n", id.num);
            write_obj(&mut b, &Obj::Dict(d), None);
            b.extend(b"\nendobj\n");
            w.write_all(&b)?;
            t.set("Encrypt", id);
        }
        let at = w.at;
        w.write_all(&xref_stream(entries, Id::new(next), at, t))?;
        w.flush()
    }

    /// Write anew into memory and open the result: a clean document with the same content.
    pub fn renewed(&self, o: &SaveOptions, password: &str) -> Result<Doc, crate::doc::OpenError> {
        let mut o = o.clone();
        o.rewrite = true;
        Doc::open(self.to_bytes(&o), password)
    }
}

/// Copy an object and all it uses from one document into another.
pub struct Importer<'a> {
    pub from: &'a Doc,
    pub map: FxHashMap<Id, Id>,
    /// Objects that are not copied; references to them become null.
    pub skip: FxHashSet<Id>,
}

impl<'a> Importer<'a> {
    pub fn new(from: &'a Doc) -> Self {
        Self { from, map: Default::default(), skip: Default::default() }
    }
    /// One that leaves out the pages themselves, when only what is on them is wanted.
    pub fn for_pages(from: &'a Doc) -> Self {
        let mut i = Self::new(from);
        i.skip.extend(from.page_ids().iter().copied());
        i.skip.insert(from.root());
        i
    }
    /// Copy a value; what it refers to is copied too.
    pub fn value(&mut self, to: &mut Doc, o: &Obj) -> Obj {
        let mut todo = vec![];
        let r = self.shallow(to, o, &mut todo);
        self.finish(to, todo);
        r
    }
    fn shallow(&mut self, to: &mut Doc, o: &Obj, todo: &mut Vec<(Id, Id)>) -> Obj {
        o.map_refs(&mut |i| {
            if let Some(n) = self.map.get(&i) {
                return Obj::Ref(*n);
            }
            if self.skip.contains(&i) || !self.from.exists(i) {
                return Obj::Null;
            }
            let n = to.reserve();
            self.map.insert(i, n);
            todo.push((i, n));
            Obj::Ref(n)
        })
    }
    fn finish(&mut self, to: &mut Doc, mut todo: Vec<(Id, Id)>) {
        while let Some((old, new)) = todo.pop() {
            let o: Arc<Obj> = self.from.get_once(old);
            let v = self.shallow(to, &o, &mut todo);
            to.set(new, v);
        }
    }
}
