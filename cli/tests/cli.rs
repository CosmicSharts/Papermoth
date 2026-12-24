//! Every command of papermoth-cli once, the way a script would call it.

use papermoth_core::render::Painter;
use papermoth_core::{Doc, OpenError};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Desk {
    dir: PathBuf,
}
struct Answer {
    ok: bool,
    out: String,
    err: String,
}
impl Desk {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("papermoth-cli-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let guide = "# Rainwater at Home\n\nA short guide for a small house.\n\n| Month | Rain |\n|---|---|\n| January | 61 |\n| February | 48 |\n\n".to_string()
            + &(1..=9).map(|i| format!("## Step {i}\n\n{}\n\n", "The tank stands on firm ground and the pipe falls gently. ".repeat(12))).collect::<String>();
        std::fs::write(dir.join("Guide.md"), guide).unwrap();
        std::fs::write(dir.join("Form.md"), "# Order\n\nName: ______________________\n\nTown: ______________________\n").unwrap();
        let d = Self { dir };
        assert!(d.run(&["convert", "Guide.md", "-o", "Guide.pdf"]).ok);
        d
    }
    fn with(&self, args: &[&str], env: &[(&str, &str)]) -> Answer {
        let mut c = Command::new(env!("CARGO_BIN_EXE_papermoth-cli"));
        c.current_dir(&self.dir).args(args).stdin(Stdio::null());
        for k in ["PAPERMOTH_PASSWORD", "PAPERMOTH_NEW_PASSWORD", "PAPERMOTH_OWNER_PASSWORD"] {
            c.env_remove(k);
        }
        let o = c.envs(env.iter().copied()).output().unwrap();
        let t = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        Answer { ok: o.status.success(), out: t(o.stdout), err: t(o.stderr) }
    }
    fn run(&self, args: &[&str]) -> Answer {
        self.with(args, &[])
    }
    /// It has to work.
    fn do_(&self, args: &[&str]) -> String {
        let a = self.run(args);
        assert!(a.ok, "{args:?}: {}", a.err);
        a.out
    }
    fn at(&self, f: &str) -> PathBuf {
        self.dir.join(f)
    }
    fn doc(&self, f: &str) -> Doc {
        open(std::fs::read(self.at(f)).unwrap(), "").unwrap_or_else(|_| panic!("{f} does not open"))
    }
    fn list(&self, f: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.at(f)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }
}
impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
fn open(b: Vec<u8>, password: &str) -> Result<Doc, OpenError> {
    Doc::open(b, password)
}
fn words(d: &Doc) -> String {
    let mut p = Painter::new();
    d.page_ids().iter().map(|i| p.text(d, *i, &Default::default()).0.plain()).collect()
}
fn starts(p: &Path, with: &[u8]) -> bool {
    std::fs::read(p).unwrap().starts_with(with)
}

#[test]
fn reading() {
    let d = Desk::new("reading");
    let n = d.doc("Guide.pdf").page_count();
    assert!(n >= 2);
    let t = d.do_(&["info", "Guide.pdf"]);
    assert!(t.contains(&format!("Pages        {n}")), "{t}");
    assert!(!t.contains("damaged"), "{t}");
    let t = d.do_(&["text", "Guide.pdf", "-p", "1"]);
    assert!(t.contains("short guide"), "{t}");
    assert!(d.do_(&["text", "Guide.pdf", "--as-is"]).contains("January"));
    let t = d.do_(&["find", "february", "Guide.pdf"]);
    assert!(t.contains("page 1") && t.contains("February"), "{t}");
    assert!(!d.run(&["find", "february", "Guide.pdf", "--case"]).ok);
    // Mistakes are named, never passed by.
    let a = d.run(&["text", "Guide.pdf", "--as-iz"]);
    assert!(!a.ok && a.err.contains("--as-iz"), "{}", a.err);
    assert!(!d.run(&["text", "nothing.pdf"]).ok);
    assert!(!d.run(&["fold", "Guide.pdf"]).ok);
    assert!(d.do_(&["--help"]).contains("papermoth-cli split"));
    assert!(d.do_(&["check", "Guide.pdf"]).len() > 3);
    assert!(d.do_(&["signatures", "Guide.pdf"]).contains("Nobody"));
}

#[test]
fn converting() {
    let d = Desk::new("converting");
    for f in ["docx", "xlsx"] {
        d.do_(&["convert", "Guide.pdf", "-o", &format!("G.{f}")]);
        assert!(starts(&d.at(&format!("G.{f}")), b"PK"), "{f}");
    }
    for (f, w) in [("html", "<table"), ("md", "# Rainwater at Home"), ("txt", "January"), ("csv", "January,61")] {
        d.do_(&["convert", "Guide.pdf", "-o", &format!("G.{f}")]);
        let t = std::fs::read_to_string(d.at(&format!("G.{f}"))).unwrap();
        assert!(t.contains(w), "{f}: {t}");
    }
    // And back.
    d.do_(&["convert", "G.docx", "-o", "Back.pdf"]);
    assert!(words(&d.doc("Back.pdf")).contains("short guide"));
    d.do_(&["pictures", "Guide.pdf", "-o", "Pictures", "--dpi", "60", "-p", "1"]);
    assert_eq!(d.list("Pictures"), ["Guide 1.png"]);
    assert!(starts(&d.at("Pictures/Guide 1.png"), &[0x89, b'P', b'N', b'G']));
    d.do_(&["convert", "Pictures/Guide 1.png", "-o", "Picture.pdf"]);
    d.do_(&["extract-pictures", "Picture.pdf", "-o", "Out"]);
    assert_eq!(d.list("Out").len(), 1);
    // Files that are there already stay.
    let a = d.run(&["convert", "Guide.pdf", "-o", "G.txt"]);
    assert!(!a.ok && a.err.contains("-y"), "{}", a.err);
    d.do_(&["convert", "Guide.pdf", "-o", "G.txt", "-y"]);
}

#[test]
fn pages() {
    let d = Desk::new("pages");
    let n = d.doc("Guide.pdf").page_count();
    d.do_(&["join", "Guide.pdf", "Guide.pdf", "Form.md", "-o", "Joined.pdf"]);
    let all = d.doc("Joined.pdf");
    assert_eq!(all.page_count(), 2 * n + 1);
    d.do_(&["split", "Joined.pdf", "-o", "Parts", "--every", "2"]);
    assert_eq!(d.list("Parts").len(), (2 * n + 1).div_ceil(2));
    d.do_(&["split", "Joined.pdf", "-o", "Two", "--at", "2"]);
    assert_eq!(d.list("Two").len(), 2);
    d.do_(&["split", "Joined.pdf", "-o", "Marks", "--bookmarks"]);
    assert_eq!(d.list("Marks").len(), 3, "{:?}", d.list("Marks"));
    d.do_(&["keep", "Joined.pdf", "-p", "2,1", "-o", "Kept.pdf"]);
    let k = d.doc("Kept.pdf");
    assert_eq!(k.page_count(), 2);
    let mut p = Painter::new();
    assert!(p.text(&k, k.page_ids()[1], &Default::default()).0.plain().contains("short guide"));
    d.do_(&["drop", "Joined.pdf", "-p", "2-", "-o", "Dropped.pdf"]);
    assert_eq!(d.doc("Dropped.pdf").page_count(), 1);
    assert!(!d.run(&["drop", "Dropped.pdf", "-p", "1", "-o", "None.pdf"]).ok);
    d.do_(&["turn", "Guide.pdf", "-p", "1", "--by", "90", "-o", "Turned.pdf"]);
    let t = d.doc("Turned.pdf");
    let (w, h) = t.page_size(t.page_ids()[0]);
    assert!(w > h);
}

#[test]
fn changing() {
    let d = Desk::new("changing");
    d.do_(&["smaller", "Guide.pdf", "-o", "Small.pdf"]);
    assert!(words(&d.doc("Small.pdf")).contains("firm ground"));
    d.do_(&["stamp", "Guide.pdf", "--words", "DRAFT", "-o", "Draft.pdf"]);
    assert!(words(&d.doc("Draft.pdf")).contains("DRAFT"));
    d.do_(&["number", "Guide.pdf", "--words", "Page {page} of {pages}", "-o", "Numbers.pdf"]);
    let n = d.doc("Numbers.pdf");
    assert!(words(&n).contains(&format!("Page 2 of {}", n.page_count())), "{}", words(&n));
    d.do_(&["bates", "Guide.pdf", "Form.md", "-o", "Bates", "--prefix", "ABC"]);
    let last = d.doc("Bates/Form.pdf");
    assert!(words(&last).contains(&format!("ABC{:06}", n.page_count() + 1)), "{}", words(&last));
    d.do_(&["clean", "Guide.pdf", "-o", "Clean.pdf"]);
    d.do_(&["flatten", "Draft.pdf", "-o", "Flat.pdf"]);
    let t = d.do_(&["compare", "Guide.pdf", "Draft.pdf", "-o", "Compared.pdf"]);
    assert!(t.contains("DRAFT"), "{t}");
    assert!(d.doc("Compared.pdf").page_count() >= n.page_count());
}

#[test]
fn protecting() {
    let d = Desk::new("protecting");
    let a = d.with(&["lock", "Guide.pdf", "-o", "Locked.pdf", "--no-copy"], &[("PAPERMOTH_NEW_PASSWORD", "rain barrel")]);
    assert!(a.ok, "{}", a.err);
    let b = std::fs::read(d.at("Locked.pdf")).unwrap();
    assert!(matches!(open(b.clone(), ""), Err(OpenError::Password)));
    assert!(open(b, "rain barrel").is_ok());
    assert!(!d.run(&["text", "Locked.pdf"]).ok);
    assert!(!d.with(&["text", "Locked.pdf"], &[("PAPERMOTH_PASSWORD", "wrong")]).ok);
    let a = d.with(&["text", "Locked.pdf"], &[("PAPERMOTH_PASSWORD", "rain barrel")]);
    assert!(a.out.contains("short guide"), "{}", a.err);
    let a = d.with(&["unlock", "Locked.pdf", "-o", "Open.pdf"], &[("PAPERMOTH_PASSWORD", "rain barrel")]);
    assert!(a.ok, "{}", a.err);
    assert!(words(&d.doc("Open.pdf")).contains("short guide"));
}

#[test]
fn forms() {
    let d = Desk::new("forms");
    // A form made with the engine, as the command line cannot make one.
    assert!(d.run(&["convert", "Form.md", "-o", "Plain.pdf"]).ok);
    let mut x = d.doc("Plain.pdf");
    let p = x.page_ids()[0];
    x.add_field(p, kurbo::Rect::new(140., 700., 300., 720.), papermoth_core::forms::FieldKind::Text, "Name", &Default::default());
    std::fs::write(d.at("Form.pdf"), x.to_bytes(&Default::default())).unwrap();
    d.do_(&["form", "Form.pdf", "-o", "Empty.csv"]);
    // A table with the names on top, as a spreadsheet has it; one with a line for each field comes
    // out of the program itself.
    std::fs::write(d.at("Data.csv"), "Name\nAmal\n").unwrap();
    d.do_(&["form", "Form.pdf", "--fill", "Data.csv", "-o", "Filled.pdf"]);
    let t = d.do_(&["form", "Filled.pdf"]);
    assert!(t.contains("Amal"), "{t}");
    d.do_(&["form", "Filled.pdf", "-o", "Data.xfdf"]);
    d.do_(&["form", "Form.pdf", "--fill", "Data.xfdf", "-o", "Again.pdf"]);
    assert!(d.do_(&["form", "Again.pdf"]).contains("Amal"));
    d.do_(&["flatten", "Again.pdf", "-o", "Flat.pdf"]);
    let f = d.doc("Flat.pdf");
    assert!(words(&f).contains("Amal"));
    assert!(f.form().fields.is_empty());
}
