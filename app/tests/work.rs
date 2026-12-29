//! Whole jobs from beginning to end, the way a person does them: the window opens, its buttons are
//! pressed, and the file that comes out is read again.

mod drive;

use drive::{Drive, guide, notes, open, temp};
use egui::{Modifiers, PointerButton, vec2};
use papermoth_app::command::{Cmd, Panel, Tool};
use papermoth_app::platform::{Picked, pretend};
use papermoth_core::annots::{Annot, Kind};
use papermoth_core::doc::OpenError;
use papermoth_core::render::Painter;
use papermoth_core::{Doc, create, sign, versions, zipped};
use std::path::{Path, PathBuf};

fn read(p: &Path) -> Doc {
    let b = std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    Doc::open(b, "").unwrap_or_else(|_| panic!("{} cannot be opened", p.display()))
}
fn words(d: &Doc) -> String {
    let mut p = Painter::new();
    d.page_ids().iter().map(|i| p.text(d, *i, &Default::default()).0.plain() + "\n").collect()
}
/// A PDF file made of Markdown.
fn file(name: &str, text: &str) -> PathBuf {
    let p = temp(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let d = create::from_file("x.md", text.as_bytes()).unwrap_or_else(|_| panic!("{name}"));
    std::fs::write(&p, d.to_bytes(&Default::default())).unwrap();
    p
}
fn folder(name: &str) -> PathBuf {
    let p = temp(name);
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn inside(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

#[test]
fn words_are_blacked_out_for_good() {
    let mut d = open();
    d.choose("litre of water");
    d.run(Cmd::Tool(Tool::Redact));
    assert_eq!(notes(&mut d), 1, "{}", d.state());
    // More of them, found by their words in the whole document.
    d.run(Cmd::MarkText);
    d.steps(4);
    d.key("cmd+a");
    d.text("firm ground");
    d.must("Search");
    d.until("Finding the words", 20, |d| d.control("Mark 48 for Redaction").is_some());
    d.must("Mark 48 for Redaction");
    assert_eq!(notes(&mut d), 49, "{}", d.state());

    d.run(Cmd::ApplyRedactions);
    assert_eq!(d.title(), "Apply Redactions");
    d.must("Remove for Good");
    d.ready();
    assert_eq!(d.title(), "Redaction Finished", "{}", d.state());
    assert!(d.control("Mark These Too").is_none(), "{}", d.names().join("\n"));
    let p = temp("Guide redacted.pdf");
    d.answer(&p);
    d.must("Save As…");
    d.ready();
    let doc = read(&p);
    let t = words(&doc);
    assert!(!t.contains("litre of water") && !t.contains("firm ground"), "{t}");
    assert!(t.contains("Every millimetre of rain") && t.contains("the pipe falls gently"), "{t}");
    assert_eq!(versions::count(&doc), 1);
    // The marks are gone, and the window shows the result.
    assert_eq!(notes(&mut d), 0);
    assert!(!d.words(0).contains("litre of water"));
}

#[test]
fn a_password_is_set_asked_for_and_taken_away() {
    const WORD: &str = "Rain-2026-tank";
    let mut d = open();
    let p = temp("Locked.pdf");
    d.run(Cmd::Password);
    d.fill("Password", WORD);
    d.fill("Once more", "Rain-2026-tonk");
    d.must("Save with Password");
    assert_eq!(d.title(), "Password", "a slip of the finger is noticed");
    d.fill("Once more", WORD);
    d.answer(&p);
    d.must("Save with Password");
    d.ready();
    let b = std::fs::read(&p).unwrap();
    assert!(matches!(Doc::open(b.clone(), ""), Err(OpenError::Password)));
    assert!(Doc::open(b.clone(), WORD).is_ok());
    assert!(!b.windows(8).any(|w| w == b"Rainwate"), "the title can be read");

    d.run(Cmd::Close);
    d.ready();
    assert!(d.app().tabs.is_empty(), "{}", d.state());
    d.open(vec![Picked::file(p.clone())]);
    assert!(d.app().dialog.is_some() && d.app().tabs.is_empty(), "{}", d.state());
    d.text("wrong");
    d.key("Enter");
    d.ready();
    assert!(d.app().tabs.is_empty(), "{}", d.state());
    d.fill("Password", WORD);
    d.key("Enter");
    d.ready();
    assert!(d.words(0).contains("Rainwater"), "{}", d.state());

    d.run(Cmd::RemovePassword);
    d.must("Remove and Save");
    d.ready();
    assert!(words(&read(&p)).contains("Rainwater"));
}

#[test]
fn a_document_leaves_as_word_excel_and_others() {
    let mut d = open();
    d.done();
    for (c, f) in [
        (Cmd::ExportWord, "Guide.docx"),
        (Cmd::ExportExcel, "Guide.xlsx"),
        (Cmd::ExportText, "Guide.txt"),
        (Cmd::ExportHtml, "Guide.html"),
        (Cmd::ExportMarkdown, "Guide.md"),
    ] {
        let p = temp(f);
        d.run(c);
        d.answer(&p);
        d.must("Export…");
        d.ready();
        let b = std::fs::read(&p).unwrap_or_else(|e| panic!("{f}: {e}: {}", d.state()));
        let t: String = match zipped::read(&b) {
            Some(v) => v.iter().map(|x| String::from_utf8_lossy(&x.1).into_owned()).collect(),
            None => String::from_utf8(b).unwrap(),
        };
        assert!(t.contains("Caught") && (t.contains("4,392") || t.contains("4392")), "{f}: {t}");
        let did = d.done();
        assert!(did.iter().any(|x| x.starts_with("opened: ") && x.ends_with(f)), "{f}: {did:?}");
    }
    // The first two pages as pictures.
    let out = folder("Pictures");
    d.run(Cmd::ExportImages);
    d.fill("Pages", "1-2");
    d.must("PNG");
    d.answer(&out);
    d.must("Export…");
    d.ready();
    let v = inside(&out);
    assert!(v.len() == 2 && v.iter().all(|n| n.ends_with(".png")), "{v:?} {}", d.state());
}

#[test]
fn files_are_put_together_and_taken_apart() {
    let mut d = Drive::test();
    let (a, b) = (file("Join/Pears.pdf", "# Pears\n\nGreen ones.\n"), file("Join/Apples.pdf", "# Apples\n\nRed ones.\n"));
    d.run(Cmd::Combine);
    d.answer(&a);
    d.answer(&b);
    d.must("Add Files…");
    d.until("Reading the files", 20, |d| d.control("Combine 2 Pages").is_some());
    d.must("By Name");
    d.must("Combine 2 Pages");
    d.ready();
    assert_eq!(d.tab().name, "Combined.pdf");
    let t = (d.words(0), d.words(1));
    assert!(t.0.contains("Apples") && t.1.contains("Pears"), "{t:?}");
    let marks: Vec<String> = d.tab().outline().iter().map(|o| o.title.clone()).collect();
    assert_eq!(marks, ["Apples", "Pears"]);

    let out = folder("Parts");
    d.run(Cmd::SplitDocument);
    d.must("at every main bookmark");
    d.answer(&out);
    d.must("Split…");
    d.ready();
    let v = inside(&out);
    assert_eq!(v.len(), 2, "{v:?} {}", d.state());
    let t: Vec<String> = v.iter().map(|f| words(&read(&out.join(f)))).collect();
    assert!(t.iter().filter(|t| t.contains("Apples") && !t.contains("Pears")).count() == 1, "{v:?} {t:?}");
    assert!(t.iter().filter(|t| t.contains("Pears") && !t.contains("Apples")).count() == 1, "{v:?} {t:?}");
}

#[test]
fn a_booklet_goes_to_the_printer() {
    let mut d = Drive::test();
    d.write("Booklet", &guide());
    let n = d.tab().doc.page_count();
    d.run(Cmd::Print);
    d.until("Asking the printer", 20, |d| d.control("Office Printer").is_some() && d.control("Sides").is_some());
    d.must("Booklet");
    d.steps(10);
    d.must("Print");
    d.ready();
    assert_eq!(d.told(), "Sent to Office Printer.", "{}", d.state());
    let v = pretend::PRINTED.lock().unwrap().clone();
    let (args, sheets) = v.iter().find(|x| x.0.iter().any(|a| a == "Booklet.pdf")).unwrap_or_else(|| panic!("{:?}", v.iter().map(|x| &x.0).collect::<Vec<_>>()));
    let t = args.join(" ");
    assert!(t.contains("-d Office") && t.contains("PageSize=A4") && t.contains("Duplex=DuplexTumble"), "{t}");
    let s = Doc::open(sheets.clone(), "").unwrap_or_else(|_| panic!("the sheets"));
    assert_eq!(s.page_count(), n.div_ceil(4) * 2);
    // The first side has the last and the first page.
    let first = Painter::new().text(&s, s.page_ids()[0], &Default::default()).0.plain();
    assert!(first.contains("Rainwater at Home"), "{first}");
    // The same as a file, with four pages on each sheet.
    let p = temp("Sheets.pdf");
    d.run(Cmd::Print);
    d.until("Asking the printer again", 20, |d| d.control("Sides").is_some());
    d.must("Several pages");
    d.must("Pages on a sheet");
    d.steps(3);
    d.must("4");
    d.must("Printer");
    d.steps(3);
    d.must("Save the sheets as a PDF");
    d.steps(6);
    d.answer(&p);
    d.must("Save…");
    d.ready();
    assert_eq!(read(&p).page_count(), n.div_ceil(4), "{}", d.state());
}

#[test]
fn many_files_are_done_at_once() {
    let mut d = Drive::test();
    for n in ["Plan", "Costs"] {
        file(&format!("Many/{n}.pdf"), &format!("# {n}\n\nOne page of it.\n"));
    }
    std::fs::write(temp("Many/Broken.pdf"), "this is no PDF file").unwrap();
    d.run(Cmd::Batch);
    d.answer(temp("Many"));
    d.must("Add a Folder…");
    d.steps(4);
    assert!(d.control("3 files").is_some(), "{}", d.names().join("\n"));
    d.must("Rotate pages");
    d.must("Set the title to the file name");
    d.must("Set a password");
    d.fill("New password", "tank");
    let out = folder("Done");
    d.answer(&out);
    d.must("Choose Folder and Start…");
    d.ready();
    // One broken file is named and does not stop the others.
    assert_eq!(d.title(), "Finished", "{}", d.state());
    d.key("Enter");
    assert_eq!(inside(&out), ["Costs.pdf", "Plan.pdf"]);
    for n in ["Costs", "Plan"] {
        let b = std::fs::read(out.join(format!("{n}.pdf"))).unwrap();
        assert!(matches!(Doc::open(b.clone(), ""), Err(OpenError::Password)), "{n}");
        let x = Doc::open(b, "tank").unwrap_or_else(|_| panic!("{n}"));
        assert_eq!((x.rotation(x.page_ids()[0]), x.info().title.as_str()), (90, n));
    }
}

#[test]
fn a_document_is_signed_and_checked() {
    let mut d = open();
    d.run(Cmd::SignDocument);
    let c = d.tab().view().area.center();
    d.drag(&[c, c + vec2(190., 70.)]);
    assert_eq!(d.title(), "Sign Document", "{}", d.state());
    d.must("Make an ID…");
    d.fill("Name", "Amal Rahman");
    d.fill("Password", "tank");
    d.fill("The same again", "tank");
    d.must("Make ID");
    d.until("Making the ID", 60, |d| d.title() == "Sign Document" && d.control("Sign and Save…").is_some());
    // The dialog grows when the ID is there.
    d.ready();
    d.fill("Password", "tonk");
    d.must("Sign and Save…");
    d.ready();
    assert_eq!(d.title(), "Sign Document", "a wrong password is noticed");
    d.fill("Password", "tank");
    d.fill("Reason", "I have read it");
    let p = temp("Signed.pdf");
    d.answer(&p);
    d.must("Sign and Save…");
    d.ready();
    assert_eq!(d.told(), "Signed and saved as Signed.pdf.", "{}", d.state());
    assert!(read(&p).is_signed());
    d.run(Cmd::ValidateAll);
    d.until("Checking the signature", 30, |d| !d.tab().signs.list.is_empty());
    let v = d.tab().signs.list.clone();
    assert_eq!(v.len(), 1, "{}", d.state());
    assert!(v[0].state == sign::State::Good && v[0].who == "Amal Rahman" && v[0].reason == "I have read it", "{:?}", (&v[0].who, &v[0].reason, v[0].bad()));
    // A comment is added to the end of the file, and the signature stays good for what it covers.
    d.choose("litre of water");
    d.run(Cmd::Tool(Tool::Highlight));
    d.run(Cmd::Save);
    d.ready();
    let b = std::fs::read(&p).unwrap();
    let doc = Doc::open(b, "").unwrap_or_else(|_| panic!("the signed file"));
    let v = sign::check(&doc, "", &[], &[]);
    assert!(v.len() == 1 && v[0].state == sign::State::Good, "{}", d.state());
    // The new document as it was signed, and the comment.
    assert_eq!(versions::count(&doc), 2);
}

#[test]
fn every_step_can_be_gone_back_to() {
    let mut d = open();
    let n = d.tab().doc.page_count();
    d.run(Cmd::RotateRight);
    d.run(Cmd::DuplicatePages);
    d.run(Cmd::Panel(Panel::History));
    d.steps(4);
    let turn = |d: &mut Drive| {
        let t = d.tab();
        (t.doc.rotation(t.doc.page_ids()[0]), t.doc.page_count())
    };
    assert_eq!(turn(&mut d), (90, n + 1));
    d.must("As opened");
    assert_eq!(turn(&mut d), (0, n));
    let last = d.tab().redo.first().map(|s| s.name.clone()).expect("a step to go on to");
    d.must(&last);
    assert_eq!(turn(&mut d), (90, n + 1), "{last}");
}

#[test]
fn a_bookmark_is_set_named_followed_and_deleted() {
    let mut d = open();
    d.run(Cmd::Panel(Panel::Bookmarks));
    d.run(Cmd::NextPage);
    d.ready();
    let at = d.tab().page();
    assert!(at > 0);
    let before = d.tab().outline().len();
    d.run(Cmd::AddBookmark);
    d.steps(4);
    d.text("Where the pipes go");
    d.key("Enter");
    d.steps(4);
    let has = |d: &mut Drive| {
        fn look(v: &[papermoth_core::outline::Outline]) -> bool {
            v.iter().any(|o| o.title == "Where the pipes go" || look(&o.kids))
        }
        look(d.tab().outline())
    };
    assert!(has(&mut d), "{}", d.state());
    d.run(Cmd::FirstPage);
    d.ready();
    assert_eq!(d.tab().page(), 0);
    d.must("Where the pipes go");
    d.ready();
    assert_eq!(d.tab().page(), at);
    let c = d.control("Where the pipes go").unwrap().center();
    d.click_with(c, PointerButton::Secondary, 1, Modifiers::NONE);
    d.must("Delete");
    assert!(!has(&mut d) && d.tab().outline().len() == before, "{}", d.state());
}

#[test]
fn a_comment_is_answered_ticked_and_sent() {
    let mut d = open();
    d.app().s.prefs.author = "Amal".into();
    d.choose("litre of water");
    d.run(Cmd::Tool(Tool::Highlight));
    d.run(Cmd::Deselect);
    d.app().s.prefs.author = "Basil".into();
    d.run(Cmd::CommentsList);
    d.steps(4);
    let row = d.control("Highlight, Amal").expect("a line in the list").center();
    d.click_with(row, PointerButton::Primary, 2, Modifiers::NONE);
    d.must("Reply");
    d.steps(3);
    d.text("Is that right?");
    d.must("Post Reply");
    d.must("Done");
    let page = d.tab().page_id(0);
    let look = |d: &mut Drive| {
        let v = d.tab().notes(page);
        let a = v.iter().find(|a| a.kind == Kind::Highlight).expect("the highlight").clone();
        let answers: Vec<(String, String)> = v.iter().filter(|x| x.reply_to == Some(a.id) && x.state.is_none()).map(|x| (x.author.clone(), x.contents.clone())).collect();
        let done = Annot::last_state(a.id, &v, true).and_then(|x| x.state.clone());
        (a.author.clone(), answers, done)
    };
    let want = ("Amal".to_string(), vec![("Basil".to_string(), "Is that right?".to_string())], Some("Marked".to_string()));
    assert_eq!(look(&mut d), want);
    // To someone else who has the same document.
    for (kind, ext) in [("FDF: everything, for Papermoth and Acrobat", "fdf"), ("XFDF: for programs that read XML", "xfdf")] {
        let p = temp(&format!("Guide comments.{ext}"));
        d.run(Cmd::Tab(0));
        d.run(Cmd::ExportComments);
        d.must("All");
        d.must(kind);
        d.answer(&p);
        d.must("Export…");
        d.ready();
        d.write("Copy", &guide());
        d.answer(&p);
        d.run(Cmd::ImportComments);
        d.ready();
        let page = d.tab().page_id(0);
        let v = d.tab().notes(page);
        let a = v.iter().find(|a| a.kind == Kind::Highlight).unwrap_or_else(|| panic!("{ext}: {}", d.state()));
        let answers = v.iter().filter(|x| x.reply_to == Some(a.id) && x.contents == "Is that right?").count();
        let done = Annot::last_state(a.id, &v, true).and_then(|x| x.state.clone());
        assert_eq!((a.author.as_str(), answers, done.as_deref()), ("Amal", 1, Some("Marked")), "{ext}");
    }
}

#[test]
fn numbers_and_watermarks_go_on_and_off() {
    let mut d = open();
    let n = d.tab().doc.page_count();
    let plain: Vec<String> = (0..2).map(|i| d.words(i)).collect();
    // Twice, as when someone changes a detail: the first one is replaced.
    for _ in 0..2 {
        d.run(Cmd::HeaderFooter);
        d.steps(4);
        d.must("Put On");
        d.ready();
    }
    let (a, b) = (d.words(0), d.words(1));
    assert_eq!((a.matches(&format!("Page 1 of {n}")).count(), b.matches(&format!("Page 2 of {n}")).count()), (1, 1), "{a}");
    d.run(Cmd::Watermark);
    d.steps(4);
    d.must("Put On");
    d.ready();
    assert!(d.words(0).contains("DRAFT") && d.words(1).contains("DRAFT"));
    d.run(Cmd::Bates);
    d.steps(4);
    d.must("Number");
    d.ready();
    assert!(d.words(0).contains("000001") && d.words(1).contains("000002"));
    d.run(Cmd::RemoveMarks);
    d.steps(4);
    d.must("Remove");
    d.ready();
    let after: Vec<String> = (0..2).map(|i| d.words(i)).collect();
    assert_eq!(after, plain);
}

#[test]
fn margins_are_cut_off_and_brought_back() {
    let mut d = open();
    let size = |d: &mut Drive| {
        let id = d.tab().page_id(0);
        d.tab().doc.page_size(id)
    };
    let whole = size(&mut d);
    d.run(Cmd::CropPages);
    d.steps(4);
    d.must("White Margins");
    d.must("Crop");
    d.ready();
    let cut = size(&mut d);
    assert!(cut.0 < whole.0 - 40. && cut.1 < whole.1 - 40., "{whole:?} {cut:?}");
    d.run(Cmd::CropPages);
    d.steps(4);
    d.must("Whole Page");
    d.must("Crop");
    d.ready();
    assert_eq!(size(&mut d), whole);
}

#[test]
fn two_versions_are_compared() {
    let mut d = Drive::test();
    d.write("Old", "# Order\n\nWe need four tanks of 200 litres by the ninth of May.\n\nPayment is due in thirty days.\n");
    d.write("New", "# Order\n\nWe need five tanks of 200 litres by the ninth of May.\n\nPayment is due in thirty days.\n\nThe lids are green.\n");
    d.run(Cmd::Compare);
    d.steps(3);
    d.must("Compare");
    d.ready();
    let name = d.tab().name.clone();
    assert_eq!(name, "New compared.pdf", "{}", d.state());
    assert_eq!(d.told(), "1 changed, 1 added. The list below names each one.");
    let page = d.tab().page_id(0);
    let v: Vec<String> = d.tab().notes(page).iter().map(|a| a.contents.clone()).collect();
    assert!(v.iter().any(|t| t.contains("four") && t.contains("five")) && v.iter().any(|t| t.contains("The lids are green")), "{v:?}");
}

#[test]
fn pages_come_from_and_go_to_other_files() {
    let mut d = open();
    let n = d.tab().doc.page_count();
    let p = file("Extra.pdf", "# Extra\n\nA page from another file.\n");
    d.answer(&p);
    d.run(Cmd::InsertPages);
    d.ready();
    assert_eq!(d.title(), "Insert Pages", "{}", d.state());
    d.must("Insert");
    d.ready();
    assert_eq!(d.tab().doc.page_count(), n + 1);
    assert!(d.words(1).contains("A page from another file"));
    // The first page takes the place of the third one.
    d.answer(&p);
    d.run(Cmd::ReplacePages);
    d.ready();
    assert_eq!(d.title(), "Replace Pages", "{}", d.state());
    d.fill("Replace the pages", "3");
    d.must("Replace");
    d.ready();
    assert!(d.words(2).contains("A page from another file"), "{}", d.state());
    assert_eq!(d.tab().doc.page_count(), n + 1);
    // Two of them into a document of their own.
    d.tab().picked.clear();
    d.run(Cmd::ExtractPages);
    d.steps(3);
    d.fill("Pages", "2-3");
    d.must("Extract");
    d.ready();
    let got = (d.app().tabs.len(), d.tab().doc.page_count());
    assert_eq!(got, (2, 2), "{}", d.state());
    assert!(d.words(0).contains("A page from another file") && d.words(1).contains("A page from another file"));
}

#[test]
fn closing_asks_about_changes() {
    let mut d = open();
    d.run(Cmd::RotateRight);
    d.run(Cmd::Close);
    assert_eq!(d.title(), "Save Changes?");
    d.must("Cancel");
    assert_eq!(d.app().tabs.len(), 1);
    let p = temp("Kept.pdf");
    d.run(Cmd::Close);
    d.answer(&p);
    d.must("Save");
    d.ready();
    assert!(d.app().tabs.is_empty(), "{}", d.state());
    let doc = read(&p);
    assert_eq!(doc.rotation(doc.page_ids()[0]), 90);
    // Opened again and changed, but not kept.
    d.open(vec![Picked::file(p.clone())]);
    d.run(Cmd::RotateRight);
    d.run(Cmd::Close);
    d.must("Don't Save");
    d.ready();
    assert!(d.app().tabs.is_empty(), "{}", d.state());
    let doc = read(&p);
    assert_eq!(doc.rotation(doc.page_ids()[0]), 90);
}

/// The button of the window itself, and the end of a session.
#[test]
fn the_window_asks_before_it_goes() {
    use egui::{ViewportCommand as Do, ViewportEvent, ViewportId};
    let mut d = open();
    let press = |d: &mut Drive, minimized: bool| {
        let v = d.h.input_mut().viewports.entry(ViewportId::ROOT).or_default();
        v.events.push(ViewportEvent::Close);
        (v.minimized, v.occluded) = (Some(minimized), Some(false));
        d.step();
        let done = d.h.output().viewport_output[&ViewportId::ROOT].commands.clone();
        let v = d.h.input_mut().viewports.entry(ViewportId::ROOT).or_default();
        v.events.clear();
        v.minimized = Some(false);
        done
    };
    d.run(Cmd::RotateRight);
    // Whatever is not saved stays, also when the window is minimized and closed from the task bar.
    for minimized in [false, true] {
        let done = press(&mut d, minimized);
        assert!(done.contains(&Do::CancelClose), "{done:?}");
        assert_eq!(done.contains(&Do::Minimized(false)), minimized, "{done:?}");
        d.steps(2);
        assert_eq!(d.title(), "Save Changes?", "{}", d.state());
        d.must("Cancel");
        assert!(d.app().tabs.len() == 1 && !d.app().quitting && !d.app().leaving, "{}", d.state());
    }
    // A dialog that is open gives way.
    d.run(Cmd::Preferences);
    assert_eq!(d.title(), "Preferences");
    press(&mut d, false);
    d.steps(2);
    assert_eq!(d.title(), "Save Changes?", "{}", d.state());
    d.must("Cancel");
    assert!(d.app().dialog.is_none() && !d.app().quitting, "{}", d.state());
    // With nothing left to ask it goes at once.
    d.key("cmd+z");
    d.ready();
    let p = temp("Leave.pdf");
    d.answer(&p);
    d.run(Cmd::SaveAs);
    d.ready();
    let mut done = press(&mut d, false);
    for _ in 0..3 {
        d.step();
        done.extend(d.h.output().viewport_output[&ViewportId::ROOT].commands.clone());
    }
    assert!(done.contains(&Do::Close) && d.app().leaving, "{done:?}");
}

#[test]
fn an_earlier_version_is_still_inside() {
    let mut d = open();
    let p = temp("Versions.pdf");
    d.answer(&p);
    d.run(Cmd::SaveAs);
    d.ready();
    d.run(Cmd::DeletePages);
    if d.app().dialog.is_some() {
        d.must("Delete");
    }
    d.ready();
    let n = d.tab().doc.page_count();
    d.run(Cmd::Save);
    d.ready();
    assert_eq!(read(&p).page_count(), n);
    // The original is kept beside the settings as well, from the first time it was written over.
    d.run(Cmd::Versions);
    d.ready();
    assert_eq!(d.title(), "Earlier Versions in This File", "{}", d.state());
    d.must("Version 1");
    d.must("Open");
    d.ready();
    let got = (d.app().tabs.len(), d.tab().doc.page_count());
    assert_eq!(got, (2, n + 1), "{}", d.state());
    assert!(d.words(0).contains("Rainwater at Home"));
}

#[test]
fn hidden_details_are_found_and_taken_out() {
    let mut d = open();
    let page = d.tab().page_id(0);
    d.tab().change("Set Properties", page, |x| {
        let mut i = x.info();
        i.author = "Someone Private".into();
        x.set_info(&i);
        x.attach("costs.txt", b"4,392", "");
    });
    d.run(Cmd::Examine);
    d.ready();
    assert_eq!(d.title(), "Examine and Clean Document", "{}", d.state());
    d.must("Take Out");
    d.ready();
    assert_eq!(d.tab().doc.info().author, "", "{}", d.state());
    let p = temp("Clean.pdf");
    d.answer(&p);
    d.run(Cmd::SaveAs);
    d.ready();
    let b = std::fs::read(&p).unwrap();
    assert!(!b.windows(7).any(|w| w == b"Private"));
}

#[test]
fn form_data_goes_out_and_comes_back() {
    let mut d = Drive::test();
    d.write("Form", "# Order\n\nName: ______________________\n\nTown: ______________________\n");
    d.run(Cmd::DetectFields);
    d.ready();
    if d.app().dialog.is_some() {
        d.key("Enter");
        d.ready();
    }
    let page = d.tab().page_id(0);
    let names: Vec<String> = d.tab().form().fields.iter().map(|f| f.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    d.tab().change("Fill", page, |x| {
        let mut f = x.form();
        x.fill(&mut f, 0, vec!["Amal, حصة".into()]);
        x.fill(&mut f, 1, vec!["Al Ain".into()]);
    });
    let values = |d: &mut Drive| -> Vec<String> { d.tab().form().fields.iter().map(|f| f.value.join("|")).collect() };
    for (b, ext) in [("FDF…", "fdf"), ("XFDF…", "xfdf"), ("Table (CSV)…", "csv")] {
        let p = temp(&format!("Form data.{ext}"));
        d.run(Cmd::ExportForm);
        d.answer(&p);
        d.must(b);
        d.ready();
        d.run(Cmd::ClearForm);
        d.ready();
        assert_eq!(values(&mut d), ["", ""]);
        d.answer(&p);
        d.run(Cmd::ImportForm);
        d.ready();
        assert_eq!(values(&mut d), ["Amal, حصة", "Al Ain"], "{ext}: {}", d.state());
    }
}

#[test]
fn files_are_put_inside_and_taken_out() {
    let mut d = open();
    let p = temp("costs.txt");
    std::fs::write(&p, "Tank 4,392").unwrap();
    d.answer(&p);
    d.run(Cmd::AttachToFile);
    d.steps(6);
    let all = d.names().join("\n");
    let c = d.control("costs.txt").unwrap_or_else(|| panic!("{all}")).center();
    let out = temp("costs again.txt");
    d.click_with(c, PointerButton::Secondary, 1, Modifiers::NONE);
    d.answer(&out);
    d.must("Save…");
    d.ready();
    assert_eq!(std::fs::read(&out).unwrap(), b"Tank 4,392");
    d.click_with(c, PointerButton::Secondary, 1, Modifiers::NONE);
    d.must("Delete");
    assert!(d.tab().doc.attachments().is_empty(), "{}", d.state());
}

#[test]
fn part_of_a_page_is_copied_as_a_picture() {
    let mut d = open();
    let r = d.place("Rainwater at Home");
    d.run(Cmd::Tool(Tool::Snapshot));
    d.drag(&[r.min - vec2(4., 4.), r.max + vec2(4., 4.)]);
    d.ready();
    let (w, h, rgba) = pretend::desk(|k| k.picture.clone()).unwrap_or_else(|| panic!("{}", d.state()));
    assert!(w > h && rgba.len() == w * h * 4, "{w} × {h}");
    let dark = rgba.chunks_exact(4).filter(|c| c[0] < 100).count();
    assert!(dark > 100 && dark < w * h / 2, "{dark} of {w} × {h}");
    // It can be laid on the page again, as large as it was.
    let k = d.tab().view().seen[0].scale;
    d.run(Cmd::Paste);
    d.ready();
    let papermoth_app::act::Sel::Notes { page, ids } = d.tab().sel.clone() else { panic!("{}", d.state()) };
    let a = d.tab().doc.annot(page, ids[0]).unwrap().rect;
    let want = (r.width() as f64 + 8.) / k;
    assert!((a.width() - want).abs() < 2., "{} for {want}", a.width());
    assert!(d.tab().is_dirty(), "{}", d.state());
}

#[test]
fn addresses_become_links() {
    let mut d = Drive::test();
    d.write("Links", "# Where to ask\n\nSee www.example.org/tanks or write to water@example.org about it.\n");
    d.run(Cmd::RemoveLinks);
    d.ready();
    d.run(Cmd::MakeLinks);
    d.ready();
    if d.app().dialog.is_some() {
        d.key("Enter");
        d.ready();
    }
    let page = d.tab().page_id(0);
    let v: Vec<String> = d.tab().notes(page).iter().filter(|a| a.kind == Kind::Link).map(|a| format!("{:?}", a.target)).collect();
    assert!(v.iter().any(|t| t.contains("www.example.org/tanks")) && v.iter().any(|t| t.contains("mailto:water@example.org")), "{v:?} {}", d.state());
}

#[test]
fn a_document_gets_smaller() {
    let mut d = Drive::test();
    // A photo of far more dots than a page needs.
    let (w, h) = (2400usize, 1800usize);
    let mut seed = 7u32;
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let n = (seed >> 16) as usize % 24;
            data.extend([(x * 200 / w + n) as u8, (y * 200 / h + n) as u8, ((x + y) * 200 / (w + h) + n) as u8]);
        }
    }
    let jpeg = papermoth_core::images::to_jpeg(&papermoth_core::images::Pixels { w: w as u32, h: h as u32, n: 3, data }, 92);
    let p = temp("Photo.jpg");
    std::fs::write(&p, jpeg).unwrap();
    d.open(vec![Picked::file(p)]);
    let before = temp("Photo large.pdf");
    d.answer(&before);
    d.run(Cmd::SaveAs);
    d.ready();
    d.run(Cmd::Shrink);
    d.ready();
    let after = temp("Photo small.pdf");
    d.answer(&after);
    d.must("Save As…");
    d.ready();
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let (a, b) = (size(&before), size(&after));
    assert!(b > 5_000 && b < a / 2, "{a} {b}: {}", d.state());
}

/// Another program writes to a file that is open here.
#[test]
fn a_file_changed_elsewhere_comes_in_anew() {
    let mut d = Drive::test();
    let p = file("Plan.pdf", "# The plan\n\nFirst thoughts.\n");
    d.open(vec![Picked::file(p.clone())]);
    d.until("A first look at the file", 20, |d| d.tab().disk.is_some());
    file("Plan.pdf", "# The plan\n\nSecond thoughts, a good deal longer.\n");
    d.until("The new version", 20, |d| d.words(0).contains("Second"));
    assert!(d.told().contains("Another program") && !d.tab().is_dirty(), "{}", d.state());
    d.key("cmd+z");
    d.ready();
    assert!(d.words(0).contains("First"), "{}", d.state());
    d.key("cmd+shift+z");
    d.ready();
    assert!(d.words(0).contains("Second") && !d.tab().is_dirty(), "{}", d.state());

    // Only touched: nothing to tell.
    let b = std::fs::read(&p).unwrap();
    std::fs::write(&p, &b).unwrap();
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
    let was = d.tab().disk;
    d.until("A look at the touched file", 20, |d| d.tab().disk != was);
    d.ready();
    assert!(!d.tab().outside && d.tab().undo.len() == 1, "{}", d.state());

    // With changes of one's own nothing is taken away; it is said, and saving asks.
    d.run(Cmd::RotateRight);
    file("Plan.pdf", "# The plan\n\nThird thoughts.\n");
    d.until("The notice", 20, |d| d.tab().outside);
    d.ready();
    assert!(d.words(0).contains("Second") && d.control("Show New Version").is_some(), "{:?}", d.names());
    d.run(Cmd::Save);
    d.ready();
    assert_eq!(d.title(), "File Was Changed", "{}", d.state());
    d.must("Cancel");
    assert!(words(&read(&p)).contains("Third") && d.tab().is_dirty());
    d.must("Show New Version");
    assert_eq!(d.title(), "Revert", "{}", d.state());
    d.must("Revert");
    d.ready();
    assert!(d.words(0).contains("Third") && !d.tab().is_dirty() && !d.tab().outside, "{}", d.state());

    // The other way round: one's own version replaces the other.
    d.run(Cmd::RotateRight);
    file("Plan.pdf", "# The plan\n\nFourth thoughts, of somebody else.\n");
    d.run(Cmd::Save);
    d.ready();
    d.must("Replace");
    d.ready();
    let x = read(&p);
    assert!(words(&x).contains("Third") && x.rotation(x.page_ids()[0]) == 90 && !d.tab().is_dirty(), "{}", d.state());
}

/// Saved again before the first time was done: the newest state is the one that stays.
#[test]
fn saving_twice_at_once() {
    let mut d = Drive::test();
    let p = file("Twice.pdf", "# Twice\n\nOver and over.\n");
    d.open(vec![Picked::file(p.clone())]);
    for _ in 0..3 {
        let page = d.tab().page_id(0);
        d.tab().change("Turn", page, |x| x.rotate_page(page, 90));
        let i = d.app().now;
        d.app().save(i, None, |_, ok| assert!(ok));
    }
    assert!(d.tab().saving && d.tab().after_save.len() == 2);
    // Closing waits for it too, and there is nothing left to ask.
    d.run(Cmd::Close);
    d.ready();
    assert!(d.app().tabs.is_empty() && d.app().dialog.is_none(), "{}", d.state());
    let x = read(&p);
    assert_eq!(x.rotation(x.page_ids()[0]), 270);
    let left: Vec<_> = std::fs::read_dir(p.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with(".Twice") && n.to_string_lossy().ends_with(".part")).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A PDF keeps its name and place, whatever its ending.
#[test]
fn a_pdf_without_its_ending() {
    let mut d = Drive::test();
    let p = file("Attachment 7", "# Seven\n\nIt came without an ending.\n");
    d.open(vec![Picked::file(p.clone())]);
    assert!(!d.tab().is_dirty() && d.tab().path.as_ref() == Some(&p), "{}", d.state());
    d.run(Cmd::RotateRight);
    d.run(Cmd::Save);
    d.ready();
    let x = read(&p);
    assert_eq!(x.rotation(x.page_ids()[0]), 90, "{}", d.state());
}
