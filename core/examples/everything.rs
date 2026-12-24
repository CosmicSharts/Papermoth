//! Makes every kind of change to every file of a list, each on a copy of its own, and looks for damage.
//! Long documents are tried on eight of their pages. Nothing is written to the disk.
//! everything <list.txt> [seconds] [threads] [jobs, with commas]
use kurbo::{Rect, Vec2};
use papermoth_core::annots::{Annot, Kind};
use papermoth_core::blocks::Block;
use papermoth_core::content::Scene;
use papermoth_core::export::{self, Book};
use papermoth_core::forms::{Data, FieldKind};
use papermoth_core::marks::{self, Facts, Header, Mark, Watermark};
use papermoth_core::redact::{self, Cover, Hidden};
use papermoth_core::render::{Paint, Painter};
use papermoth_core::text::MADE;
use papermoth_core::*;
use papermoth_core::{access, compare, detect, impose, layout, optimize, pages, search, share, zipped};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Answer = Result<(), String>;

struct Work<'a> {
    d: &'a Doc,
    p: &'a mut Painter,
    ids: Vec<Id>,
}

/// How many dots of two pictures differ by more than `by`, in thousandths of all.
fn apart(a: &render::Tile, b: &render::Tile, by: u8) -> f64 {
    if (a.w, a.h) != (b.w, b.h) {
        return 1000.;
    }
    let n = a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > by)).count();
    n as f64 * 1000. / (a.w as f64 * a.h as f64)
}

impl Work<'_> {
    fn shot(&mut self, d: &Doc, page: Id) -> render::Tile {
        self.p.whole(d, page, 0.7, &Paint::default())
    }
    /// The pages of another document must look like these.
    fn same(&mut self, e: &Doc, by: u8, most: f64) -> Answer {
        let v = e.page_ids();
        if v.len() != self.ids.len() {
            return Err(format!("{} pages, not {}", v.len(), self.ids.len()));
        }
        let mut at = vec![0, v.len() / 2, v.len() - 1];
        at.dedup();
        for i in at {
            let (a, b) = (self.shot(&self.d.clone(), self.ids[i]), self.shot(e, v[i]));
            let k = apart(&a, &b, by);
            if k > most {
                return Err(format!("page {}: {k:.2} ‰ of the picture differ", i + 1));
            }
        }
        Ok(())
    }
}

fn again(d: &Doc) -> Result<Doc, String> {
    let e = Doc::open(d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() }), "").map_err(|e| format!("does not open again: {e:?}"))?;
    if e.was_repaired() { Err("needed repair".into()) } else { Ok(e) }
}

/// Every letter and where it stands, in tenths of a point.
fn places(s: &Scene, which: &dyn Fn(usize) -> bool) -> BTreeMap<(String, i64, i64), i64> {
    let mut m = BTreeMap::new();
    for (i, g) in s.glyphs.iter().enumerate() {
        if which(i) && !s.str(g).trim().is_empty() {
            *m.entry((s.str(g).to_string(), (g.p.x * 10.).round() as i64, (g.p.y * 10.).round() as i64)).or_default() += 1;
        }
    }
    m
}
/// How many of those are not there any more. A tenth more or less is the same place.
fn gone(was: &BTreeMap<(String, i64, i64), i64>, now: &BTreeMap<(String, i64, i64), i64>) -> usize {
    was.iter().filter(|((t, x, y), _)| !(-1..=1).any(|a| (-1..=1).any(|b| now.contains_key(&(t.clone(), x + a, y + b))))).count()
}

fn lossless(w: &mut Work) -> Answer {
    let mut d = w.d.clone();
    optimize::optimize(&mut d, w.p, &optimize::Options::lossless(), &mut |_| true);
    let (a, b) = (w.d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() }).len(), d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() }).len());
    if b > a + 500 {
        return Err(format!("grew from {a} to {b}"));
    }
    let e = again(&d)?;
    w.same(&e, 2, 0.)
}
fn smaller(w: &mut Work) -> Answer {
    let mut d = w.d.clone();
    optimize::optimize(&mut d, w.p, &optimize::Options::usual(), &mut |_| true);
    let e = again(&d)?;
    w.same(&e, 60, 10.)
}
fn extract(w: &mut Work) -> Answer {
    let d = w.d.extract(&w.ids);
    let e = again(&d)?;
    w.same(&e, 2, 0.)
}
fn join(w: &mut Work) -> Answer {
    let one = Arc::new(w.d.clone());
    let d = pages::combine(&[(one.clone(), w.ids.clone(), "One".into()), (one, w.ids.clone(), "Two".into())], true);
    let e = again(&d)?;
    let v = e.page_ids();
    if v.len() != w.ids.len() * 2 {
        return Err(format!("{} pages, not {}", v.len(), w.ids.len() * 2));
    }
    for (i, k) in [(0, 0), (0, w.ids.len())] {
        let (a, b) = (w.shot(&w.d.clone(), w.ids[i]), w.shot(&e, v[k]));
        let far = apart(&a, &b, 2);
        if far > 0. {
            return Err(format!("page {}: {far:.2} ‰ of the picture differ", k + 1));
        }
    }
    Ok(())
}
fn marked(w: &mut Work) -> Answer {
    let mut d = w.d.clone();
    let mut h = Header { words: Default::default(), look: Default::default(), margin: [36.; 4], mirror: false };
    h.words[1] = "{page} of {pages}".into();
    let n = w.ids.len();
    let facts = Facts { first: 1, ..Default::default() };
    marks::add_header(&mut d, &w.ids, &h, Mark::Header, &facts, 0, n);
    marks::add_watermark(&mut d, &w.ids, &Watermark::default(), Mark::Watermark, &facts, 0, n);
    let (a, b) = (w.shot(&w.d.clone(), w.ids[0]), w.shot(&d, w.ids[0]));
    if apart(&a, &b, 2) == 0. {
        return Err("the watermark is not to be seen".into());
    }
    let mut e = again(&d)?;
    let v = e.page_ids().to_vec();
    let k = (marks::remove(&mut e, &v, Mark::Header), marks::remove(&mut e, &v, Mark::Watermark));
    if k != (n, n) {
        return Err(format!("{k:?} marks taken off, not {n} of each"));
    }
    w.same(&e, 2, 0.)
}
fn flatten(w: &mut Work) -> Answer {
    let mut d = w.d.clone();
    for p in &w.ids {
        d.flatten(*p, &|a| !matches!(a.kind, Kind::Link | Kind::Popup));
    }
    let e = again(&d)?;
    w.same(&e, 40, 0.5)
}
fn clean(w: &mut Work) -> Answer {
    let mut d = w.d.clone();
    let v: Vec<Hidden> = Hidden::ALL.into_iter().filter(|h| h.usual()).collect();
    redact::sanitize(&mut d, w.p, &v, &mut |_| true);
    let e = again(&d)?;
    w.same(&e, 2, 0.)
}
fn exported(w: &mut Work) -> Answer {
    let b = Book::read(w.d, w.p, &w.ids, &layout::Taste::default(), true, false, &mut |_| true).ok_or("stopped")?;
    // Lines that come again are said once, so what counts is that no word is lost.
    let mut words: std::collections::BTreeSet<String> = Default::default();
    for i in &w.ids {
        words.extend(w.p.text(w.d, *i, &Default::default()).0.plain().split(|c: char| !c.is_alphanumeric()).filter(|t| t.chars().count() > 1).map(String::from));
    }
    let long = |v: &[&String]| v.iter().map(|t| t.chars().count()).sum::<usize>();
    let all = long(&words.iter().collect::<Vec<_>>());
    let lost = |t: &str| -> Option<String> {
        let t: String = t.chars().filter(|c| c.is_alphanumeric()).collect();
        let v: Vec<&String> = words.iter().filter(|w| !t.contains(w.as_str()) && !w.chars().all(char::is_numeric)).collect();
        (all > 60 && long(&v) * 10 > all).then(|| format!("{} of {all} letters lost, such as {:?}", long(&v), v.iter().take(6).collect::<Vec<_>>()))
    };
    let mine = lost(&export::text(&b));
    // Word files get headers and footers, and what is in them has to come back.
    let c = Book::read(w.d, w.p, &w.ids, &layout::Taste::default(), true, true, &mut |_| true).ok_or("stopped")?;
    let file = export::word(&c);
    let back = papermoth_core::create::word(&file, &Default::default())?;
    let mut say = String::new();
    for s in &back {
        let strips = [Some(&s.strips.all), s.strips.even.as_ref(), s.strips.first.as_ref()];
        let v = strips.into_iter().flatten().flatten().flat_map(|s| &s.blocks).chain(&s.blocks);
        for b in v {
            match b {
                papermoth_core::flow::Block::Para(p) => say += &(p.mark.as_ref().map(|m| m.text.clone()).unwrap_or_default() + &p.text() + "\n"),
                papermoth_core::flow::Block::Table(t) => t.rows.iter().flatten().flat_map(|c| &c.paras).for_each(|p| say += &(p.text() + "\n")),
                _ => {}
            }
        }
    }
    let theirs = lost(&say);
    for (n, z) in [("Word", file), ("Excel", export::workbook(&b, export::Sheets::All))] {
        let parts = zipped::read(&z).ok_or(format!("{n}: not a file"))?;
        for (name, data) in &parts {
            if (name.ends_with(".xml") || name.ends_with(".rels")) && roxmltree::Document::parse(&String::from_utf8_lossy(data)).is_err() {
                return Err(format!("{n}: {name} is broken"));
            }
        }
    }
    export::html(&b, "");
    export::markdown(&b, "p");
    // Written on pages anew, the headers must not get in the way of anything.
    let mut d = Doc::blank();
    papermoth_core::flow::put_sections(&mut d, &back);
    match (mine, theirs) {
        (Some(e), _) => Err(e),
        (_, Some(e)) => Err(format!("Word: {e}")),
        _ => Ok(()),
    }
}
/// How many letters there are. Spaces do not count: a line that is broken elsewhere needs fewer or more.
fn seen(t: &papermoth_core::text::PageText) -> usize {
    t.plain().chars().filter(|c| !c.is_whitespace()).count()
}
fn edited(w: &mut Work) -> Answer {
    let off = Default::default();
    let mut bad = vec![];
    for page in [w.ids[0], w.ids[w.ids.len() / 2]] {
        let (t, s) = w.p.text(w.d, page, &off);
        let s = Arc::new(s);
        for which in 0..t.blocks.len().min(12) {
            let Some(mut b) = Block::open(w.d, w.p, page, &t, &s, which) else { continue };
            // The same letters in another order, so that the font has them all.
            let c: Vec<(usize, char)> = b.text.char_indices().collect();
            let Some(i) = (1..c.len().saturating_sub(3)).find(|i| c[i - 1..i + 3].iter().all(|x| x.1.is_ascii_alphabetic()) && c[*i].1 != c[i + 1].1) else { continue };
            let mut new = b.text.clone();
            new.replace_range(c[i].0..c[i + 2].0, &format!("{}{}", c[i + 1].1, c[i].1));
            let word: String = new.chars().skip(i - 1).take(4).collect();
            b.retext(&new);
            let mut e = w.d.clone();
            b.apply(&mut e);
            let (t2, s2) = w.p.text(&e, page, &off);
            // What is not of this paragraph stays, and so do its lines above the changed one.
            let l = &t.blocks[which].lines;
            let of = t.lines[l.start].chars.start..t.lines[l.end - 1].chars.end;
            let mine: std::collections::HashSet<u32> = of.clone().map(|k| t.chars[k].glyph).filter(|g| *g != MADE).collect();
            let k = gone(&places(&s, &|k| !mine.contains(&(k as u32))), &places(&s2, &|_| true));
            if k > 0 {
                bad.push(format!("“{word}”: {k} letters elsewhere moved"));
            } else if !t2.plain().contains(&word) {
                bad.push(format!("“{word}” cannot be read"));
            } else if seen(&t2) != seen(&t) {
                bad.push(format!("“{word}”: {} letters became {}", seen(&t), seen(&t2)));
            }
        }
    }
    if bad.is_empty() { Ok(()) } else { Err(bad.join("; ")) }
}
fn blacked(w: &mut Work) -> Answer {
    let page = w.ids[0];
    let (t, s) = w.p.text(w.d, page, &Default::default());
    if t.lines.is_empty() {
        return Ok(());
    }
    let l = &t.lines[t.lines.len() / 2].chars;
    let q = t.quads(l.start + l.len() / 3..l.end - l.len() / 3);
    let Some(r) = q.iter().flatten().map(|p| Rect::from_points(*p, *p)).reduce(|a, b| a.union(b)) else { return Ok(()) };
    if r.area() == 0. {
        return Ok(());
    }
    let mut d = w.d.clone();
    let got = redact::clear(&mut d, w.p, page, &[(r, Cover::default())]);
    if got.left > 0 {
        return Err(format!("{} letters are still there", got.left));
    }
    let e = again(&d)?;
    let near = r.inflate(12., 12.);
    let far = places(&s, &|k| !near.contains(s.glyphs[k].p));
    let k = gone(&far, &places(&w.p.scene(&e, e.page_ids()[0], false, &Default::default()), &|_| true));
    if k > 0 { Err(format!("{k} letters elsewhere went too")) } else { Ok(()) }
}
fn against_itself(w: &mut Work) -> Answer {
    let r = compare::compare(w.d, &w.d.clone(), w.p, &Default::default(), &mut || true).ok_or("stopped")?;
    if r.changes.is_empty() { Ok(()) } else { Err(format!("{} changes against itself", r.changes.len())) }
}
fn turned(w: &mut Work) -> Answer {
    let mut d = w.d.clone();
    for p in &w.ids {
        d.rotate_page(*p, 90);
        d.rotate_page(*p, -90);
        let (x, y) = d.page_size(*p);
        d.crop_page(*p, Rect::new(x * 0.1, y * 0.1, x * 0.9, y * 0.9));
        d.uncrop_page(*p);
    }
    // A page that was cropped from the start is whole afterwards.
    if w.ids.iter().any(|p| w.d.crop_box(*p) != w.d.media_box(*p)) { Ok(()) } else { w.same(&d, 2, 0.) }
}
fn filled(w: &mut Work) -> Answer {
    if !w.d.has_form() {
        return Ok(());
    }
    let mut d = w.d.clone();
    let mut f = d.form();
    let Some(i) = f.fields.iter().position(|f| f.kind == FieldKind::Text && f.scripts == Default::default() && f.max_len.is_none_or(|m| m > 5) && !f.widgets.is_empty()) else { return Ok(()) };
    d.fill(&mut f, i, vec!["Papermoth".into()]);
    let e = again(&d)?;
    let g = e.form();
    let n = f.fields[i].name.clone();
    let now = g.find(&n).map(|k| g.fields[k].value.clone());
    if now != Some(vec!["Papermoth".to_string()]) {
        return Err(format!("{n} is {now:?}"));
    }
    for k in [Data::Fdf, Data::Xfdf, Data::Csv] {
        let b = e.export_form(&g, k);
        let mut x = w.d.clone();
        let mut h = x.form();
        x.import_form(&mut h, &b);
        if h.fields[i].value != ["Papermoth"] {
            return Err(format!("{n} did not come back"));
        }
    }
    Ok(())
}
fn commented(w: &mut Work) -> Answer {
    let page = w.ids[0];
    let c = w.d.crop_box(page).center();
    let r = Rect::from_center_size(c, (120., 60.));
    let mut d = w.d.clone();
    for (n, kind) in [Kind::Note, Kind::Text, Kind::Square, Kind::Circle, Kind::Highlight, Kind::Ink, Kind::Line].into_iter().enumerate() {
        let r = r + Vec2::new(n as f64 * 3., 0.);
        let a = Annot {
            page,
            kind,
            rect: r,
            contents: format!("Über {n} – فكرة"),
            author: "Tester".into(),
            color: Some([1., 0.8, 0.]),
            quads: vec![Annot::quad_of(r)],
            points: vec![r.origin(), r.center()],
            ink: vec![vec![r.origin(), r.center(), kurbo::Point::new(r.x1, r.y0)]],
            ..Default::default()
        };
        d.add_annot(page, &a);
    }
    let of = |a: &Annot| a.author == "Tester";
    for b in [share::to_fdf(&d, "x.pdf", &of), share::to_xfdf(&d, "x.pdf", &of).into_bytes()] {
        let mut e = w.d.clone();
        let n = share::take_in(&mut e, &b)?;
        if n.added != 7 {
            return Err(format!("{n:?}"));
        }
        let v: Vec<Annot> = e.annots(page).into_iter().filter(|a| of(a)).collect();
        if v.iter().any(|a| !a.contents.starts_with("Über") || !a.contents.ends_with("فكرة")) {
            return Err("the words of a comment changed".into());
        }
    }
    again(&d).map(|_| ())
}
fn found(w: &mut Work) -> Answer {
    for page in w.ids.clone() {
        let (t, _) = w.p.text(w.d, page, &Default::default());
        for l in t.lines.iter().step_by(7) {
            let line = t.string(l.chars.clone(), false);
            let Some(word) = line.split_whitespace().filter(|x| x.chars().count() > 3 && x.chars().all(char::is_alphanumeric)).max_by_key(|x| x.len()) else { continue };
            let q = search::Query { words: word.into(), ..Default::default() };
            if !search::find(&t, &q).iter().any(|r| r.start >= l.chars.start && r.end <= l.chars.end) {
                return Err(format!("“{word}” is not found where it stands"));
            }
        }
    }
    Ok(())
}
fn fields(w: &mut Work) -> Answer {
    let mut d = w.d.clone();
    for page in &w.ids {
        let v = detect::find(w.d, w.p, *page);
        detect::add(&mut d, *page, &v);
    }
    again(&d).map(|_| ())
}
fn checked(w: &mut Work) -> Answer {
    access::check(w.d, w.p, &mut |_| true);
    access::headings(w.d, w.p, &mut |_| true);
    redact::examine(w.d, w.p, &mut |_| true);
    optimize::audit(w.d);
    Ok(())
}
fn sheets(w: &mut Work) -> Answer {
    let o = impose::Options {
        paper: impose::Paper { w: 595., h: 842., edge: [12.; 4] },
        fit: impose::Fit::Shrink,
        turn: true,
        center: true,
        plan: impose::Plan::Many { cols: 2, rows: 2, down: false, rtl: false, lines: true },
        extras: impose::Extras::All,
    };
    let all: Vec<usize> = (0..w.ids.len()).collect();
    let v = impose::plan(&all, &|i| w.d.page_size(w.ids[i]), &o);
    let d = impose::make(w.d, &v, &o, &Default::default(), true, &mut || true).ok_or("nothing came")?;
    let e = again(&d)?;
    if e.page_count() != v.len() || v.len() != all.len().div_ceil(4) {
        return Err(format!("{} sheets", e.page_count()));
    }
    let t = w.shot(&e, e.page_ids()[0]);
    let a = w.shot(&w.d.clone(), w.ids[0]);
    let ink = |t: &render::Tile| t.rgba.chunks_exact(4).filter(|c| c[..3].iter().any(|v| *v < 200)).count();
    if ink(&a) > 500 && ink(&t) == 0 { Err("the sheet is empty".into()) } else { Ok(()) }
}

const JOBS: [(&str, fn(&mut Work) -> Answer); 18] = [
    ("extract", extract),
    ("join", join),
    ("lossless", lossless),
    ("smaller", smaller),
    ("marks", marked),
    ("flatten", flatten),
    ("clean", clean),
    ("export", exported),
    ("edit", edited),
    ("redact", blacked),
    ("compare", against_itself),
    ("turn", turned),
    ("fill", filled),
    ("comments", commented),
    ("find", found),
    ("fields", fields),
    ("check", checked),
    ("sheets", sheets),
];

#[derive(Default)]
struct Sum {
    runs: usize,
    all: Duration,
    longest: Duration,
    file: String,
    bad: Vec<String>,
}

fn main() {
    let mut a = std::env::args().skip(1);
    let list = std::fs::read_to_string(a.next().unwrap()).unwrap();
    let secs: u64 = a.next().map_or(60, |s| s.parse().unwrap());
    let threads: usize = a.next().map_or(3, |s| s.parse().unwrap());
    let only = a.next().unwrap_or_default();
    let jobs: Vec<_> = JOBS.iter().filter(|j| only.is_empty() || only.split(',').any(|o| o == j.0)).collect();
    let files: Vec<&str> = list.lines().collect();
    let next = AtomicUsize::new(0);
    let sums: Mutex<BTreeMap<&str, Sum>> = Mutex::default();
    let t = Instant::now();
    std::panic::set_hook(Box::new(|p| {
        LAST.with(|l| *l.borrow_mut() = p.location().map(|l| format!("{}:{}", l.file().rsplit("papermoth").next().unwrap_or(""), l.line())).unwrap_or_default());
    }));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut p = Painter::new();
                while t.elapsed() < Duration::from_secs(secs) {
                    let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                    let Ok(d) = std::fs::read(f).map_err(|_| ()).and_then(|b| Doc::open(b, "").map_err(|_| ())) else { continue };
                    let n = d.page_count();
                    if n == 0 {
                        continue;
                    }
                    let d = if n > 8 {
                        let v = d.page_ids();
                        d.extract(&(0..8).map(|i| v[i * (n - 1) / 7]).collect::<Vec<_>>())
                    } else {
                        d
                    };
                    for (name, job) in &jobs {
                        let began = Instant::now();
                        let r = catch_unwind(AssertUnwindSafe(|| job(&mut Work { d: &d, p: &mut p, ids: d.page_ids().to_vec() })));
                        let took = began.elapsed();
                        let bad = match r {
                            Ok(Ok(())) => None,
                            Ok(Err(e)) => Some(e),
                            Err(e) => {
                                p = Painter::new();
                                let what = e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                                Some(format!("PANIC at {}: {what}", LAST.with(|l| l.borrow().clone())))
                            }
                        };
                        let mut m = sums.lock().unwrap();
                        let x = m.entry(name).or_default();
                        x.runs += 1;
                        x.all += took;
                        if took > x.longest {
                            x.longest = took;
                            x.file = f.to_string();
                        }
                        if let Some(b) = bad {
                            x.bad.push(format!("{f}\n        {}", b.chars().take(400).collect::<String>()));
                        }
                    }
                }
            });
        }
    });
    println!("{} of {} files in {:?}", next.load(Ordering::Relaxed).min(files.len()), files.len(), t.elapsed());
    let m = sums.lock().unwrap();
    for (n, x) in m.iter() {
        println!("{n:<9} {:>5} runs {:>4} bad, {:>6.1} ms each, longest {:>6.0} ms {}", x.runs, x.bad.len(), x.all.as_secs_f64() * 1000. / x.runs as f64, x.longest.as_secs_f64() * 1000., x.file.rsplit('/').next().unwrap_or(""));
    }
    for (n, x) in m.iter().filter(|x| !x.1.bad.is_empty()) {
        println!("== {n}");
        for b in x.bad.iter().take(25) {
            println!("  {b}");
        }
    }
}
thread_local! { static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
