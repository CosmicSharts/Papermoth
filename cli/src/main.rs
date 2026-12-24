//! Papermoth without a window: the same engine for scripts and long lists of files.

use papermoth_core::compare;
use papermoth_core::create;
use papermoth_core::export::{self, Book, Sheets};
use papermoth_core::forms::Data;
use papermoth_core::images::{self, Pixels};
use papermoth_core::layout::Taste;
use papermoth_core::marks::{self, Facts, Header, Look, Mark, Source, Watermark};
use papermoth_core::optimize::{self, Level};
use papermoth_core::pages::{self, Split, read_pages};
use papermoth_core::par;
use papermoth_core::redact::{self, Hidden};
use papermoth_core::render::{Paint, Painter};
use papermoth_core::search::{self, Query};
use papermoth_core::write::{SaveOptions, Security};
use papermoth_core::{Doc, Id, OpenError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const HELP: &str = "\
papermoth-cli: work on PDF files from the command line. Nothing is sent anywhere.

  papermoth-cli info FILE…                      what a file is: pages, size, title, form, signatures
  papermoth-cli text FILE [-o OUT]              its words; --as-is keeps every line where it stands
  papermoth-cli find WORDS FILE…                look for words in many files; --whole, --case, --exact
  papermoth-cli convert FILE -o OUT             PDF to .docx .xlsx .csv .html .md .txt, or pictures, Word,
                                            web pages, Markdown and text to .pdf
  papermoth-cli pictures FILE -o FOLDER         pages as pictures; --dpi 150, --jpeg 85
  papermoth-cli extract-pictures FILE -o FOLDER the pictures inside a file; --least 64

  papermoth-cli join FILE… -o OUT               put files together; --no-bookmarks
  papermoth-cli split FILE -o FOLDER            --every 1, --at 5,12, --size 10M or --bookmarks
  papermoth-cli keep FILE -p PAGES -o OUT       only these pages, in this order
  papermoth-cli drop FILE -p PAGES -o OUT       all but these pages
  papermoth-cli turn FILE -o OUT                --by 90 (right), -90 (left) or 180
  papermoth-cli smaller FILE -o OUT             --dpi 150 --quality 75 --gray, or --lossless

  papermoth-cli stamp FILE --words DRAFT -o OUT words across the pages; --opacity 0.2, --under
  papermoth-cli number FILE -o OUT              page numbers; --words \"Page {page} of {pages}\"
  papermoth-cli bates FILE… -o FOLDER           --prefix ABC --start 1 --digits 6, counted on over all files
  papermoth-cli flatten FILE -o OUT             forms and comments become part of the page
  papermoth-cli form FILE                       fields and values; -o OUT.csv .fdf .xfdf saves them,
                                            --fill DATA -o OUT.pdf fills them in

  papermoth-cli check FILE                      details that people overlook: names, hidden text, old versions
  papermoth-cli clean FILE -o OUT               take them out
  papermoth-cli lock FILE -o OUT                protect with the password in PAPERMOTH_NEW_PASSWORD; --no-print,
                                            --no-copy, --no-change
  papermoth-cli unlock FILE -o OUT              take the protection away
  papermoth-cli compare OLD NEW -o OUT          both side by side with every change marked
  papermoth-cli signatures FILE                 who signed, and whether anything was changed since

  -p PAGES     such as 1-3,8,12-   (also for text, convert, pictures, turn, stamp, number)
  -y           write over a file that is there already

The password of a protected file is taken from PAPERMOTH_PASSWORD, or asked for.
";

type R<T> = Result<T, String>;

/// Words of the command line, taken out one by one.
struct Args {
    files: Vec<String>,
    options: Vec<(String, Option<String>)>,
}
/// Options that are followed by a value.
const VALUES: [&str; 20] = [
    "o", "p", "dpi", "jpeg", "least", "every", "at", "size", "by", "quality", "words", "opacity", "prefix", "suffix", "start", "digits", "fill", "font-size", "place", "angle",
];
impl Args {
    fn read(v: impl Iterator<Item = String>) -> R<Self> {
        let mut out = Self { files: vec![], options: vec![] };
        let mut v = v.peekable();
        let mut plain = false;
        while let Some(a) = v.next() {
            if plain || !a.starts_with('-') || a == "-" {
                out.files.push(a);
            } else if a == "--" {
                plain = true;
            } else {
                let n = a.trim_start_matches('-');
                let (n, mut value) = n.split_once('=').map_or((n.to_string(), None), |(n, x)| (n.to_string(), Some(x.to_string())));
                let n = match n.as_str() {
                    "output" => "o".to_string(),
                    "pages" => "p".to_string(),
                    _ => n,
                };
                if value.is_none() && VALUES.contains(&n.as_str()) {
                    value = Some(v.next().ok_or(format!("“{a}” needs something after it."))?);
                }
                out.options.push((n, value));
            }
        }
        Ok(out)
    }
    fn has(&mut self, n: &str) -> bool {
        let k = self.options.len();
        self.options.retain(|o| o.0 != n);
        self.options.len() < k
    }
    fn get(&mut self, n: &str) -> Option<String> {
        let i = self.options.iter().position(|o| o.0 == n)?;
        self.options.remove(i).1
    }
    fn num<T: std::str::FromStr>(&mut self, n: &str, or: T) -> R<T> {
        match self.get(n) {
            Some(t) => t.parse().map_err(|_| format!("“{t}” is not a number that --{n} can use.")),
            None => Ok(or),
        }
    }
    fn file(&mut self) -> R<String> {
        if self.files.is_empty() { Err("Which file? See papermoth-cli --help.".into()) } else { Ok(self.files.remove(0)) }
    }
    fn out(&mut self) -> R<PathBuf> {
        self.get("o").map(PathBuf::from).ok_or("Say where the result goes with -o.".into())
    }
    /// Nothing may be left over: a misspelt option must not be passed by in silence.
    fn done(&self) -> R<()> {
        match (self.options.first(), self.files.first()) {
            (Some(o), _) => Err(format!("There is no option --{} here. See papermoth-cli --help.", o.0)),
            (_, Some(f)) => Err(format!("“{f}” is one file too many.")),
            _ => Ok(()),
        }
    }
}

fn load(f: &str) -> R<Vec<u8>> {
    let r = if f == "-" {
        let mut v = vec![];
        std::io::stdin().read_to_end(&mut v).map(|_| v)
    } else {
        std::fs::read(f)
    };
    r.map_err(|e| format!("{f}: {}", if e.kind() == std::io::ErrorKind::NotFound { "there is no such file.".to_string() } else { e.to_string() }))
}

/// Open a document, making one of files that are not PDFs. Also gives the password that fits.
fn open(f: &str) -> R<(Doc, String)> {
    let b = load(f)?;
    if !b[..b.len().min(1024)].windows(5).any(|w| w == b"%PDF-") && !f.to_lowercase().ends_with(".pdf") && f != "-" {
        let dir = Path::new(f).parent().map(Path::to_path_buf).unwrap_or_default();
        // Only pictures that lie beside the file are taken in.
        let find = |n: &str| {
            let safe = Path::new(n).components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir));
            safe.then(|| std::fs::read(dir.join(n)).ok()).flatten()
        };
        return create::from_file_with(f, &b, &Default::default(), &find).map(|d| (d, String::new()));
    }
    let b: papermoth_core::PdfData = b.into();
    let mut pw = String::new();
    for turn in 0..4 {
        match Doc::open(b.clone(), &pw) {
            Ok(d) => return Ok((d, pw)),
            Err(OpenError::Password) if turn == 0 && std::env::var("PAPERMOTH_PASSWORD").is_ok() => pw = std::env::var("PAPERMOTH_PASSWORD").unwrap_or_default(),
            Err(OpenError::Password) if turn < 3 => pw = ask(&format!("Password of {f}: "))?,
            Err(OpenError::Password) => return Err(format!("{f}: the password does not fit.")),
            Err(OpenError::UnknownSecurity) => return Err(format!("{f}: it is protected in a way that Papermoth does not know.")),
            Err(OpenError::NotPdf) => return Err(format!("{f}: this is not a PDF file, or it is damaged beyond repair.")),
        }
    }
    Err(format!("{f}: the password does not fit."))
}

/// Ask on the terminal without showing what is typed.
fn ask(t: &str) -> R<String> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return Err("The file is protected. Put its password into PAPERMOTH_PASSWORD.".into());
    }
    eprint!("{t}");
    let hide = |on: bool| {
        if cfg!(unix) {
            let _ = std::process::Command::new("stty").arg(if on { "-echo" } else { "echo" }).status();
        }
    };
    hide(true);
    let mut s = String::new();
    let r = std::io::stdin().read_line(&mut s);
    hide(false);
    eprintln!();
    r.map_err(|e| e.to_string())?;
    Ok(s.trim_end_matches(['\r', '\n']).to_string())
}

/// Write a file beside its place and put it there when it is whole.
fn put(p: &Path, b: &[u8], over: bool) -> R<()> {
    if p == Path::new("-") {
        return std::io::stdout().write_all(b).map_err(|e| e.to_string());
    }
    if p.exists() && !over {
        return Err(format!("{} is there already. Add -y to write over it.", p.display()));
    }
    let mut n = p.file_name().ok_or("The result needs a name.")?.to_os_string();
    n.push(format!(".{}.tmp", std::process::id()));
    let t = p.with_file_name(n);
    let r = std::fs::write(&t, b).and_then(|()| std::fs::rename(&t, p));
    if r.is_err() {
        let _ = std::fs::remove_file(&t);
    }
    r.map_err(|e| format!("{}: {e}", p.display()))
}
fn folder(p: &Path) -> R<()> {
    std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))
}
/// The name of a file without its ending.
fn stem(f: &str) -> String {
    Path::new(f).file_stem().map_or("document".into(), |s| s.to_string_lossy().into_owned())
}
/// A name that can be used for a file on every system.
fn safe(n: &str) -> String {
    let t: String = n.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c }).take(120).collect();
    let t = t.trim().trim_end_matches('.').to_string();
    if t.is_empty() { "part".into() } else { t }
}

fn chosen(d: &Doc, p: Option<String>) -> R<Vec<Id>> {
    let ids = d.page_ids();
    match p {
        Some(p) => Ok(read_pages(&p, ids.len())?.into_iter().map(|i| ids[i]).collect()),
        None => Ok(ids.to_vec()),
    }
}

fn size(n: usize) -> String {
    match n {
        0..1000 => format!("{n} bytes"),
        1000..1_000_000 => format!("{:.0} KB", n as f64 / 1e3),
        _ => format!("{:.1} MB", n as f64 / 1e6),
    }
}
fn read_size(t: &str) -> R<usize> {
    let u = t.trim().to_lowercase();
    let u = u.trim_end_matches('b');
    let (n, k) = match u.chars().last() {
        Some('k') => (&u[..u.len() - 1], 1e3),
        Some('m') => (&u[..u.len() - 1], 1e6),
        Some('g') => (&u[..u.len() - 1], 1e9),
        _ => (u, 1.),
    };
    n.trim().parse::<f64>().ok().filter(|n| *n > 0.).map(|n| (n * k) as usize).ok_or(format!("“{t}” is not a size such as 10M."))
}
fn date(t: Option<i64>) -> String {
    let Some(t) = t else { return String::new() };
    let z = papermoth_core::ZONE.load(std::sync::atomic::Ordering::Relaxed) as i64 * 60;
    let (y, m, d, h, mi, _) = papermoth_core::civil(t + z);
    format!("{y}-{m:02}-{d:02} {h:02}:{mi:02}")
}

fn main() {
    papermoth_core::set_zone();
    let mut a = std::env::args().skip(1);
    let what = a.next().unwrap_or_default();
    let r = Args::read(a).and_then(|a| run(&what, a));
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run(what: &str, mut a: Args) -> R<()> {
    let over = a.has("y");
    let anew = SaveOptions { rewrite: true, ..Default::default() };
    // Saving keeps the protection a file has, unless told otherwise.
    let save = |d: &Doc, p: &Path| put(p, &d.to_bytes(&SaveOptions { rewrite: true, ..Default::default() }), over);
    match what {
        "" | "help" | "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        "--version" | "-V" | "version" => {
            println!("papermoth-cli {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "info" => {
            let files = std::mem::take(&mut a.files);
            a.done()?;
            if files.is_empty() {
                return Err("Which file? See papermoth-cli --help.".into());
            }
            for (i, f) in files.iter().enumerate() {
                if i > 0 {
                    println!();
                }
                match open(f) {
                    Ok((d, pw)) => info(f, &d, &pw),
                    Err(e) => println!("{e}"),
                }
            }
            Ok(())
        }
        "text" => {
            let f = a.file()?;
            let (asis, out, p) = (a.has("as-is"), a.get("o"), a.get("p"));
            a.done()?;
            let (d, _) = open(&f)?;
            let ids = chosen(&d, p)?;
            let v = par::each(&ids, &|| true, |painter, _, p| {
                if asis { export::as_it_stands(&d, painter, *p) } else { painter.text(&d, *p, &Default::default()).0.plain() }
            })
            .unwrap_or_default();
            put(Path::new(out.as_deref().unwrap_or("-")), (v.join("\n") + "\n").as_bytes(), over)
        }
        "find" => {
            let words = a.file()?;
            let q = Query { words, whole: a.has("whole"), case: a.has("case"), exact: a.has("exact") };
            let files = std::mem::take(&mut a.files);
            a.done()?;
            let (mut n, mut bad) = (0, 0);
            for f in &files {
                let d = match open(f) {
                    Ok(d) => d.0,
                    Err(e) => {
                        eprintln!("{e}");
                        bad += 1;
                        continue;
                    }
                };
                let ids = d.page_ids();
                let v = par::each(&ids, &|| true, |painter, _, p| {
                    let t = painter.text(&d, *p, &Default::default()).0;
                    search::find(&t, &q).into_iter().map(|r| around(&t, r)).collect::<Vec<_>>()
                });
                for (i, hits) in v.unwrap_or_default().into_iter().enumerate() {
                    for h in hits {
                        n += 1;
                        println!("{f}: page {}: {h}", i + 1);
                    }
                }
            }
            if n == 0 { Err("Not found.".into()) } else if bad > 0 { Err(format!("{bad} files could not be read.")) } else { Ok(()) }
        }
        "convert" => {
            let f = a.file()?;
            let (out, p, breaks) = (a.out()?, a.get("p"), a.has("page-breaks"));
            a.done()?;
            let (d, _) = open(&f)?;
            let ids = chosen(&d, p)?;
            let ext = out.extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
            if ext == "pdf" {
                return save(&d.extract(&ids), &out);
            }
            let known = ["docx", "xlsx", "csv", "html", "htm", "md", "txt"];
            if !known.contains(&ext.as_str()) {
                return Err(format!("Papermoth cannot make a .{ext} file. It can make: .pdf .{}", known.join(" .")));
            }
            let taste = Taste { pictures: matches!(ext.as_str(), "docx" | "html" | "htm" | "md"), open_tables: true };
            let b = Book::read(&d, &mut Painter::new(), &ids, &taste, breaks, ext == "docx", &mut |_| true).ok_or("Stopped.")?;
            if b.blocks().next().is_none() {
                return Err(format!("{f}: there are no words in it. If it is a scan, open it in Papermoth and choose Recognize Text first."));
            }
            let title = d.info().title;
            let v = match ext.as_str() {
                "docx" => export::word(&b),
                "xlsx" => export::workbook(&b, if b.tables() == 0 { Sheets::All } else { Sheets::Tables }),
                "csv" => export::csv(&b).into_bytes(),
                "html" | "htm" => export::html(&b, &title).into_bytes(),
                "md" => {
                    let dir = format!("{} pictures", stem(&out.to_string_lossy()));
                    let (t, pics) = export::markdown(&b, &dir);
                    if !pics.is_empty() {
                        let dir = out.with_file_name(&dir);
                        folder(&dir)?;
                        for (n, b) in pics {
                            put(&dir.join(Path::new(&n).file_name().unwrap_or_default()), &b, over)?;
                        }
                    }
                    t.into_bytes()
                }
                _ => export::text(&b).into_bytes(),
            };
            put(&out, &v, over)
        }
        "pictures" => {
            let f = a.file()?;
            let (out, p, dpi) = (a.out()?, a.get("p"), a.num("dpi", 150f64)?.clamp(8., 1200.));
            let jpeg: Option<u8> = a.get("jpeg").map(|t| t.parse().map_err(|_| format!("“{t}” is not a quality from 1 to 100."))).transpose()?;
            a.done()?;
            let (d, _) = open(&f)?;
            let ids = chosen(&d, p)?;
            folder(&out)?;
            let all = d.page_ids();
            let wide = all.len().to_string().len();
            let v = par::each(&ids, &|| true, |painter, _, p| {
                let (w, h) = d.page_size(*p);
                // A page as large as a wall is made smaller instead of filling the memory.
                let k = (dpi / 72.).min((120e6 / (w * h).max(1.)).sqrt());
                let t = painter.whole(&d, *p, k, &Paint::default());
                let px = Pixels { w: t.w as u32, h: t.h as u32, n: 3, data: t.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect() };
                let b = match jpeg {
                    Some(q) => images::to_jpeg(&px, q.clamp(1, 100)),
                    None => images::to_png(&px),
                };
                let n = all.iter().position(|x| x == p).map_or(0, |i| i + 1);
                put(&out.join(format!("{} {n:0wide$}.{}", safe(&stem(&f)), if jpeg.is_some() { "jpg" } else { "png" })), &b, over)
            });
            v.unwrap_or_default().into_iter().collect::<R<Vec<()>>>().map(|v| eprintln!("{} pictures", v.len()))
        }
        "extract-pictures" => {
            let f = a.file()?;
            let (out, p, least) = (a.out()?, a.get("p"), a.num("least", 64u32)?);
            a.done()?;
            let (d, _) = open(&f)?;
            let mut painter = Painter::new();
            let mut seen = std::collections::HashSet::new();
            folder(&out)?;
            let mut n = 0;
            for p in chosen(&d, p)? {
                let s = painter.scene(&d, p, true, &Default::default());
                for i in &s.items {
                    let papermoth_core::content::ItemKind::Image { id: Some(x), w, h, mask: false, .. } = i.kind else { continue };
                    if w < least || h < least || !seen.insert(x) {
                        continue;
                    }
                    // A photo that lies in the file as JPEG comes out as it is.
                    let Some(b) = papermoth_core::layout::picture_file(&d, &mut painter, x) else { continue };
                    let ext = if b.starts_with(&[0xff, 0xd8]) { "jpg" } else { "png" };
                    n += 1;
                    put(&out.join(format!("{} {n:03}.{ext}", safe(&stem(&f)))), &b, over)?;
                }
            }
            eprintln!("{n} pictures");
            Ok(())
        }
        "join" => {
            let (out, marks) = (a.out()?, !a.has("no-bookmarks"));
            let files = std::mem::take(&mut a.files);
            a.done()?;
            if files.len() < 2 {
                return Err("Name at least two files.".into());
            }
            let mut v = vec![];
            for f in &files {
                let d = open(f)?.0;
                let ids = d.page_ids().to_vec();
                v.push((Arc::new(d), ids, stem(f)));
            }
            let d = pages::combine(&v, marks);
            eprintln!("{} pages", d.page_count());
            save(&d, &out)
        }
        "split" => {
            let f = a.file()?;
            let out = a.out()?;
            let how = if let Some(t) = a.get("size") {
                Split::Size(read_size(&t)?)
            } else if a.has("bookmarks") {
                Split::Bookmarks
            } else if let Some(t) = a.get("at") {
                let v = t.split(',').map(|x| x.trim().parse::<usize>().ok().filter(|x| *x > 0).map(|x| x - 1)).collect::<Option<Vec<_>>>();
                Split::At(v.ok_or(format!("“{t}” is not a list of pages such as 5,12."))?)
            } else {
                Split::Every(a.num("every", 1usize)?.max(1))
            };
            a.done()?;
            let (d, _) = open(&f)?;
            folder(&out)?;
            let parts = pages::split(&d, &how);
            let wide = parts.len().to_string().len();
            for (i, (n, ids)) in parts.iter().enumerate() {
                let n = if n.is_empty() { String::new() } else { format!(" {}", safe(n)) };
                save(&d.extract(ids), &out.join(format!("{} {:0wide$}{n}.pdf", safe(&stem(&f)), i + 1)))?;
            }
            eprintln!("{} files", parts.len());
            Ok(())
        }
        "keep" | "drop" => {
            let f = a.file()?;
            let (out, p) = (a.out()?, a.get("p").ok_or("Say which pages with -p.")?);
            a.done()?;
            let (mut d, _) = open(&f)?;
            let v = chosen(&d, Some(p))?;
            if what == "keep" {
                return save(&d.extract(&v), &out);
            }
            if v.len() >= d.page_count() {
                return Err("A document needs at least one page.".into());
            }
            d.delete_pages(&v);
            save(&d, &out)
        }
        "turn" => {
            let f = a.file()?;
            let (out, p, by) = (a.out()?, a.get("p"), a.num("by", 90i32)?);
            a.done()?;
            if by % 90 != 0 {
                return Err("Pages turn by 90, 180 or -90.".into());
            }
            let (mut d, _) = open(&f)?;
            for p in chosen(&d, p)? {
                d.rotate_page(p, by);
            }
            save(&d, &out)
        }
        "smaller" => {
            let f = a.file()?;
            let out = a.out()?;
            let mut o = optimize::Options::usual();
            let mut l = Level::new(a.num("dpi", 150f64)?, a.num("quality", 75u8)?.clamp(1, 100));
            l.gray = a.has("gray");
            o.level = (!a.has("lossless")).then_some(l);
            o.tags = a.has("no-tags");
            a.done()?;
            let had = load(&f)?.len();
            let (mut d, _) = open(&f)?;
            optimize::optimize(&mut d, &mut Painter::new(), &o, &mut |_| true);
            let b = d.to_bytes(&anew);
            eprintln!("{} before, {} now", size(had), size(b.len()));
            put(&out, &b, over)
        }
        "stamp" | "number" => {
            let f = a.file()?;
            let (out, p) = (a.out()?, a.get("p"));
            let words = a.get("words");
            let (opacity, under, angle) = (a.num("opacity", 0.2f32)?, a.has("under"), a.num("angle", 45f64)?);
            let height = a.num("font-size", 9f64)?;
            let place = a.get("place").unwrap_or("bottom".into());
            a.done()?;
            let (mut d, _) = open(&f)?;
            let v = chosen(&d, p)?;
            let i = d.info();
            let now = date(Some(papermoth_core::unix_time()));
            let facts = Facts { file: stem(&f), title: i.title, author: i.author, date: now[..10].into(), time: now[11..16].into(), ..Default::default() };
            if what == "stamp" {
                let w = Watermark { what: Source::Words(words.ok_or("Say what to write with --words.")?), opacity: opacity.clamp(0., 1.), under, angle, ..Default::default() };
                marks::add_watermark(&mut d, &v, &w, Mark::Watermark, &facts, 0, v.len());
            } else {
                let at = ["top-left", "top", "top-right", "bottom-left", "bottom", "bottom-right"].iter().position(|x| *x == place).ok_or("--place is one of top-left, top, top-right, bottom-left, bottom, bottom-right.")?;
                let mut h = Header { words: Default::default(), look: Look { size: height.clamp(3., 200.), ..Look::default() }, margin: [36., 28., 36., 28.], mirror: false };
                h.words[at] = words.unwrap_or("{page}".into());
                marks::add_header(&mut d, &v, &h, Mark::Header, &facts, 0, v.len());
            }
            save(&d, &out)
        }
        "bates" => {
            let out = a.out()?;
            let mut facts = Facts { prefix: a.get("prefix").unwrap_or_default(), suffix: a.get("suffix").unwrap_or_default(), start: a.num("start", 1u64)?, digits: a.num("digits", 6usize)?.clamp(1, 15), ..Default::default() };
            let files = std::mem::take(&mut a.files);
            a.done()?;
            folder(&out)?;
            for f in &files {
                let (mut d, _) = open(f)?;
                let v = d.page_ids().to_vec();
                let mut h = Header { words: Default::default(), look: Look::default(), margin: [36., 28., 36., 28.], mirror: false };
                h.words[5] = "{bates}".into();
                facts.file = stem(f);
                marks::add_header(&mut d, &v, &h, Mark::Bates, &facts, 0, v.len());
                save(&d, &out.join(format!("{}.pdf", safe(&stem(f)))))?;
                println!("{f}: {}", facts.fill("{bates}", 0, v.len(), ""));
                facts.start += v.len() as u64;
            }
            Ok(())
        }
        "flatten" => {
            let f = a.file()?;
            let out = a.out()?;
            a.done()?;
            let (mut d, _) = open(&f)?;
            d.draw_missing_fields();
            use papermoth_core::annots::Kind;
            for p in d.page_ids().iter() {
                d.flatten(*p, &|a| a.kind != Kind::Link && a.kind != Kind::Redact);
            }
            save(&d, &out)
        }
        "form" => {
            let f = a.file()?;
            let (out, fill) = (a.get("o").map(PathBuf::from), a.get("fill"));
            a.done()?;
            let (mut d, _) = open(&f)?;
            let mut form = d.form();
            if form.fields.is_empty() {
                return Err(format!("{f}: there is no form in it."));
            }
            if let Some(x) = fill {
                let n = d.import_form(&mut form, &load(&x)?);
                eprintln!("{n} fields filled in");
                // Added to the end, so that signatures already there stay good.
                let b = d.to_bytes(&SaveOptions::default());
                return put(&out.ok_or("Say where the result goes with -o.")?, &b, over);
            }
            let kind = match out.as_ref().and_then(|o| o.extension()).map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
                Some("fdf") => Data::Fdf,
                Some("xfdf") => Data::Xfdf,
                _ => Data::Csv,
            };
            put(out.as_deref().unwrap_or(Path::new("-")), &d.export_form(&form, kind), over)
        }
        "check" => {
            let f = a.file()?;
            a.done()?;
            let (d, _) = open(&f)?;
            let v = redact::examine(&d, &mut Painter::new(), &mut |_| true);
            if v.is_empty() {
                println!("Nothing hidden was found.");
            }
            for (h, n, more) in v {
                println!("{}: {n}{}", h.title(), if more.is_empty() { String::new() } else { format!(" ({more})") });
            }
            Ok(())
        }
        "clean" => {
            let f = a.file()?;
            let (out, all) = (a.out()?, a.has("all"));
            a.done()?;
            let (mut d, _) = open(&f)?;
            let v: Vec<Hidden> = Hidden::ALL.into_iter().filter(|h| all || h.usual()).collect();
            redact::sanitize(&mut d, &mut Painter::new(), &v, &mut |_| true);
            save(&d, &out)
        }
        "lock" => {
            let f = a.file()?;
            let out = a.out()?;
            let mut allowed = papermoth_core::crypt::Allowed::default();
            if a.has("no-print") {
                allowed.print = false;
            }
            if a.has("no-copy") {
                allowed.copy = false;
            }
            if a.has("no-change") {
                allowed.change = false;
                allowed.assemble = false;
                allowed.comment = false;
            }
            a.done()?;
            let (d, _) = open(&f)?;
            let new = match std::env::var("PAPERMOTH_NEW_PASSWORD") {
                Ok(p) => p,
                Err(_) => {
                    let p = ask("New password: ")?;
                    if ask("The same again: ")? != p {
                        return Err("These were not the same.".into());
                    }
                    p
                }
            };
            if new.is_empty() {
                return Err("The password is empty.".into());
            }
            // Without an owner's password of its own, limits could be lifted by anyone who can open the file.
            let owner = std::env::var("PAPERMOTH_OWNER_PASSWORD").unwrap_or_else(|_| new.clone());
            let o = SaveOptions { rewrite: true, security: Security::Lock(papermoth_core::crypt::NewLock { open: new, owner, allowed, strong: true }), loose: false };
            put(&out, &d.to_bytes(&o), over)
        }
        "unlock" => {
            let f = a.file()?;
            let out = a.out()?;
            a.done()?;
            let (d, _) = open(&f)?;
            put(&out, &d.to_bytes(&SaveOptions { rewrite: true, security: Security::Remove, loose: false }), over)
        }
        "compare" => {
            let (x, y) = (a.file()?, a.file()?);
            let out = a.get("o").map(PathBuf::from);
            let o = compare::Options { looks: !a.has("words-only"), pictures: !a.has("words-only"), ..Default::default() };
            a.done()?;
            let (old, new) = (open(&x)?.0, open(&y)?.0);
            let r = compare::compare(&old, &new, &mut Painter::new(), &o, &mut || true).ok_or("Stopped.")?;
            println!("{} changes", r.changes.len());
            for c in &r.changes {
                println!("{}", line(c));
            }
            match out {
                Some(out) => save(&compare::book(&old, &new, &r, (&stem(&x), &stem(&y)), false, &mut || true).ok_or("Stopped.")?, &out),
                None => Ok(()),
            }
        }
        "signatures" => {
            let f = a.file()?;
            a.done()?;
            let (d, pw) = open(&f)?;
            let v = papermoth_core::sign::check(&d, &pw, &[], &[]);
            if v.is_empty() {
                println!("Nobody has signed this file.");
            }
            for s in &v {
                println!("{}", signature(s));
            }
            if v.iter().any(|s| s.bad()) { Err("At least one signature is not good.".into()) } else { Ok(()) }
        }
        _ => Err(format!("“{what}” is not something papermoth-cli can do. See papermoth-cli --help.")),
    }
}

fn info(f: &str, d: &Doc, pw: &str) {
    let say = |k: &str, v: String| {
        if !v.trim().is_empty() {
            println!("{k:<12} {v}");
        }
    };
    let i = d.info();
    say("File", f.to_string());
    say("Pages", d.page_count().to_string());
    if let Some(p) = d.page_ids().first() {
        let (w, h) = d.page_size(*p);
        say("Page size", format!("{:.0} × {:.0} mm", w * 25.4 / 72., h * 25.4 / 72.));
    }
    say("Size", size(d.file().as_ref().len()));
    say("PDF", format!("version {}{}", d.version(), if d.was_repaired() { ", damaged and repaired" } else { "" }));
    say("Title", i.title);
    say("Author", i.author);
    say("Subject", i.subject);
    say("Keywords", i.keywords);
    say("Made with", if i.producer.is_empty() || i.creator == i.producer { i.creator } else { format!("{} / {}", i.creator, i.producer) });
    say("Created", date(papermoth_core::read_date(&i.created)));
    say("Changed", date(papermoth_core::read_date(&i.modified)));
    if d.crypt().is_some() {
        say("Protected", "yes".into());
    }
    let form = d.form();
    if form.xfa_only {
        say("Form", "Adobe XFA, which only Adobe's own programs can show in full".into());
    } else if !form.fields.is_empty() {
        say("Form", format!("{} fields", form.fields.len()));
    }
    let n: usize = d.page_ids().iter().map(|p| d.annots(*p).iter().filter(|a| a.kind.is_comment()).count()).sum();
    if n > 0 {
        say("Comments", n.to_string());
    }
    let files = d.attachments();
    if !files.is_empty() {
        say("Attachments", files.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", "));
    }
    let old = papermoth_core::versions::count(d);
    if old > 1 {
        say("Versions", format!("{old} are kept inside the file"));
    }
    for s in papermoth_core::sign::check(d, pw, &[], &[]) {
        say("Signed", signature(&s));
    }
    let fonts = d.fonts(&mut Painter::new(), 200);
    say("Fonts", fonts.iter().map(|f| f.name.clone()).collect::<Vec<_>>().join(", "));
}

fn signature(s: &papermoth_core::sign::Signature) -> String {
    use papermoth_core::sign::{Purpose, State};
    let when = date(s.when());
    let who = if s.who.is_empty() { "unknown".to_string() } else { s.who.clone() };
    let kind = match s.purpose {
        Purpose::Sign => "signed by",
        Purpose::Certify => "certified by",
        Purpose::Time => "time stamp of",
    };
    let state = match &s.state {
        State::Good if s.later.none() => "unchanged since".to_string(),
        State::Good if s.later.allowed(s.level) => format!("good; added since: {}", s.later.words()),
        State::Good => format!("NOT GOOD: changed in ways that were not allowed: {}", s.later.words()),
        State::Changed => "NOT GOOD: the signed part of the file was changed".to_string(),
        State::Broken(why) => format!("NOT GOOD: {why}"),
    };
    format!("{kind} {who}{}, {state}", if when.is_empty() { String::new() } else { format!(" on {when}") })
}

fn line(c: &compare::Change) -> String {
    let page = |p: &Option<compare::Place>| p.as_ref().map_or("-".to_string(), |p| (p.page + 1).to_string());
    let cut = |t: &str| {
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.chars().count() > 90 { t.chars().take(89).collect::<String>() + "…" } else { t }
    };
    let words = match (c.was.is_empty(), c.now.is_empty()) {
        (false, false) => format!(": “{}” is now “{}”", cut(&c.was), cut(&c.now)),
        (false, true) => format!(": “{}”", cut(&c.was)),
        (true, false) => format!(": “{}”", cut(&c.now)),
        _ => String::new(),
    };
    format!("page {} → {}  {}{words}", page(&c.old), page(&c.new), c.what.title())
}

/// Some words before and after a place.
fn around(t: &papermoth_core::text::PageText, r: std::ops::Range<usize>) -> String {
    let n = t.len();
    let s = t.string(r.start.saturating_sub(40)..(r.end + 40).min(n), true);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
