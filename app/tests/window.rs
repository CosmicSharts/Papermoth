//! The whole window, driven the way a person would. Nothing is shown, no file dialog opens, and
//! nothing outside of a folder for temporary files is touched.

mod drive;

use drive::{Drive, guide, notes, open, temp};
use egui::{Color32, Modifiers, Shape, TextureId, pos2, vec2};
use papermoth_app::act::Sel;
use papermoth_app::command::{Cmd, Panel, Tool};
use papermoth_app::platform::Picked;
use papermoth_app::service::FAILED;
use papermoth_app::view::{Mode, Zoom};
use std::sync::atomic::Ordering::Relaxed;

/// Pages are pictures; no paper may be laid over them again.
#[test]
fn the_page_in_sight_is_not_covered() {
    let mut d = open();
    for c in ["FitWidth", "FitPage", "ActualSize", "ZoomIn", "TwoUpContinuous", "SinglePage", "Continuous"] {
        d.command(c);
        d.ready();
        d.steps(6);
        let area = d.tab().view().area;
        let alone = d.tab().view().seen.len() == 1;
        let (mut pictures, mut covered) = (0, false);
        for s in &d.h.output().shapes {
            let b = s.shape.visual_bounding_rect().intersect(area);
            if b.width() < 200. || b.height() < 200. {
                continue;
            }
            if s.shape.texture_id() != TextureId::default() {
                pictures += 1;
            } else if let Shape::Rect(r) = &s.shape
                && r.fill == Color32::WHITE
                && pictures > 0
            {
                covered = true;
            }
        }
        assert!(pictures > 0, "{c}: no picture of a page");
        // Several pages in sight are painted one after the other, each paper before its picture.
        assert!(!alone || !covered, "{c}: paper lies over the page");
    }
}

/// What is wrong with the dialog in front, on each of its cards: how large it is on the smallest screen
/// that is still common, and what people miss who hear it.
fn look_at(d: &mut Drive, faults: &mut Vec<String>) {
    use egui_kittest::kittest::NodeT;
    let mut cards: Vec<String> = d.h.root().children_recursive().filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Tab).filter_map(|n| n.accesskit_node().label()).collect();
    // Open documents have tabs, too.
    cards.retain(|c| !d.app().tabs.iter().any(|t| t.name == *c));
    for card in [String::new()].into_iter().chain(cards) {
        if !card.is_empty() {
            assert!(d.press(&card), "no card “{card}”");
            d.steps(4);
        }
        let Some(x) = &d.app().dialog else { panic!("“{card}” closed the dialog") };
        let (title, wide, size) = (x.title(), x.width(), d.app().dialog_size.1);
        println!("“{title}” {card} {:.0} × {:.0}", size.x, size.y);
        if size.y > 700. {
            faults.push(format!("“{title}” {card} is {:.0} high", size.y));
        }
        if (size.x - wide).abs() > 1. {
            faults.push(format!("“{title}” {card} is {:.0} wide, not {wide:.0}", size.x));
        }
        faults.extend(d.h.unnamed_widgets().into_iter().map(|w| format!("“{title}” {card}: without a name: {w}")));
    }
}

/// Every command, one after the other, in different situations: nothing breaks, and every dialog
/// can be left with Escape.
fn all_commands(prepare: fn(&mut Drive)) {
    let mut d = open();
    let mut seen: Vec<String> = vec![];
    let mut faults: Vec<String> = vec![];
    for c in Cmd::all() {
        // These reach out of the program in ways that no stand-in covers.
        if matches!(c, Cmd::Quit | Cmd::Scan | Cmd::ReadAloud | Cmd::ReadToEnd | Cmd::ReadFromHere) {
            continue;
        }
        if d.app().tabs.is_empty() {
            d.write("Guide", &guide());
        }
        prepare(&mut d);
        d.run(c);
        d.ready();
        let title = d.title();
        if !title.is_empty() && !seen.contains(&title) {
            look_at(&mut d, &mut faults);
            seen.push(title);
        }
        for _ in 0..6 {
            if d.app().dialog.is_none() {
                break;
            }
            d.key("Escape");
        }
        assert!(d.app().dialog.is_none(), "{} leaves a dialog open: {}", c.name(), d.state());
        d.key("Escape");
        assert_eq!(FAILED.load(Relaxed), 0, "{} made a job fail", c.name());
    }
    d.ready();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
#[test]
fn all_commands_with_nothing_chosen() {
    all_commands(|_| {});
}
#[test]
fn all_commands_with_words_chosen() {
    all_commands(|d| {
        d.app().s.tool = Tool::Select;
        d.run(Cmd::SelectAll);
    });
}
#[test]
fn all_commands_with_a_comment_chosen() {
    all_commands(|d| {
        let t = d.tab();
        t.act = Default::default();
        let page = t.page_id(0);
        let ids = t.doc.annot_ids(page);
        let id = ids.first().copied().unwrap_or_else(|| {
            let mut a = papermoth_core::annots::Annot { kind: papermoth_core::annots::Kind::Square, rect: kurbo::Rect::new(100., 600., 200., 660.), ..Default::default() };
            a.contents = "A box".into();
            t.change("Box", papermoth_app::tab::Touch::Pages(vec![page]), |d| d.add_annot(page, &a))
        });
        t.sel = Sel::Notes { page, ids: vec![id] };
    });
}

#[test]
fn highlight_undo_save_and_open_again() {
    let mut d = open();
    d.run(Cmd::Tool(Tool::Highlight));
    d.choose("short guide");
    assert_eq!(notes(&mut d), 1, "{}", d.state());
    d.key("cmd+z");
    assert_eq!(notes(&mut d), 0, "{}", d.state());
    d.key("cmd+shift+z");
    assert_eq!(notes(&mut d), 1, "{}", d.state());
    let p = temp("highlight.pdf");
    d.answer(&p);
    d.run(Cmd::SaveAs);
    d.ready();
    assert!(p.is_file(), "{}", d.state());
    assert!(!d.tab().is_dirty());
    d.run(Cmd::Close);
    assert!(d.app().tabs.is_empty(), "{}", d.state());
    d.open(vec![Picked::file(p)]);
    assert_eq!(notes(&mut d), 1, "{}", d.state());
    assert!(d.words(0).contains("short guide"));
}

#[test]
fn words_are_edited_in_place() {
    let mut d = open();
    d.run(Cmd::Tool(Tool::EditText));
    let r = d.place("short guide");
    d.click(pos2(r.min.x + 1., r.center().y));
    d.text("very ");
    d.run(Cmd::Tool(Tool::Select));
    d.ready();
    let w = d.words(0);
    assert!(w.contains("A very short guide"), "{}\n{}", d.state(), &w[..200]);
    d.key("cmd+z");
    d.ready();
    assert!(d.words(0).contains("A short guide"), "{}", d.state());
    // Escape ends the writing and keeps the words; Undo takes them back.
    d.run(Cmd::Tool(Tool::EditText));
    let r = d.place("short guide");
    d.click(pos2(r.min.x + 1., r.center().y));
    d.text("really ");
    d.key("Escape");
    d.ready();
    assert!(!d.tab().act.editing() && d.words(0).contains("A really short guide"), "{}", d.state());
    d.key("cmd+z");
    d.ready();
    assert!(d.words(0).contains("A short guide"), "{}", d.state());
}

/// Every group of tools opens in the modern look, and everything in it has a name.
#[test]
fn the_modern_look() {
    use papermoth_app::modern::{Group, Place};
    let mut d = open();
    d.run(Cmd::ModernLook);
    d.ready();
    for g in ["Edit PDF", "Fill & Sign", "Export PDF", "Organize Pages", "Comment", "Scan & OCR", "Protect", "Prepare Form", "Create PDF"] {
        d.must(g);
        d.ready();
        assert_eq!(d.app().s.group.map(|g| g.title()), Some(g), "{}", d.state());
    }
    d.must("Close Tools");
    d.ready();
    assert!(d.app().s.group.is_none());
    // Words are changed with the panel at the right.
    d.must("Edit PDF");
    d.ready();
    assert!(d.app().s.edit_all && d.app().s.group == Some(Group::Edit));
    let r = d.place("short guide");
    d.click(pos2(r.min.x + 1., r.center().y));
    d.text("very ");
    d.must("B");
    d.text("fine ");
    d.must("Close Tools");
    d.ready();
    assert!(!d.app().s.edit_all && d.words(0).contains("A very fine short guide"), "{}", d.state());
    // From editing straight to other tools.
    d.run(Cmd::EditPage);
    d.ready();
    assert_eq!(d.app().s.group, Some(Group::Edit));
    d.must("Comment");
    d.ready();
    assert!(!d.app().s.edit_all && d.app().s.group == Some(Group::Comment), "{}", d.state());
    d.must("Close Tools");
    d.ready();
    // The first page and back.
    d.must("Home");
    d.ready();
    assert_eq!(d.app().s.place, Place::Home);
    d.must("Tools");
    d.ready();
    d.must("Redact");
    d.ready();
    assert!(d.app().s.place == Place::File && d.app().s.group == Some(Group::Redact));
    d.must("Close Tools");
    // The words in the field above the list.
    d.must("Search tools");
    d.text("watermark");
    d.ready();
    d.key("Enter");
    d.ready();
    assert!(d.title().contains("Watermark"), "{}", d.title());
    d.key("Escape");
    d.run(Cmd::DarkWindow);
    d.ready();
    d.run(Cmd::Find);
    d.text("tank");
    d.ready();
    assert!(d.tab().find.total > 20, "{}", d.state());
    d.must("Close Find");
    d.run(Cmd::ClassicLook);
    d.ready();
    d.must("Create PDF");
}

/// The box around words is pulled at its side, moved by its grip, and Undo takes that back.
#[test]
fn text_boxes_change_their_size() {
    use papermoth_app::act::Act;
    let mut d = open();
    d.must("Edit");
    let r = d.place("short guide");
    d.click(pos2(r.min.x + 1., r.center().y));
    let size = |d: &mut Drive| match &d.tab().act {
        Act::Edit(e) => (e.width, e.height, e.m.translation()),
        _ => panic!("no longer writing: {}", d.state()),
    };
    let was = size(&mut d);
    let plain = |s: String| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = plain(d.words(0));
    let c = d.control("Text Box: Right Edge").expect("a side to pull").center();
    d.drag(&[c, c - vec2(170., 0.)]);
    let now = size(&mut d);
    assert!(now.0 < was.0 - 50. && now.1 > was.1 + 8. && now.2 == was.2, "{was:?} {now:?}");
    // Still writing, at the same place.
    d.text("very ");
    // The words first, then the box.
    let mut n = 0;
    while size(&mut d) != was && n < 6 {
        d.key("cmd+z");
        n += 1;
    }
    assert!(n > 1 && size(&mut d) == was, "after {n}: {:?} {was:?}", size(&mut d));
    let text = |d: &mut Drive| match &d.tab().act { Act::Edit(e) => e.w.text.clone(), _ => String::new() };
    assert!(text(&mut d).contains("A short guide"), "{}", text(&mut d));
    let c = d.control("Text Box: Left Edge").unwrap().center();
    d.drag(&[c, c + vec2(120., 0.)]);
    let now = size(&mut d);
    assert!(now.0 < was.0 - 30. && now.2.x > was.2.x + 30., "{was:?} {now:?}");
    let c = d.control("Move Text Box").unwrap().center();
    d.drag(&[c, c + vec2(-30., -20.)]);
    let moved = size(&mut d);
    assert!(moved.0 == now.0 && moved.2.x < now.2.x - 5. && moved.2.y > now.2.y + 5., "{now:?} {moved:?}");
    d.key("Escape");
    d.ready();
    assert_eq!({ let mut v: Vec<String> = plain(d.words(0)).split(' ').map(String::from).collect(); v.sort(); v }, { let mut v: Vec<String> = words.split(' ').map(String::from).collect(); v.sort(); v });
    // A text box of one's own.
    d.must("Edit");
    d.ready();
    d.run(Cmd::Tool(Tool::TextBox));
    let c = d.tab().view().area.center();
    d.drag(&[c, c + vec2(200., 60.)]);
    d.text("A note in a box");
    let was = size(&mut d);
    let c = d.control("Text Box: Bottom Right Corner").unwrap().center();
    d.drag(&[c, c + vec2(60., 40.)]);
    let now = size(&mut d);
    assert!(now.0 > was.0 + 10. && now.1 > was.1 + 10., "{was:?} {now:?}");
    d.key("Escape");
    d.ready();
    assert!(!d.tab().act.editing(), "{}", d.state());
}

/// Text boxes are chosen by their frame, alone or with others, and moved by the arrow keys.
#[test]
fn text_boxes_are_chosen_and_moved() {
    use papermoth_app::act::Sel;
    let mut d = open();
    let f = temp("Blue.png");
    image::RgbImage::from_pixel(80, 40, image::Rgb([30, 30, 200])).save(&f).unwrap();
    d.run(Cmd::FitPage);
    d.ready();
    // Where words stand on the page itself.
    let spot = |d: &mut Drive, w: &str| {
        let r = d.place(w);
        let b = d.tab().view().seen[0].back_rect(r);
        (b.x0, b.y0)
    };
    let near = |a: (f64, f64), b: (f64, f64), x: f64, y: f64| (b.0 - a.0 - x).abs() < 0.1 && (b.1 - a.1 - y).abs() < 0.1;
    let count = |d: &mut Drive| match &d.tab().sel { Sel::Items { ids, words, .. } => (ids.len(), words.len()), _ => (0, 0) };
    let sorted = |s: String| { let mut v: Vec<String> = s.split_whitespace().map(String::from).collect(); v.sort(); v };
    let (one, two) = ("A short guide", "Step 1");
    let (a, b, all) = (spot(&mut d, one), spot(&mut d, two), sorted(d.words(0)));
    d.must("Edit");
    d.ready();
    // The frame is just beside the words.
    let r = d.place(one);
    let edge = pos2(r.min.x - 4., r.center().y);
    d.click(edge);
    assert!(count(&mut d) == (0, 1) && !d.tab().act.editing(), "{}", d.state());
    for k in ["Right", "Right", "Right", "shift+Down"] {
        d.key(k);
    }
    d.ready();
    let now = spot(&mut d, one);
    assert!(near(a, now, 3., -10.) && near(b, spot(&mut d, two), 0., 0.), "{a:?} {now:?}, {b:?} {:?}\n{}", spot(&mut d, two), d.words(0));
    assert_eq!(sorted(d.words(0)), all);
    // Many keys in a row are one step.
    d.key("cmd+z");
    d.ready();
    assert!(near(a, spot(&mut d, one), 0., 0.) && count(&mut d) == (0, 1), "{}", d.state());
    d.key("Left");
    let c = d.place(one).center();
    d.drag(&[c, c + vec2(0., 16.)]);
    d.key("cmd+z");
    d.ready();
    assert!(near(a, spot(&mut d, one), -1., 0.) && count(&mut d) == (0, 1), "{}", d.state());
    d.key("cmd+shift+z");
    d.key("cmd+z");
    d.key("Up");
    d.ready();
    assert!(near(a, spot(&mut d, one), -1., 1.), "{:?} {}", spot(&mut d, one), d.state());
    d.key("cmd+z");
    d.key("cmd+z");
    d.ready();
    // Escape while writing leaves the box chosen; Shift takes a second one.
    let r = d.place(one);
    d.click(pos2(r.min.x + 2., r.center().y));
    assert!(d.tab().act.editing());
    d.key("Escape");
    assert_eq!(count(&mut d), (0, 1), "{}", d.state());
    let r = d.place(two);
    d.click_with(r.center(), egui::PointerButton::Primary, 1, egui::Modifiers::SHIFT);
    assert_eq!(count(&mut d), (0, 2), "{}", d.state());
    for _ in 0..5 {
        d.key("Up");
    }
    d.key("shift+Left");
    d.ready();
    assert!(near(a, spot(&mut d, one), -10., 5.) && near(b, spot(&mut d, two), -10., 5.), "{:?} {:?}", spot(&mut d, one), spot(&mut d, two));
    // Pulled with the mouse from where the keys left them, and then on with the keys.
    let (r, k) = (d.place(two), d.tab().view().seen[0].scale);
    d.drag(&[r.center(), r.center() + vec2(24., 0.)]);
    d.key("Right");
    d.ready();
    let x = -10. + 24. / k + 1.;
    assert!(near(a, spot(&mut d, one), x, 5.) && near(b, spot(&mut d, two), x, 5.), "{a:?} {:?} {x}", spot(&mut d, one));
    assert_eq!(sorted(d.words(0)), all);
    // A click without pulling opens the words.
    let r = d.place(two);
    d.click(r.center());
    assert!(d.tab().act.editing(), "{}", d.state());
    d.key("Escape");
    d.key("Escape");
    while !d.tab().undo.is_empty() && d.tab().is_dirty() && !near(a, spot(&mut d, one), 0., 0.) {
        d.key("cmd+z");
        d.ready();
    }
    assert!(near(b, spot(&mut d, two), 0., 0.));
    // A picture and a text box together.
    let page = d.tab().page_id(0);
    let m = d.tab().doc.page_matrix(page).inverse();
    let to = m.transform_rect_bbox(kurbo::Rect::new(100., 8., 180., 48.));
    let png = std::fs::read(&f).unwrap();
    d.tab().change("Picture", papermoth_app::tab::Touch::Pages(vec![page]), |d| {
        let p = d.add_picture(&png).unwrap();
        d.stamp_page(page, p.id, kurbo::Affine::translate((to.x0, to.y0)) * kurbo::Affine::scale_non_uniform(to.width(), to.height()) * p.m, false, None);
    });
    d.ready();
    let c = d.tab().view().seen[0].out_rect(to).center();
    d.click(c);
    assert_eq!(count(&mut d), (1, 0), "{}", d.state());
    let r = d.place(one);
    d.click_with(r.center(), egui::PointerButton::Primary, 1, egui::Modifiers::SHIFT);
    assert_eq!(count(&mut d), (1, 1), "{}", d.state());
    d.key("shift+Right");
    d.ready();
    let picture = |d: &mut Drive| {
        let (t, s) = d.app().both().unwrap();
        let sc = t.items_now(&mut s.service, page);
        let r = sc.items.iter().find(|i| matches!(i.kind, papermoth_core::content::ItemKind::Image { .. })).map(|i| i.bbox);
        r.map(|r| (r.x0, r.y0))
    };
    let at = picture(&mut d).unwrap();
    assert!(near(a, spot(&mut d, one), 10., 0.) && near((to.x0, to.y0), at, 10., 0.), "{at:?} {to:?}");
    // Both go, and nothing else.
    d.key("Delete");
    d.ready();
    assert!(picture(&mut d).is_none() && !d.words(0).contains(one) && d.words(0).contains(two), "{}", d.state());
    d.key("cmd+z");
    d.ready();
    assert!(picture(&mut d).is_some() && d.words(0).contains(one));
    // All of the page, by the keyboard and by a box drawn around it.
    d.key("cmd+a");
    let n = count(&mut d);
    assert!(n.0 >= 1 && n.1 > 5, "{n:?}");
    d.key("Escape");
    let p = d.tab().view().seen[0].rect;
    d.drag(&[p.min + vec2(3., 3.), p.max - vec2(3., 3.)]);
    assert_eq!(count(&mut d).1, n.1, "{}", d.state());
}

/// Pictures keep their size when they are copied, and a click takes them and not the words behind.
#[test]
fn pictures_are_pasted_as_they_are() {
    use papermoth_app::act::Sel;
    use papermoth_app::platform::pretend;
    let mut d = open();
    let mut b = vec![];
    image::RgbImage::from_fn(300, 150, |x, y| image::Rgb([(x / 2) as u8, y as u8, 200])).write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
    d.run(Cmd::FitPage);
    d.ready();
    let page = d.tab().page_id(0);
    let stamp = |d: &mut Drive, r: kurbo::Rect, under: bool| {
        d.tab().change("Picture", papermoth_app::tab::Touch::Pages(vec![page]), |d| {
            let p = d.add_picture(&b).unwrap();
            d.stamp_page(page, p.id, kurbo::Affine::translate((r.x0, r.y0)) * kurbo::Affine::scale_non_uniform(r.width(), r.height()) * p.m, under, None);
        });
        d.ready();
    };
    let sizes = |d: &mut Drive| {
        let (t, s) = d.app().both().unwrap();
        let sc = t.items_now(&mut s.service, page);
        sc.items.iter().filter(|i| matches!(i.kind, papermoth_core::content::ItemKind::Image { .. })).map(|i| (i.bbox.width().round(), i.bbox.height().round())).collect::<Vec<_>>()
    };
    let picked = |d: &mut Drive| matches!(&d.tab().sel, Sel::Items { ids, words, .. } if ids.len() == 1 && words.is_empty()) && !d.tab().act.editing();
    // Over the words of a paragraph.
    let w = d.place("Part 0 of step 1");
    let at = d.tab().view().seen[0].back_rect(w);
    let r = kurbo::Rect::from_center_size(at.center(), (90., 45.));
    stamp(&mut d, r, false);
    d.must("Edit");
    d.ready();
    let c = w.center();
    d.click(c);
    assert!(picked(&mut d), "{}", d.state());
    // Copied and pasted: twice the same, though the clipboard holds a larger one for others.
    d.run(Cmd::Copy);
    let big = pretend::desk(|k| k.picture.as_ref().map(|p| (p.0, p.1))).unwrap();
    assert!(big.0 > 300, "{big:?}");
    d.run(Cmd::Paste);
    d.ready();
    assert!(picked(&mut d), "{}", d.state());
    assert_eq!(sizes(&mut d), [(90., 45.), (90., 45.)]);
    // One from another program is as large as it says, and a part of the page.
    pretend::desk(|k| k.picture = Some((200, 100, [9u8, 90, 9, 255].repeat(20000))));
    d.run(Cmd::Paste);
    d.ready();
    assert!(picked(&mut d), "{}", d.state());
    assert_eq!(sizes(&mut d)[2], (100., 50.));
    for _ in 0..3 {
        d.key("cmd+z");
    }
    d.ready();
    assert!(sizes(&mut d).is_empty(), "{:?}", sizes(&mut d));
    // Behind the words it is taken beside them, and the words themselves are still written in.
    let r = kurbo::Rect::new(at.x0 - 30., at.y0 - 40., at.x1 + 30., at.y1 + 40.);
    stamp(&mut d, r, true);
    d.click(c);
    assert!(d.tab().act.editing(), "{}", d.state());
    d.key("Escape");
    d.key("Escape");
    let p = d.tab().view().seen[0].out_rect(r).left_center() + vec2(4., 0.);
    d.click(p);
    assert!(picked(&mut d), "{}", d.state());
    d.key("cmd+z");
    // One that was laid on the page as a stamp is taken, too.
    d.must("Edit");
    d.point(c);
    d.run(Cmd::Paste);
    d.ready();
    assert!(matches!(d.tab().sel, Sel::Notes { .. }), "{}", d.state());
    d.key("Escape");
    d.must("Edit");
    d.ready();
    d.click(c);
    assert!(matches!(d.tab().sel, Sel::Notes { .. }) && !d.tab().act.editing(), "{}", d.state());
}

/// A file that comes while a dialog is there waits, so that the dialog keeps the document it is about.
#[test]
fn a_file_waits_for_the_dialog() {
    let mut d = open();
    let n = d.tab().doc.page_count();
    let f = temp("Short.md");
    std::fs::write(&f, "# Short\n\nOne page.\n").unwrap();
    d.run(Cmd::DeletePages);
    d.ready();
    d.open(vec![Picked::file(f.clone())]);
    assert!(d.app().tabs.len() == 1 && d.app().dialog.is_some(), "{}", d.state());
    d.must("Delete");
    d.ready();
    assert_eq!(d.app().tabs.len(), 2, "{}", d.state());
    assert_eq!(d.app().tabs[0].doc.page_count(), n - 1);
    assert!(d.tab().name.starts_with("Short") && d.tab().doc.page_count() == 1, "{}", d.state());
    // Printing, with the longer file behind.
    d.app().go_tab(0);
    d.run(Cmd::Print);
    d.ready();
    d.open(vec![Picked::file(f)]);
    d.steps(4);
    assert!(d.tab().name.starts_with("Guide"), "{}", d.state());
    d.key("Escape");
    d.ready();
    assert!(d.app().dialog.is_none() && d.app().tabs.len() == 3, "{}", d.state());
}

/// One button for words and pictures.
#[test]
fn edit_takes_words_and_pictures() {
    let mut d = open();
    let f = temp("Red.png");
    image::RgbImage::from_pixel(80, 40, image::Rgb([200, 30, 30])).save(&f).unwrap();
    d.must("Edit");
    assert!(d.app().s.edit_all && d.app().s.tool == Tool::EditText);
    let r = d.place("short guide");
    d.click(pos2(r.min.x + 1., r.center().y));
    d.text("very ");
    d.must("Edit");
    d.ready();
    assert!(!d.app().s.edit_all && d.app().s.tool == Tool::Select, "{}", d.state());
    assert!(d.words(0).contains("A very short guide"), "{}", d.state());
    // A picture, put in the empty lower margin.
    let page = d.tab().page_id(0);
    let m = d.tab().doc.page_matrix(page).inverse();
    let to = m.transform_rect_bbox(kurbo::Rect::new(100., 8., 180., 48.));
    let png = std::fs::read(&f).unwrap();
    d.tab().change("Picture", papermoth_app::tab::Touch::Pages(vec![page]), |d| {
        let p = d.add_picture(&png).unwrap();
        d.stamp_page(page, p.id, kurbo::Affine::translate((to.x0, to.y0)) * kurbo::Affine::scale_non_uniform(to.width(), to.height()) * p.m, false, None);
    });
    d.run(Cmd::FitPage);
    d.ready();
    d.run(Cmd::EditPage);
    let c = d.tab().view().seen[0].out_rect(to).center();
    d.click(c);
    d.ready();
    assert!(matches!(d.tab().sel, papermoth_app::act::Sel::Items { .. }) && d.app().s.tool == Tool::EditObject, "{}", d.state());
    // From the picture straight to the words again.
    let r = d.place("short guide");
    d.click(pos2(r.min.x + 1., r.center().y));
    assert!(d.tab().act.editing(), "{}", d.state());
    for _ in 0..3 {
        d.key("Escape");
    }
    assert!(!d.app().s.edit_all && d.app().s.tool == Tool::Select, "{}", d.state());
}

/// The strip with fonts and colors opens above the page when a comment is chosen. The page stays
/// where it is, and a comment that is pulled goes as far as the mouse.
#[test]
fn the_page_stays_when_a_strip_opens() {
    let mut d = open();
    d.run(Cmd::ActualSize);
    let c = d.tab().view().area.center();
    d.wheel(c, vec2(0., -300.), Modifiers::NONE);
    d.steps(40);
    let page = d.tab().page_id(0);
    let m = d.tab().doc.page_matrix(page).inverse();
    let mut a = papermoth_core::annots::Annot { kind: papermoth_core::annots::Kind::Square, rect: m.transform_rect_bbox(kurbo::Rect::new(100., 420., 200., 480.)), width: 3., ..Default::default() };
    a.contents = "A box".into();
    d.tab().change("Box", papermoth_app::tab::Touch::Pages(vec![page]), |d| d.add_annot(page, &a));
    d.ready();
    let place = |d: &mut Drive| d.tab().view().seen[0].rect.min;
    let (before, area) = (place(&mut d), d.tab().view().area);
    let at = d.tab().view().seen[0].out_rect(a.rect);
    d.drag(&[at.left_center(), at.left_center() + vec2(40., 30.)]);
    d.ready();
    assert!(d.tab().view().area.min.y > area.min.y, "the strip is there: {}", d.state());
    assert_eq!(place(&mut d), before, "{}", d.state());
    let now = d.tab().doc.annots(page).into_iter().find(|n| n.contents == "A box").map(|n| d.tab().view().seen[0].out_rect(n.rect)).expect("the box");
    let by = now.min - at.min;
    assert!((by - vec2(40., 30.)).length() < 3., "{by:?}");
    d.key("Escape");
    d.key("Escape");
    d.steps(4);
    assert_eq!((d.tab().view().area, place(&mut d)), (area, before), "{}", d.state());
}

/// What was typed into a dialog is not lost by a click beside it.
#[test]
fn a_click_beside_a_dialog_does_nothing() {
    let mut d = open();
    d.run(Cmd::Watermark);
    let title = d.title();
    assert!(!title.is_empty());
    d.click(pos2(30., 700.));
    d.steps(4);
    assert_eq!(d.title(), title);
    d.key("Escape");
    assert_eq!(d.title(), "");
}

#[test]
fn finding_words() {
    let mut d = open();
    d.key("cmd+f");
    d.text("tank stands");
    d.ready();
    let n = d.tab().find.total;
    assert_eq!(n, 48, "{}", d.state());
    d.key("Enter");
    d.key("Enter");
    d.ready();
    assert!(d.tab().find.at.is_some(), "{}", d.state());
    d.key("Escape");
    assert!(!d.tab().find.open);
}

/// The number of places follows the document, and goes back with it.
#[test]
fn counts_follow_the_changes() {
    let mut d = open();
    d.run(Cmd::SearchAll);
    d.steps(3);
    d.text("firm ground");
    d.ready();
    let n = d.tab().find.total;
    assert_eq!(n, 48, "{}", d.state());
    d.run(Cmd::ReplaceWords);
    d.fill("Find", "firm ground");
    d.fill("Replace with", "solid stone");
    d.must("Replace All");
    d.ready();
    let n = d.tab().find.total;
    assert_eq!(n, 0, "{}", d.state());
    d.run(Cmd::Undo);
    d.ready();
    let n = d.tab().find.total;
    assert_eq!(n, 48, "{}", d.state());
    assert!(d.names().iter().any(|n| n.contains("firm ground") && n.contains("Page ")), "{}", d.names().join("\n"));
}

/// A word that only stands on the last of many pages is found, however long reading them takes.
#[test]
fn a_far_word_is_found() {
    let mut d = Drive::test();
    let mut t: String = (0..160).map(|i| format!("# Part {i}\n\n{}\n\n---\n\n", "The rain falls on the roof and runs into the tank. ".repeat(60))).collect();
    t.push_str("# The end\n\nHere stands the word heliotrope.\n");
    d.write("Long", &t);
    let n = d.tab().doc.page_count();
    assert!(n > 100, "{n} pages");
    d.key("cmd+f");
    d.text("heliotrope");
    d.ready();
    let at = d.tab().find.at.clone();
    assert_eq!(at.map(|a| a.0), Some(n - 1), "{}", d.state());
    assert_eq!(d.tab().page(), n - 1, "{}", d.state());
    // Backwards from there it goes round to the same one.
    d.key("shift+Enter");
    d.ready();
    let f = &d.tab().find;
    assert!(f.at.is_some() && f.total == 1 && !f.missed, "{}", d.state());
    d.text("x");
    d.ready();
    let f = &d.tab().find;
    assert!(f.at.is_none() && f.total == 0 && f.missed, "{}", d.state());
}

#[test]
fn replacing_words_everywhere() {
    let mut d = open();
    d.run(Cmd::ReplaceWords);
    d.text("firm ground");
    d.key("Tab");
    d.text("solid stone");
    assert!(d.press("Replace All"), "{}", d.state());
    d.ready();
    let n = d.tab().doc.page_count();
    let all: String = (0..n).map(|i| d.words(i)).collect();
    assert_eq!(all.matches("solid stone").count(), 48, "{}", d.state());
    assert!(!all.contains("firm ground"));
    d.key("cmd+z");
    d.ready();
    assert!(d.words(0).contains("firm ground") || d.words(1).contains("firm ground"), "{}", d.state());
}

#[test]
fn drawing_tools_leave_one_comment_each() {
    let mut d = open();
    let area = d.tab().view().area;
    let at = |x: f32, y: f32| area.min + vec2(area.width() * x, area.height() * y);
    for t in [Tool::Line, Tool::Arrow, Tool::Rect, Tool::Oval, Tool::Pencil, Tool::Distance] {
        let was = notes(&mut d);
        d.run(Cmd::Tool(t));
        d.drag(&[at(0.4, 0.4), at(0.5, 0.5), at(0.6, 0.45)]);
        d.key("Escape");
        d.key("Escape");
        assert_eq!(notes(&mut d), was + 1, "{t:?}: {}", d.state());
    }
    for t in [Tool::Tick, Tool::Cross, Tool::Dot, Tool::Note] {
        let was = notes(&mut d);
        d.run(Cmd::Tool(t));
        d.click(at(0.5, 0.6));
        d.key("Escape");
        d.key("Escape");
        assert_eq!(notes(&mut d), was + 1, "{t:?}: {}", d.state());
    }
    for t in [Tool::TextBox, Tool::Typewriter] {
        let was = notes(&mut d);
        d.run(Cmd::Tool(t));
        d.drag(&[at(0.3, 0.2), at(0.6, 0.3)]);
        d.text("Hello there");
        d.run(Cmd::Tool(Tool::Select));
        assert_eq!(notes(&mut d), was + 1, "{t:?}: {}", d.state());
    }
    // Each of them can be taken back.
    let n = d.tab().undo.len();
    for _ in 0..n {
        d.key("cmd+z");
    }
    assert_eq!(notes(&mut d), 0, "{}", d.state());
}

/// What is typed right after placing a note goes into it.
#[test]
fn a_note_is_written_at_once() {
    let mut d = open();
    let at = d.tab().view().area.center();
    d.run(Cmd::Tool(Tool::Note));
    d.click(at);
    d.text("Please check this");
    let a = d.app();
    a.finish_work();
    let doc = d.tab().doc.clone();
    let v: Vec<String> = doc.page_ids().iter().flat_map(|p| doc.annots(*p)).map(|a| a.contents.clone()).collect();
    assert_eq!(v, ["Please check this"], "{}", d.state());
}

/// The field for finding on the toolbar and the one in the panel each get the keyboard when asked.
#[test]
fn searching_in_the_panel() {
    let mut d = open();
    d.run(Cmd::SearchAll);
    d.steps(3);
    let now = |d: &mut Drive| d.app().s.ctx.memory(|m| m.focused());
    assert_eq!(now(&mut d), Some(egui::Id::unique("search words")), "{}", d.state());
    d.text("tank stands");
    d.ready();
    let n = d.tab().find.total;
    assert_eq!(n, 48, "{}", d.state());
    d.run(Cmd::Find);
    d.steps(3);
    assert_eq!(now(&mut d), Some(egui::Id::unique("find box")), "{}", d.state());
}

#[test]
fn pages_are_turned_doubled_and_deleted() {
    let mut d = open();
    let n = d.tab().doc.page_count();
    let id = d.tab().page_id(0);
    let (w, h) = d.tab().doc.page_size(id);
    d.run(Cmd::RotateRight);
    d.ready();
    assert_eq!(d.tab().doc.page_size(id), (h, w), "{}", d.state());
    d.run(Cmd::DuplicatePages);
    d.ready();
    assert_eq!(d.tab().doc.page_count(), n + 1, "{}", d.state());
    d.run(Cmd::DeletePages);
    if d.app().dialog.is_some() {
        d.key("Enter");
    }
    d.ready();
    assert_eq!(d.tab().doc.page_count(), n, "{}", d.state());
    for _ in 0..3 {
        d.key("cmd+z");
    }
    d.ready();
    assert_eq!((d.tab().doc.page_count(), d.tab().doc.page_size(id)), (n, (w, h)), "{}", d.state());
}

#[test]
fn a_form_is_made_and_filled_in() {
    let mut d = Drive::test();
    d.write("Form", "# Order\n\nName: ______________________\n\nTown: ______________________\n\n☐ Send it by post\n\nSignature: ______________________\n");
    d.run(Cmd::DetectFields);
    d.ready();
    if d.app().dialog.is_some() {
        d.key("Enter");
        d.ready();
    }
    let form = d.tab().form();
    assert!(form.fields.len() >= 3, "{}", d.state());
    d.run(Cmd::Tool(Tool::Select));
    // Click into the first field and type.
    let (page, r) = (form.fields[0].widgets[0].page, form.fields[0].widgets[0].rect);
    let p = d.tab().view().seen.iter().find(|p| p.id == page).expect("in sight").out_rect(r).center();
    d.click(p);
    d.text("Amal");
    d.key("Tab");
    d.text("Al Ain");
    d.key("Tab");
    d.ready();
    let v: Vec<String> = d.tab().form().fields.iter().map(|f| f.value.join(" ")).collect();
    assert!(v.contains(&"Amal".to_string()) && v.contains(&"Al Ain".to_string()), "{v:?} {}", d.state());
}

/// Two documents next to each other scroll as one; Alt moves one alone, and a click says which of
/// them the tools are for.
#[test]
fn two_documents_side_by_side() {
    let mut d = open();
    d.write("Second", &guide());
    d.run(Cmd::SideBySide);
    d.ready();
    assert!(d.app().s.pair_on, "{}", d.state());
    let area = |d: &mut Drive, i: usize| d.app().tabs[i].views[0].area;
    let (a, b) = (area(&mut d, 0), area(&mut d, 1));
    assert!(a.max.x < b.min.x && a.width() > 300. && b.width() > 300., "{a:?} {b:?}");
    let at = |d: &mut Drive, i: usize| d.app().tabs[i].views[0].place().unwrap().at;
    let start = (at(&mut d, 0), at(&mut d, 1));
    d.wheel(a.center(), vec2(0., -900.), Modifiers::NONE);
    let (x, y) = (at(&mut d, 0), at(&mut d, 1));
    assert!(x > start.0 + 0.5 && (x - y).abs() < 0.01, "{start:?} {x} {y}");
    d.wheel(b.center(), vec2(0., -300.), Modifiers::NONE);
    let (x2, y2) = (at(&mut d, 0), at(&mut d, 1));
    assert!(x2 > x + 0.1 && (x2 - y2).abs() < 0.01, "{x} {y} {x2} {y2}");
    // One alone, and from then on both with that distance.
    d.wheel(b.center(), vec2(0., 400.), Modifiers::ALT);
    let (x3, y3) = (at(&mut d, 0), at(&mut d, 1));
    assert!((x3 - x2).abs() < 0.01 && y3 < y2 - 0.2, "{x3} {y3}");
    d.wheel(a.center(), vec2(0., -200.), Modifiers::NONE);
    let (x4, y4) = (at(&mut d, 0), at(&mut d, 1));
    assert!(x4 > x3 + 0.05 && ((x4 - y4) - (x3 - y3)).abs() < 0.01, "{x4} {y4}");
    // The same size in both.
    assert_eq!(d.app().now, 1);
    d.click(a.center());
    let now = d.app().now;
    assert_eq!(now, 0, "{}", d.state());
    d.run(Cmd::ZoomTo(75));
    d.steps(6);
    assert_eq!(d.app().tabs[1].views[0].zoom, Zoom::At(0.75));
    // Another document in front hides both for as long as it is there.
    d.write("Third", "# Third\n");
    assert!(!d.app().s.pair_on);
    d.run(Cmd::Tab(1));
    assert!(d.app().s.pair_on);
    d.run(Cmd::SideBySide);
    d.steps(2);
    assert!(!d.app().s.pair_on && d.app().tabs.len() == 3);
}

/// Pages are dragged out of one file into another: over its tab, or straight across.
#[test]
fn pages_go_from_one_file_to_another() {
    let mut d = Drive::test();
    d.write("One", "# Apples\n");
    d.write("Two", "# Pears\n\n---\n");
    let n = d.tab().doc.page_count();
    d.run(Cmd::Tab(0));
    d.run(Cmd::Panel(Panel::Pages));
    d.ready();
    let from = d.control("Page 1").expect("a small picture of the page").center();
    let tab = d.control("Two.pdf").expect("the other document").center();
    let area = d.tab().view().area;
    // Resting on the tab brings the other document to the front.
    d.drag(&[from, tab, tab, tab, tab, area.center() + vec2(0., area.height() * 0.45)]);
    d.ready();
    let got = (d.app().now, d.tab().doc.page_count());
    assert_eq!(got, (1, n + 1), "{}", d.state());
    let all: String = (0..=n).map(|i| d.words(i)).collect();
    assert!(all.contains("Apples") && all.contains("Pears"), "{all}");
    d.key("cmd+z");
    assert_eq!(d.tab().doc.page_count(), n);
    // Straight across, with both in sight.
    d.run(Cmd::Tab(0));
    d.run(Cmd::SideBySide);
    d.ready();
    let to = d.app().tabs[1].views[0].area;
    let from = d.control("Page 1").expect("a small picture of the page").center();
    d.drag(&[from, to.center_top() + vec2(0., 30.)]);
    d.ready();
    let got = (d.app().now, d.tab().doc.page_count());
    assert_eq!(got, (1, n + 1), "{}", d.state());
    let first = d.words(0);
    assert!(first.contains("Apples"), "{first}");
    assert_eq!(d.app().tabs[0].doc.page_count(), 1);
}

#[test]
fn fields_are_lined_up() {
    use kurbo::Rect;
    let mut d = Drive::test();
    d.write("Form", "# Order\n");
    let t = d.tab();
    let page = t.page_id(0);
    let places = [Rect::new(100., 600., 200., 620.), Rect::new(130., 500., 260., 530.), Rect::new(90., 300., 150., 318.)];
    let ids = t.change("Fields", page, |x| {
        places.iter().enumerate().map(|(i, r)| x.add_field(page, *r, papermoth_core::forms::FieldKind::Text, &format!("f{i}"), &Default::default())).collect::<Vec<_>>()
    });
    d.run(Cmd::Tool(Tool::EditForm));
    d.tab().sel = Sel::Fields { page, ids: ids.clone() };
    let now = |d: &mut Drive| ids.iter().map(|i| d.tab().note(page, *i).unwrap().rect).collect::<Vec<_>>();
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    d.run(Cmd::LineLeft);
    assert!(now(&mut d).iter().all(|r| near(r.x0, 90.)), "{:?}", now(&mut d));
    d.run(Cmd::SameWidth);
    assert!(now(&mut d).iter().all(|r| near(r.width(), 60.)), "{:?}", now(&mut d));
    d.run(Cmd::SameHeight);
    // What stands at the top stays at the top.
    assert!(now(&mut d).iter().zip(places).all(|(r, p)| near(r.height(), 18.) && near(r.y1, p.y1)), "{:?}", now(&mut d));
    d.run(Cmd::SpreadDown);
    let v = now(&mut d);
    assert!(near(v[0].y0 - v[1].y1, v[1].y0 - v[2].y1), "{v:?}");
    for _ in 0..4 {
        d.key("cmd+z");
    }
    assert_eq!(now(&mut d), places, "{}", d.state());
}

/// The properties of every kind of field, card by card.
#[test]
fn every_kind_of_field_has_its_properties() {
    use papermoth_core::forms::FieldKind::*;
    let mut d = Drive::test();
    d.write("Form", "# Order\n");
    let page = d.tab().page_id(0);
    d.run(Cmd::Tool(Tool::EditForm));
    let mut faults = vec![];
    for (i, kind) in [Text, Check, Radio, Button, Combo, List, Sign].into_iter().enumerate() {
        let r = kurbo::Rect::new(100., 600. - 40. * i as f64, 220., 620. - 40. * i as f64);
        let id = d.tab().change("Field", page, |x| x.add_field(page, r, kind, &format!("f{i}"), &Default::default()));
        d.tab().sel = Sel::Fields { page, ids: vec![id] };
        d.run(Cmd::FieldProperties);
        d.steps(4);
        look_at(&mut d, &mut faults);
        d.key("Escape");
        assert!(d.app().dialog.is_none(), "{}", d.state());
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The full screen shows one page at a time, a click goes on, and afterwards all is as it was.
#[test]
fn full_screen_and_back() {
    let mut d = open();
    d.run(Cmd::FitWidth);
    d.ready();
    d.run(Cmd::FullScreen);
    d.ready();
    let v = d.tab().view();
    assert_eq!((v.mode, v.zoom, v.seen.len()), (Mode::Single, Zoom::Page, 1));
    d.click(pos2(500., 300.));
    d.ready();
    assert_eq!(d.tab().page(), 1, "{}", d.state());
    // The small bar shows while the mouse moves.
    assert!(d.press("Next Page"), "{}", d.state());
    d.ready();
    assert_eq!(d.tab().page(), 2, "{}", d.state());
    d.key("Escape");
    d.ready();
    assert!(!d.app().s.full_screen);
    let v = d.tab().view();
    assert_eq!((v.mode, v.zoom, v.page), (Mode::Continuous, Zoom::Width, 2));
    d.run(Cmd::ReadMode);
    d.steps(4);
    d.click(pos2(500., 300.));
    assert!(d.press("Show Menus and Tools"));
    assert!(!d.app().s.reading_mode);
}

/// Arrows and Page keys move the page, or what is chosen, or how many words are chosen.
#[test]
fn keys_move_the_page_or_what_is_chosen() {
    let mut d = open();
    d.run(Cmd::FitWidth);
    d.ready();
    let place = |d: &mut Drive| {
        d.steps(20);
        let v = d.tab().view();
        (v.pos.0.round(), v.pos.1.round())
    };
    let high = d.tab().view().area.height() as f64;
    let start = place(&mut d);
    for (k, by) in [("Down", 48.), ("Up", -48.), ("PageDown", high * 0.9), ("Space", high * 0.9), ("shift+Space", -high * 0.9), ("PageUp", -high * 0.9)] {
        let was = place(&mut d);
        d.key(k);
        let now = place(&mut d);
        assert!((now.1 - was.1 - by).abs() <= 1.5, "{k}: {was:?} {now:?} {}", d.state());
    }
    assert_eq!(place(&mut d), start);
    // The space bar held down lends the hand and does not go on.
    let mid = d.tab().view().area.center();
    d.hold("Space", |d| d.drag(&[mid, mid - vec2(0., 100.), mid - vec2(0., 200.)]));
    let now = place(&mut d);
    assert!(now.1 > start.1 + 150. && now.1 < start.1 + high * 0.8, "{start:?} {now:?}");
    // On a page wider than the window the arrow goes sideways first, and turns the page at the edge.
    d.run(Cmd::FirstPage);
    d.run(Cmd::ZoomTo(200));
    d.ready();
    let was = place(&mut d);
    d.key("Left");
    d.key("Right");
    assert_eq!(d.tab().page(), 0);
    for _ in 0..60 {
        d.key("Right");
        if d.tab().page() > 0 {
            break;
        }
    }
    assert_eq!(d.tab().page(), 1, "{was:?} {}", d.state());

    // A comment that is chosen is moved instead.
    d.run(Cmd::FirstPage);
    d.run(Cmd::FitWidth);
    d.ready();
    let area = d.tab().view().area;
    let at = |x: f32, y: f32| area.min + vec2(area.width() * x, area.height() * y);
    d.run(Cmd::Tool(Tool::Rect));
    d.drag(&[at(0.4, 0.4), at(0.5, 0.5), at(0.6, 0.45)]);
    d.steps(4);
    let spot = |d: &mut Drive| {
        let page = d.tab().page_id(0);
        let r = d.tab().notes(page).last().expect("a comment").rect;
        (r.x0, r.y0, r.x1, r.y1)
    };
    let (was, still) = (spot(&mut d), place(&mut d));
    for k in ["Right", "Right", "shift+Down"] {
        d.key(k);
    }
    let now = spot(&mut d);
    assert!((now.0 - was.0 - 2.).abs() < 0.01 && (now.1 - was.1 + 10.).abs() < 0.01, "{was:?} {now:?}");
    assert_eq!(place(&mut d), still);
    d.key("Escape");

    // Chosen words grow and shrink.
    d.run(Cmd::Tool(Tool::Select));
    d.choose("firm ground");
    let copied = |d: &mut Drive| {
        d.run(Cmd::Copy);
        d.app().s.clip_words.clone()
    };
    assert_eq!(copied(&mut d), "firm ground");
    let whole = if cfg!(target_os = "macos") { "alt+shift+" } else { "cmd+shift+" };
    d.key(&format!("{whole}Left"));
    assert_eq!(copied(&mut d).trim_end(), "firm");
    d.key("shift+Left");
    d.key("shift+Left");
    let less = copied(&mut d);
    assert!(less == "fir" || less == "fi", "{less}");
    d.key("shift+End");
    let line = copied(&mut d);
    assert!(line.starts_with("firm ground") && line.len() > 14, "{line}");
    d.key("shift+Down");
    assert!(copied(&mut d).len() > line.len() + 10, "{}", copied(&mut d));
}
