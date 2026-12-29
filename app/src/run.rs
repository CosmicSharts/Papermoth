//! What every command does.

use crate::act::{Aim, Sel};
use crate::app::{App, Clip, Shared};
use crate::command::{Cmd, M, Panel, Tool};
use crate::dialogs::{Choose, GoTo, Say};
use crate::kit;
use crate::platform::{self, Ask, Picked};
use crate::prefs::BARS;
use crate::stamps::Which;
use crate::tab::{Seek, Tab, Touch};
use crate::view::{Mode, STEPS, Zoom};
use egui::{Ui, Vec2};
use kurbo::Point;
use papermoth_core::Id;
use papermoth_core::annots::{Annot, Kind};
use papermoth_core::outline::Target;
use std::path::Path;

/// Something from the clipboard of the system.
pub enum Pasted {
    Text(String),
    Picture(usize, usize, Vec<u8>),
}

/// Do everything that was asked for during a frame.
pub fn run(app: &mut App) {
    if let Some(i) = app.s.close_tab.take() {
        app.close(i);
    }
    if let Some(keep) = app.s.close_others.take() {
        for i in (0..app.tabs.len()).rev() {
            if i != keep && !app.tabs[i].is_dirty() {
                app.close(i);
            }
        }
        if app.tabs.len() > 1 {
            app.say("Files with unsaved changes stay open.", false);
        }
    }
    if let Some((from, to)) = app.s.move_tab.take()
        && from < app.tabs.len()
        && to < app.tabs.len()
    {
        let t = app.tabs.remove(from);
        app.tabs.insert(to, t);
        if app.now == from {
            app.now = to;
        } else if from < app.now && to >= app.now {
            app.now -= 1;
        } else if from > app.now && to <= app.now {
            app.now += 1;
        }
    }
    if let Some((to, from, pages, at)) = app.s.dropped.take()
        && let Some(i) = app.tabs.iter().position(|t| t.id == to)
        && let Some(f) = app.tabs.iter().find(|t| t.id == from)
    {
        let a = crate::state::allowed(&app.tabs[i]);
        if a.assemble || a.change {
            let c = crate::panels::take_pages(f, &pages);
            app.go_tab(i);
            app.s.paste_at = Some(at);
            paste_own(app, c);
        } else {
            app.say("This file does not allow adding pages.", true);
        }
    }
    if let Some(i) = app.s.show_beside.take() {
        beside(app, Some(i));
    }
    if let Some(p) = app.s.go_page.take() {
        go_page(app, &p);
    }
    if let Some(z) = app.s.set_zoom.take()
        && let Some((t, s)) = app.both()
    {
        let now = s.ctx.input(|i| i.time);
        t.view().set_zoom(Zoom::At(z.clamp(0.02, 64.)), now);
    }
    if let Some(t) = app.s.follow.take() {
        follow(app, t);
    }
    if let Some(by) = app.s.next_field.take()
        && let Some((t, _)) = app.both()
        && let Some(id) = t.last_field
    {
        crate::act::next_field(t, id, by);
    }
    if std::mem::take(&mut app.s.find_again) {
        find_first(app);
    } else {
        seek(app);
    }
    asked(app);
    let v = std::mem::take(&mut app.s.cmds);
    for c in v {
        if c == Cmd::Quit && app.dialog.is_some() {
            app.shut_dialogs();
            if app.dialog.is_some() {
                app.say("Close the window in front first, then quit.", false);
            }
        }
        // The dialog of one command must not be covered by the next.
        if app.dialog.is_some() && !matches!(c, Cmd::Tab(_)) {
            continue;
        }
        if crate::state::can(app.tabs.get(app.now), &app.s, c) {
            command(app, c);
        }
    }
}

/// Things that the pointer started and that need the whole program.
fn asked(app: &mut App) {
    if let Some((page, at)) = app.s.ask_attach.take() {
        let a = Ask::new("Attach", &[]).within(&app.s.prefs.last_folder.clone());
        platform::ask_open(app, a, false, move |app, v| {
            let f = &v[0];
            let Ok(b) = f.read() else { return app.say("That file could not be read.", true) };
            let Some((t, s)) = app.both() else { return };
            let mut a = crate::act::made_by(Tool::AttachFile, s);
            a.rect = kurbo::Rect::new(at.x - 8., at.y - 10., at.x + 8., at.y + 10.);
            a.contents = f.name.clone();
            let id = t.change("Attach File", page, |d| {
                let spec = d.file_spec(&f.name, &b, "");
                let id = d.add_annot(page, &a);
                d.edit(id, |x| {
                    x.set("FS", spec);
                });
                id
            });
            t.sel = Sel::Notes { page, ids: vec![id] };
            s.tool_used();
        });
    }
    if let Some((page, id)) = app.s.open_file.take()
        && let Some(t) = app.tab()
    {
        let o = t.doc.get(id);
        let spec = o.as_dict().map(|d| t.doc.dict_of(d, "FS")).unwrap_or_default();
        let _ = page;
        if let Some(a) = t.doc.attachment(&spec, vec![])
            && let Some(b) = t.doc.data(a.data)
        {
            crate::panels::open_inside(app, &a.name, b);
        } else {
            app.say("The file is not inside this document.", true);
        }
    }
    if let Some((page, id)) = app.s.new_link.take() {
        crate::links::ask(app, page, id);
    }
    if let Some((page, r, at)) = app.s.ask_image.take() {
        crate::content_edit::ask_image(app, page, r, at);
    }
    if let Some((page, item, replace)) = app.s.things.take() {
        crate::content_edit::with_file(app, page, item, replace);
    }
    if let Some((page, r)) = app.s.sign_place.take() {
        crate::signing::placed(app, page, r);
    }
    if let Some((name, id)) = app.s.sign_field.take() {
        crate::signing::field_clicked(app, &name, id);
    }
}

fn now(s: &Shared) -> f64 {
    s.ctx.input(|i| i.time)
}

pub fn go_page(app: &mut App, p: &str) {
    let Some(t) = app.tab() else { return };
    let n = t.doc.page_count();
    // A name such as `iv` goes before a plain number.
    let named = t.labels().and_then(|l| l.iter().position(|x| x.eq_ignore_ascii_case(p.trim())));
    let i = named.or_else(|| p.trim().parse::<usize>().ok().filter(|k| (1..=n).contains(k)).map(|k| k - 1));
    match i {
        Some(i) => t.view().go_page(i, true),
        None => app.say(&format!("There is no page “{p}”. The last one is {n}."), true),
    }
}

pub fn command(app: &mut App, c: Cmd) {
    use Cmd::*;
    let time = now(&app.s);
    let i = app.now;
    match c {
        // ---- Files
        Open => app.ask_open(),
        Recent(k) => {
            if let Some(r) = app.s.prefs.recent.get(k as usize) {
                let p = r.path.clone();
                app.open_path(&p);
            }
        }
        ClearRecent => app.s.prefs.recent.retain(|r| r.pin),
        NewBlank => {
            let (w, h) = if app.s.prefs.unit == crate::prefs::Unit::Inch { (612., 792.) } else { (595.28, 841.89) };
            let mut d = papermoth_core::Doc::blank();
            d.insert_blank(0, w, h);
            app.add_tab(d, "Blank.pdf", None, "");
        }
        NewFromFiles => crate::create::from_files(app),
        NewFromClipboard => crate::create::from_clipboard(app),
        Scan => crate::scan::ask(app),
        Combine => crate::combine::ask(app),
        Close => app.close(i),
        Save => app.save(i, None, |_, _| {}),
        SaveAs => app.save_as(i, None, true, |_, _| {}),
        SaveCopy => app.save_as(i, None, false, |_, _| {}),
        Revert => app.revert(),
        Shrink => crate::optimize::ask(app, true),
        Optimize => crate::optimize::ask(app, false),
        ExportWord | ExportExcel | ExportText | ExportHtml | ExportMarkdown | ExportImages | ExtractImages => crate::export::ask(app, c),
        Email => email(app),
        Properties => crate::props::ask(app),
        Print => crate::print::ask(app),
        Quit => app.quit(),
        ShowInFolder => {
            if let Some(p) = app.tab().and_then(|t| t.path.clone()) {
                platform::show_in_folder(&p);
            }
        }
        // ---- Editing
        Undo | Redo => {
            app.finish_work();
            let Some((t, s)) = app.both() else { return };
            let r = if c == Undo { t.step_back() } else { t.step_on() };
            if let Some(n) = r {
                s.say(&format!("{} {n}", if c == Undo { "Undid:" } else { "Did again:" }), false);
            }
        }
        Cut => {
            if copy(app) {
                command(app, Delete);
            }
        }
        Copy => {
            copy(app);
        }
        CopyLines => copy_words(app, false),
        CopyTable => copy_table(app),
        Paste => paste(app),
        Delete => delete(app),
        SelectAll => select_all(app),
        Deselect => {
            if let Some(t) = app.tab() {
                t.sel = Sel::None;
                t.picked.clear();
            }
        }
        Find => {
            let bar = app.s.look.flat && !app.s.reading_mode && !app.s.full_screen || app.s.prefs.show_bars && app.s.prefs.bars.contains(&crate::command::Bar::Find) && !app.s.reading_mode && !app.s.full_screen;
            let words = app.both().map(|(t, s)| crate::act::chosen_words(t, s, true)).unwrap_or_default();
            let Some(t) = app.tab() else { return };
            let words = words.trim();
            if !words.is_empty() && words.chars().count() < 80 && !words.contains('\n') {
                t.find.words = words.into();
            }
            t.find.open = true;
            t.find.focus = bar;
            t.find.panel_focus = !bar;
            t.index = true;
            if !bar {
                t.panel = Some(crate::command::Panel::Search);
                app.s.reading_mode = false;
            }
        }
        FindNext => find_step(app, true),
        FindPrevious => find_step(app, false),
        SearchAll => {
            let Some(t) = app.tab() else { return };
            t.panel = Some(crate::command::Panel::Search);
            app.s.prefs.show_side = true;
            let Some(t) = app.tab() else { return };
            t.find.panel_focus = true;
            t.index = true;
        }
        ReplaceWords => crate::replace::ask(app),
        EditPage => {
            let on = !app.s.edit_all;
            app.s.edit_all = on;
            // Also when it was chosen by its key or in a menu.
            if on {
                app.s.group = Some(crate::modern::Group::Edit);
            } else if app.s.group == Some(crate::modern::Group::Edit) {
                app.s.group = None;
            }
            let t = app.s.plain_tool();
            tool(app, t);
            app.s.edit_all = on;
        }
        Preferences => crate::settings::ask(app),
        // ---- Moving about
        FirstPage | PreviousPage | NextPage | LastPage => {
            let Some(t) = app.tab() else { return };
            let n = t.doc.page_count();
            match c {
                FirstPage => t.view().go_page(0, true),
                LastPage => t.view().go_page(n - 1, true),
                PreviousPage => t.view().step(-1),
                _ => t.view().step(1),
            }
        }
        GoToPage => app.show_dialog(GoTo::new()),
        PreviousView => app.tabs[i].view().go_back(),
        NextView => app.tabs[i].view().go_ahead(),
        ZoomIn | ZoomOut => {
            let v = app.tabs[i].view();
            let z = v.percent();
            let next = if c == ZoomIn { STEPS.iter().find(|s| **s > z * 1.005) } else { STEPS.iter().rev().find(|s| **s < z * 0.995) };
            if let Some(n) = next {
                let k = n * v.base;
                let at = v.area.center();
                v.zoom_by(k, at, time);
            }
        }
        ActualSize => app.tabs[i].view().set_zoom(Zoom::At(1.), time),
        ZoomTo(z) => app.tabs[i].view().set_zoom(Zoom::At(z as f64 / 100.), time),
        FitPage => app.tabs[i].view().set_zoom(Zoom::Page, time),
        FitWidth => app.tabs[i].view().set_zoom(Zoom::Width, time),
        FitVisible => app.tabs[i].view().set_zoom(Zoom::Visible, time),
        SinglePage | Continuous | TwoUp | TwoUpContinuous => {
            let m = match c {
                SinglePage => Mode::Single,
                Continuous => Mode::Continuous,
                TwoUp => Mode::Two,
                _ => Mode::TwoContinuous,
            };
            app.tabs[i].view().set_mode(m);
            app.s.prefs.mode = m;
        }
        CoverPage => {
            let on = match app.tab() {
                Some(t) => {
                    let v = t.view();
                    v.cover ^= true;
                    let m = v.mode;
                    v.set_mode(m);
                    v.cover
                }
                None => !app.s.prefs.cover,
            };
            app.s.prefs.cover = on;
        }
        RotateViewLeft | RotateViewRight => {
            let v = app.tabs[i].view();
            let page = v.page;
            v.turn = (v.turn + if c == RotateViewRight { 1 } else { 3 }) % 4;
            v.go_page(page, false);
        }
        SplitView => {
            let t = &mut app.tabs[i];
            if t.views.len() > 1 {
                let keep = t.focus.min(1);
                t.views.swap(0, keep);
                t.views.truncate(1);
                t.focus = 0;
            } else {
                let v = t.views[0].copy();
                t.views.push(v);
                t.focus = 1;
            }
        }
        SideBySide => beside(app, None),
        ScrollTogether => app.s.together ^= true,
        ReadMode => {
            app.s.reading_mode ^= true;
            app.s.edit_all = false;
            app.s.tool = app.s.plain_tool();
        }
        FullScreen => {
            app.s.full_screen ^= true;
            app.s.edit_all = false;
            let on = app.s.full_screen;
            app.s.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
            app.s.tool = app.s.plain_tool();
            // One page at a time, and afterwards as it was.
            for t in &mut app.tabs {
                let to = if on { Some((Mode::Single, Zoom::Page)) } else { t.in_window.take() };
                let v = t.view();
                let was = (v.mode, v.zoom);
                if let Some((m, z)) = to {
                    v.set_mode(m);
                    v.set_zoom(z, time);
                }
                if on {
                    t.in_window = Some(was);
                    t.sel = Sel::None;
                }
            }
        }
        DarkPages => app.s.prefs.dark_pages ^= true,
        DarkWindow if app.s.prefs.modern => app.s.prefs.modern_light ^= true,
        DarkWindow => app.s.prefs.dark_window ^= true,
        ClassicLook | ModernLook => {
            app.finish_work();
            app.s.prefs.modern = c == ModernLook;
            app.s.group = app.s.edit_all.then_some(crate::modern::Group::Edit);
            app.s.place = Default::default();
        }
        ShowGrid => app.s.grid ^= true,
        ShowRulers => app.s.rulers ^= true,
        MenuBar => {
            app.s.prefs.show_menu ^= true;
            if !app.s.prefs.show_menu && !app.native_menu {
                let k = crate::command::show_key(&app.s.prefs.key(MenuBar));
                app.say(&format!("Press {k} to bring the menu bar back."), false);
            }
        }
        Toolbars => app.s.prefs.show_bars ^= true,
        SidePanels => app.s.prefs.show_side ^= true,
        LockToolbars => app.s.prefs.lock_bars ^= true,
        ResetToolbars => {
            let p = &mut app.s.prefs;
            (p.bars, p.off, p.lock_bars, p.show_bars, p.show_menu, p.show_side) = (BARS.to_vec(), vec![], false, true, true, true);
        }
        CustomizeToolbars => crate::settings::toolbars(app),
        Bar(b) => {
            let v = &mut app.s.prefs.bars;
            match v.iter().position(|x| *x == b) {
                Some(i) => {
                    v.remove(i);
                }
                None => {
                    v.push(b);
                    app.s.prefs.show_bars = true;
                }
            }
        }
        Panel(p) => {
            let t = &mut app.tabs[i];
            t.panel = if t.panel == Some(p) { None } else { Some(p) };
            app.s.prefs.show_side = true;
            if p == crate::command::Panel::Search {
                t.find.panel_focus = t.panel == Some(p);
            }
        }
        ReadAloud | ReadToEnd | ReadFromHere | StopReading => crate::speak::command(app, c),
        // ---- The document
        HeaderFooter | Background | Watermark | Bates | RemoveMarks => crate::marks::ask(app, c),
        InsertPages | InsertBlank | InsertClipboard | ExtractPages | ReplacePages | DeletePages | DuplicatePages | SplitDocument | CropPages
        | RotatePages | RotateLeft | RotateRight | NumberPages => crate::pages::command(app, c),
        Ocr | Straighten => crate::ocr::ask(app, c),
        AttachToFile => {
            let a = Ask::new("Attach a File", &[]).within(&app.s.prefs.last_folder.clone());
            platform::ask_open(app, a, true, |app, v| {
                let files: Vec<(String, Vec<u8>)> = v.iter().filter_map(|f| f.read().ok().map(|b| (f.name.clone(), b))).collect();
                let Some(t) = app.tab() else { return };
                t.change("Attach File", Touch::None, |d| files.iter().for_each(|(n, b)| d.attach(n, b, "")));
                t.panel = Some(crate::command::Panel::Attachments);
            });
        }
        Examine => crate::examine::ask(app),
        Versions => crate::versions::ask(app),
        Compare => crate::compare::ask(app),
        Flatten => crate::pages::flatten(app),
        // ---- Comments
        CommentsList => {
            let t = &mut app.tabs[i];
            t.list ^= true;
        }
        HideComments => {
            let t = &mut app.tabs[i];
            t.hide_notes ^= true;
            t.touch(&Touch::All);
            if t.hide_notes {
                t.sel = Sel::None;
                t.popup = None;
                app.say("Comments are hidden.", false);
            }
        }
        NextComment => next_comment(app),
        ExportComments | ImportComments | SummarizeComments => crate::comments::command(app, c),
        AddStamp => crate::stamps::make(app),
        Stamp(k) => {
            app.s.stamp = Which::Ready(k as usize);
            app.s.tool = self::Tool::Stamp;
        }
        MyStamp(k) => {
            app.s.stamp = Which::Mine(k as usize);
            app.s.tool = self::Tool::Stamp;
        }
        MySign(k) => {
            app.s.stamp = Which::Sign(k as usize);
            app.s.tool = self::Tool::Stamp;
        }
        // ---- Forms
        LineLeft | LineCenter | LineRight | LineTop | LineMiddle | LineBottom | SameWidth | SameHeight | SpreadAcross | SpreadDown => {
            if let Some(t) = app.tab() {
                crate::act::line_up(t, c);
            }
        }
        DetectFields | ClearForm | ImportForm | ExportForm | FlattenForm | FieldProperties => crate::fields::command(app, c),
        HighlightFields => app.s.prefs.shade_fields ^= true,
        // ---- Signing and safety
        SignDocument | CertifyDocument | MySignature | MyIds | ValidateAll => crate::signing::command(app, c),
        Password | RemovePassword => crate::secure::command(app, c),
        MarkText | MarkPages | ApplyRedactions => crate::redact::command(app, c),
        // ---- Advanced
        Batch => crate::batch::ask(app),
        MakeLinks | RemoveLinks => crate::links::command(app, c),
        AccessCheck => crate::examine::access(app),
        NewWindow => new_window(app),
        AddBookmark => crate::panels::add_bookmark(app),
        // ---- Help
        Palette => crate::settings::palette(app),
        Shortcuts => crate::settings::shortcuts(app),
        HelpPage => crate::settings::help(app),
        About => crate::settings::about(app),
        LockTool => app.s.lock ^= true,
        Escape => escape(app),
        Tab(k) => app.go_tab(k as usize),
        Tool(t) => tool(app, t),
    }
}

pub fn tool(app: &mut App, t: Tool) {
    app.finish_work();
    // Words that are chosen already are marked at once.
    if matches!(t, Tool::Highlight | Tool::Underline | Tool::Strike | Tool::Squiggly | Tool::Replace | Tool::Redact)
        && let Some((tab, s)) = app.both()
        && matches!(tab.sel, Sel::Words { .. })
    {
        crate::act::mark_words(tab, s, t);
        return;
    }
    let same = app.s.tool == t;
    if !same {
        app.s.lock = false;
    }
    app.s.edit_all &= t.edits_page();
    app.s.tool = t;
    if let Some(tab) = app.tab() {
        tab.act = Default::default();
        if t.is_comment() && tab.hide_notes {
            tab.hide_notes = false;
            tab.touch(&Touch::All);
        }
        let keep = match &tab.sel {
            Sel::Words { .. } => matches!(t, Tool::Select | Tool::Hand),
            Sel::Box { tool, .. } => *tool == t,
            Sel::None => true,
            _ => matches!(t, Tool::Select | Tool::Hand),
        };
        if !keep {
            tab.sel = Sel::None;
        }
    }
}

/// Step back one thing at a time: the drawing, the choice, the tool, the full screen.
fn escape(app: &mut App) {
    let s = &mut app.s;
    if let Some(t) = app.tabs.get_mut(app.now) {
        if t.act.editing() {
            crate::act::finish(t, s);
            return;
        }
        if !t.act.is_idle() {
            t.act = Default::default();
            return;
        }
        if t.popup.is_some() {
            crate::popup::store(t, s);
            t.popup = None;
            return;
        }
        if t.sel != Sel::None {
            t.sel = Sel::None;
            return;
        }
        if s.tool != Tool::Select && s.tool != Tool::Hand {
            // From adding something back to editing, and then out of it.
            s.edit_all &= !matches!(s.tool, Tool::EditText | Tool::EditObject);
            s.tool = s.plain_tool();
            s.lock = false;
            return;
        }
        if t.reading.is_some() {
            crate::speak::stop(app);
            return;
        }
        if t.find.open {
            t.find.open = false;
            return;
        }
        if t.picked.len() > 1 {
            t.picked.clear();
            return;
        }
    }
    if s.full_screen {
        s.cmds.push(Cmd::FullScreen);
    } else {
        s.reading_mode = false;
    }
}

// ---- Copy and paste ----------------------------------------------------------------------

fn copy_words(app: &mut App, flow: bool) {
    let Some((t, s)) = app.both() else { return };
    if !crate::state::allowed(t).copy {
        return s.say("This file does not allow copying its words.", true);
    }
    let w = crate::act::chosen_words(t, s, flow);
    if w.is_empty() {
        return;
    }
    s.copied(w);
}

/// Copy whatever is chosen. True when there was something.
fn copy(app: &mut App) -> bool {
    let Some((t, s)) = app.both() else { return false };
    match t.sel.clone() {
        Sel::Words { .. } => {
            copy_words(app, true);
            // Words of a page are not cut out.
            false
        }
        Sel::Notes { page, ids } | Sel::Fields { page, ids } => {
            let w: Vec<String> = ids.iter().filter_map(|i| t.note(page, *i)).map(|a| a.contents).filter(|c| !c.is_empty()).collect();
            let w = if w.is_empty() { format!("{} from {}", if ids.len() == 1 { "Comment" } else { "Comments" }, t.name) } else { w.join("\n\n") };
            s.clip = Some(Clip::Notes { doc: t.doc.clone(), page, ids, times: 0 });
            s.copied(w);
            true
        }
        Sel::Items { .. } => crate::content_edit::copy(t, s),
        Sel::Box { page, rect, .. } => {
            crate::act::copy_part(t, s, page, rect);
            false
        }
        Sel::None if !t.picked.is_empty() => {
            let v: Vec<usize> = t.picked.iter().copied().collect();
            s.clip = Some(crate::panels::take_pages(t, &v));
            s.copied(format!("{} from {}", if v.len() == 1 { "Page".to_string() } else { format!("{} pages", v.len()) }, t.name));
            s.say(&if v.len() == 1 { "Copied the page.".to_string() } else { format!("Copied {} pages.", v.len()) }, false);
            true
        }
        _ => false,
    }
}

/// Enough of a picture on the clipboard to know it again, and how large it is in points.
pub struct Shot {
    w: usize,
    h: usize,
    some: Vec<u8>,
    size: (f64, f64),
}
impl Shot {
    /// A few hundred of its dots. Other programs may change colors by a hair on the way.
    fn dots(w: usize, h: usize, px: &[u8]) -> Vec<u8> {
        let n = w * h;
        let one = |i: usize| px.get(i * 4..i * 4 + 4).map_or(0, |c| ((c[0] as u32 + c[1] as u32 + c[2] as u32) * c[3] as u32 / 765) as u8);
        (0..400).map(|k| one(k * n / 400 + (k * 7919) % (n / 400 + 1))).collect()
    }
    fn is(&self, w: usize, h: usize, px: &[u8]) -> bool {
        self.w == w && self.h == h && self.some.iter().zip(Self::dots(w, h, px)).filter(|(a, b)| a.abs_diff(*b) > 24).count() < 12
    }
}

impl Shared {
    /// Put a picture on the clipboard that is this large on the page, and remember it.
    pub fn copied_picture(&mut self, w: usize, h: usize, px: Vec<u8>, size: (f64, f64)) {
        self.clip_shot = Some(Shot { w, h, some: Shot::dots(w, h, &px), size });
        self.clip_words.clear();
        platform::copy_picture(w, h, px);
    }
    /// Put words on the clipboard, and remember them to know our own things again.
    pub fn copied(&mut self, w: String) {
        self.clip_words = w.clone();
        self.clip_shot = None;
        self.ctx.copy_text(w);
    }
}

/// The chosen words as columns: gaps that go through all lines part them.
fn copy_table(app: &mut App) {
    let Some((t, s)) = app.both() else { return };
    let Some((a, b)) = t.sel.words() else { return };
    let mut rows: Vec<Vec<(f64, f64, String)>> = vec![];
    for i in a.0..=b.0 {
        let id = t.page_id(i);
        let text = t.text_now(&mut s.service, id).0;
        let Some(r) = t.sel.on_page(i, text.len()) else { continue };
        let mut lines: Vec<(f64, f64, Vec<(f64, f64, String)>)> = vec![];
        for l in &text.lines {
            let mut cells: Vec<(f64, f64, String)> = vec![];
            for k in l.chars.clone().filter(|k| r.contains(k)) {
                let c = &text.chars[k];
                if c.ch == '\n' {
                    continue;
                }
                let (x0, x1) = (l.at(c.a, 0.).x, l.at(c.b, 0.).x);
                match cells.last_mut() {
                    Some(q) if x0 - q.1 < l.size as f64 * 0.9 => {
                        q.1 = q.1.max(x1);
                        q.2.push(c.ch);
                    }
                    _ if c.ch == ' ' => {}
                    _ => cells.push((x0, x1, c.ch.to_string())),
                }
            }
            if cells.is_empty() {
                continue;
            }
            // Pieces of one row may be separate lines of text.
            let y = l.at(0., 0.).y;
            match lines.iter_mut().find(|m| (m.0 - y).abs() < l.size as f64 * 0.45) {
                Some(m) => m.2.extend(cells),
                None => lines.push((y, l.size as f64, cells)),
            }
        }
        lines.sort_by(|a, b| b.0.total_cmp(&a.0));
        for mut l in lines {
            l.2.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows.push(l.2);
        }
    }
    // Columns are where the cells of all rows overlap.
    let mut cols: Vec<(f64, f64)> = vec![];
    let mut all: Vec<(f64, f64)> = rows.iter().flatten().map(|c| (c.0, c.1)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    for c in all {
        match cols.last_mut() {
            Some(l) if c.0 < l.1 - 0.5 => l.1 = l.1.max(c.1),
            _ => cols.push(c),
        }
    }
    let mut out = String::new();
    for r in &rows {
        let mut line = vec![String::new(); cols.len()];
        for c in r {
            let k = cols.iter().position(|q| c.0 < q.1 && c.1 > q.0).unwrap_or(0);
            let w = c.2.trim();
            if !line[k].is_empty() && !w.is_empty() {
                line[k].push(' ');
            }
            line[k] += w;
        }
        out += line.join("\t").trim_end();
        out.push('\n');
    }
    if !out.trim().is_empty() {
        s.say(&format!("Copied {} rows with {} columns. Paste them into a spreadsheet.", rows.len(), cols.len()), false);
        s.copied(out);
    }
}

fn paste(app: &mut App) {
    let p = app.s.pasted.take().or_else(|| {
        platform::clipboard_text().map(Pasted::Text).or_else(|| platform::clipboard_picture().map(|p| Pasted::Picture(p.0, p.1, p.2)))
    });
    let own = match &p {
        Some(Pasted::Text(t)) => t.trim() == app.s.clip_words.trim(),
        // Our own picture comes back larger than it is, as it was made sharp for others.
        Some(Pasted::Picture(w, h, px)) => app.s.clip_shot.as_ref().is_some_and(|c| c.is(*w, *h, px)),
        None => true,
    } || app.s.paste_at.is_some();
    if let Some(c) = app.s.clip.clone().filter(|_| own) {
        return paste_own(app, c);
    }
    if app.s.paste_at.take().is_some() {
        return;
    }
    if app.tabs.is_empty() {
        return crate::create::from_clipboard(app);
    }
    let Some((t, s)) = app.both() else { return };
    let a = crate::state::allowed(t);
    if !(a.comment || a.change) {
        return s.say("This file does not allow adding anything.", true);
    }
    let (page, at) = pointed(t, s);
    match p {
        Some(Pasted::Text(w)) => {
            let mut a = crate::act::made_by(Tool::Typewriter, s);
            a.contents = w;
            a.page = page;
            let turn = (t.doc.rotation(page) as f64).rem_euclid(360.);
            a.turn = turn;
            let l = papermoth_core::fonts::Laid::new(&a.contents, &a.look.font(), a.look.size, 420., a.look.align, 1.2);
            let k = kurbo::Affine::translate(at.to_vec2()) * kurbo::Affine::rotate(turn.to_radians());
            a.rect = k.transform_rect_bbox(kurbo::Rect::new(0., -l.height() - 4., l.widest().min(420.) + 6., 0.));
            let id = t.change("Paste Text", page, |d| d.add_annot(page, &a));
            t.sel = Sel::Notes { page, ids: vec![id] };
        }
        Some(Pasted::Picture(w, h, px)) => {
            let Ok(pic) = papermoth_core::create::from_pixels(w as u32, h as u32, &px) else { return };
            let known = s.clip_shot.as_ref().filter(|c| c.is(w, h, &px)).map(|c| c.size).or_else(platform::clipboard_points);
            let (pw, ph) = known.unwrap_or_else(|| pic.page_size(pic.page_ids()[0]));
            // While the page itself is edited, it becomes a part of the page.
            if s.edit_all && a.change {
                return crate::content_edit::paste_picture(app, page, at, (pw, ph), w as u32, h as u32, px);
            }
            // As large as it is; smaller only when the page is.
            let crop = t.doc.crop_box(page);
            let k = (crop.width() / pw).min(crop.height() / ph).min(1.);
            let r = kurbo::Rect::from_center_size(at, (pw * k, ph * k));
            crate::stamps::place_picture(t, s, page, r, &pic, "Picture");
        }
        None => {}
    }
}

/// The page and place under the pointer, or the middle of the page in front.
fn pointed(t: &mut Tab, s: &Shared) -> (Id, Point) {
    let p = s.ctx.input(|i| i.pointer.latest_pos());
    let v = t.view();
    if let Some(p) = p
        && v.area.contains(p)
        && let Some(a) = v.page_under(p)
    {
        return (a.id, a.back(p));
    }
    let c = v.area.center();
    if let Some(a) = v.page_near(c) {
        let r = a.rect.intersect(v.area);
        return (a.id, a.back(r.center()));
    }
    let id = t.page_id(t.page());
    (id, t.doc.crop_box(id).center())
}

fn paste_own(app: &mut App, c: Clip) {
    let to = app.s.paste_at.take();
    match c {
        Clip::Pages { doc, pages } => {
            if app.tabs.is_empty() {
                let d = doc.extract(&pages);
                app.add_tab(d, "Pages.pdf", None, "");
                if let Some(t) = app.tab() {
                    t.mark_new();
                }
                return;
            }
            let Some(t) = app.tab() else { return };
            let at = to.unwrap_or_else(|| t.picked.last().copied().unwrap_or(t.page()) + 1).min(t.doc.page_count());
            let n = pages.len();
            t.change("Paste Pages", Touch::Order, |d| d.import_pages(&doc, &pages, at));
            t.picked = (at..at + n).collect();
            t.pick_from = at;
            t.thumb_goto = Some(at);
        }
        Clip::Notes { doc, page: from, ids, times } => {
            let Some((t, s)) = app.both() else { return };
            let page = t.page_id(t.page());
            let same = t.doc.page_ids().contains(&from) && t.doc.exists(ids[0]);
            // Each paste onto the same page lands a little further.
            let n = times + 1;
            let by = if page == from { kurbo::Vec2::new(12. * n as f64, -12. * n as f64) } else { kurbo::Vec2::ZERO };
            if let Some(Clip::Notes { times, .. }) = &mut s.clip {
                *times = n;
            }
            let _ = same;
            let new: Vec<Id> = t.change("Paste", page, |d| {
                ids.iter()
                    .map(|i| {
                        let id = d.import_annot(&doc, *i, page);
                        d.shift_annot(page, id, by);
                        id
                    })
                    .collect()
            });
            let field = t.note(page, new[0]).is_some_and(|a| a.kind == Kind::Widget);
            t.sel = if field { Sel::Fields { page, ids: new } } else { Sel::Notes { page, ids: new } };
        }
        Clip::Items(x) => crate::content_edit::paste(app, x),
    }
}

fn delete(app: &mut App) {
    let Some((t, s)) = app.both() else { return };
    match t.sel.clone() {
        Sel::Notes { page, ids } => {
            let ids: Vec<Id> = ids.into_iter().filter(|i| t.note(page, *i).is_some_and(|a| !a.locked)).collect();
            if ids.is_empty() {
                return s.say("This comment is locked.", true);
            }
            // What answers it or belongs to it goes too.
            let notes = t.notes(page);
            let mut all = ids.clone();
            loop {
                let more: Vec<Id> = notes.iter().filter(|a| a.reply_to.is_some_and(|r| all.contains(&r)) && !all.contains(&a.id)).map(|a| a.id).collect();
                if more.is_empty() {
                    break;
                }
                all.extend(more);
            }
            t.change("Delete", page, |d| d.delete_annots(page, &all));
            t.sel = Sel::None;
            t.popup = None;
        }
        Sel::Fields { page, ids } => {
            t.change("Delete Fields", page, |d| ids.iter().for_each(|i| d.drop_widget(*i)));
            t.sel = Sel::None;
        }
        Sel::Items { .. } => crate::content_edit::delete(t, s),
        _ if !t.picked.is_empty() => crate::pages::command(app, Cmd::Delete),
        _ => {}
    }
}

fn select_all(app: &mut App) {
    let Some((t, s)) = app.both() else { return };
    if t.panel == Some(crate::command::Panel::Pages) && !t.picked.is_empty() {
        t.picked = (0..t.doc.page_count()).collect();
        return;
    }
    match s.tool {
        Tool::EditForm => {
            let page = t.page_id(t.page());
            let ids: Vec<Id> = t.notes(page).iter().filter(|a| a.kind == Kind::Widget).map(|a| a.id).collect();
            if !ids.is_empty() {
                t.sel = Sel::Fields { page, ids };
            }
        }
        Tool::EditObject | Tool::EditText => crate::content_edit::select_all(t, s),
        _ => {
            let last = t.doc.page_count() - 1;
            let id = t.page_id(last);
            let n = t.text_now(&mut s.service, id).0.len();
            t.sel = Sel::Words { a: (0, 0), b: (last, n) };
        }
    }
}

// ---- Finding -----------------------------------------------------------------------------

/// Hits on a page, looking the words up at once if need be.
fn hits(t: &mut Tab, s: &mut Shared, page: usize) -> usize {
    let id = t.page_id(page);
    let rev = t.rev(id);
    if let Some((r, f)) = t.folded.get(&id)
        && *r == rev
    {
        let q = t.find.query();
        return f.count(&q);
    }
    let x = t.text_now(&mut s.service, id).0;
    t.find.on_page(id, rev, &x).len()
}

/// Show the first hit from this page on, while the words are being typed.
fn find_first(app: &mut App) {
    let Some(t) = app.tab() else { return };
    t.find.at = None;
    t.find.missed = false;
    t.find.seek = None;
    if t.find.words.trim().is_empty() {
        return;
    }
    let from = t.page();
    search_on(app, from, 0, true);
}

fn find_step(app: &mut App, on: bool) {
    let Some((t, _)) = app.both() else { return };
    if t.find.words.trim().is_empty() {
        t.find.open = true;
        t.find.focus = true;
        return;
    }
    t.find.open = true;
    t.index = true;
    match t.find.at.clone() {
        None => {
            let p = t.page();
            search_on(app, p, 0, on);
        }
        Some((page, _)) => {
            let nth = app.s.find_nth;
            if on {
                search_on(app, page, nth + 1, true);
            } else if nth > 0 {
                go_hit(app, page, nth - 1);
            } else {
                let n = app.tabs[app.now].doc.page_count();
                search_on(app, (page + n - 1) % n, usize::MAX, false);
            }
        }
    }
}

/// Look page after page, starting with the nth hit of the first one.
fn search_on(app: &mut App, from: usize, nth: usize, on: bool) {
    let Some((t, _)) = app.both() else { return };
    t.index = true;
    t.find.missed = false;
    let here = t.page();
    t.find.seek = Some(Seek { from, done: 0, nth, on, here });
    seek(app);
}

/// Go on looking for a hit. The nearest pages are read at once; those further away come in from the background, so
/// that a long document never holds up the window.
fn seek(app: &mut App) {
    let Some((t, s)) = app.both() else { return };
    let Some(mut k) = t.find.seek.take() else { return };
    if t.page() != k.here || !t.find.open && t.panel != Some(Panel::Search) {
        return;
    }
    let n = t.doc.page_count();
    let (start, first) = (web_time::Instant::now(), k.done == 0);
    while k.done <= n {
        let p = if k.on { (k.from + k.done) % n } else { (k.from + n - k.done % n) % n };
        let id = t.page_id(p);
        let read = t.has_text(id).is_some() || t.folded.get(&id).is_some_and(|f| f.0 == t.rev(id));
        let ms = start.elapsed().as_millis();
        if ms > 20 || !read && (!first || ms > 8) {
            t.find.seek = Some(k);
            s.ctx.request_repaint();
            return;
        }
        let h = hits(t, s, p);
        if h > 0 && (k.nth < h || !k.on) {
            let i = if k.on { k.nth } else { k.nth.min(h - 1) };
            if k.on && p < k.from && k.done > 0 {
                s.say("Went on from the beginning.", false);
            } else if !k.on && p > k.from && k.done > 0 {
                s.say("Went on from the end.", false);
            }
            return go_hit(app, p, i);
        }
        k.nth = if k.on { 0 } else { usize::MAX };
        k.done += 1;
    }
    t.find.missed = true;
    t.find.at = None;
}

pub fn go_hit(app: &mut App, page: usize, nth: usize) {
    let Some((t, s)) = app.both() else { return };
    let id = t.page_id(page);
    let x = t.text_now(&mut s.service, id).0;
    let rev = t.rev(id);
    let v = t.find.on_page(id, rev, &x);
    let Some(r) = v.get(nth.min(v.len().wrapping_sub(1))).cloned() else {
        t.view().go_page(page, true);
        return;
    };
    s.find_nth = nth.min(v.len() - 1);
    t.find.open = true;
    t.find.missed = false;
    t.find.at = Some((page, r.clone()));
    let q = x.quads(r);
    if let Some(b) = q.iter().flatten().fold(None::<kurbo::Rect>, |b, p| Some(b.map_or(kurbo::Rect::from_points(*p, *p), |b| b.union_pt(*p)))) {
        let m = t.doc.page_matrix(id);
        t.view().reveal(page, m.transform_rect_bbox(b));
    }
}

// ---- Links and the rest ------------------------------------------------------------------

pub fn follow(app: &mut App, target: Target) {
    let Some(t) = app.tab() else { return };
    match target {
        Target::Page(d) => {
            let Some(i) = t.places().get(&d.page).copied() else { return app.say("That page is not in this document.", true) };
            let doc = t.doc.clone();
            t.view().show_dest(&doc, i, &d);
        }
        Target::Web(u) => web(app, &u),
        Target::Named(n) => {
            let c = match n.as_str() {
                "NextPage" => Cmd::NextPage,
                "PrevPage" => Cmd::PreviousPage,
                "FirstPage" => Cmd::FirstPage,
                "LastPage" => Cmd::LastPage,
                "GoBack" => Cmd::PreviousView,
                "GoForward" => Cmd::NextView,
                "Print" => Cmd::Print,
                "Find" => Cmd::Find,
                "SaveAs" => Cmd::SaveAs,
                "FullScreen" => Cmd::FullScreen,
                "FitPage" => Cmd::FitPage,
                "FitWidth" => Cmd::FitWidth,
                "GoToPage" => Cmd::GoToPage,
                _ => return app.say(&format!("Papermoth does not know the action “{n}”."), true),
            };
            app.s.cmds.push(c);
        }
        Target::File(f, page) => {
            let here = t.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_default();
            let f = f.replace('\\', "/");
            if f.starts_with("//") {
                // Only asking for such a file would already tell that computer who is asking.
                return app.say(&format!("This link leads to another computer: {f}. Papermoth does not go there from inside a document."), true);
            }
            let p = here.join(&f);
            if p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                open_at(app, &p, move |app| {
                    if let (Some(t), Some(i)) = (app.tab(), page) {
                        let i = i.min(t.doc.page_count() - 1);
                        t.view().go_page(i, false);
                    }
                });
            } else if p.is_file() {
                platform::show_in_folder(&p);
            } else {
                app.say(&format!("“{f}” was not found beside this document."), true);
            }
        }
        Target::Reset(d) => {
            let names: Vec<String> = t.doc.key(&d, "Fields").as_arr().unwrap_or(&[]).iter().filter_map(|o| t.doc.res(o).text()).collect();
            let but = t.doc.int(&d, "Flags").unwrap_or(0) & 1 != 0;
            crate::fields::reset(t, &names, but);
        }
        Target::Hide(d) => {
            let names: Vec<String> = match &*t.doc.key(&d, "T") {
                papermoth_core::Obj::Arr(a) => a.iter().filter_map(|o| t.doc.res(o).text()).collect(),
                o => o.text().into_iter().collect(),
            };
            let hide = t.doc.key(&d, "H").as_bool().unwrap_or(true);
            let form = t.form();
            let v: Vec<Id> = form.fields.iter().filter(|f| names.contains(&f.name)).flat_map(|f| f.widgets.iter().map(|w| w.id)).collect();
            t.change("Show or Hide", Touch::All, |doc| {
                for i in v {
                    let f = doc.get(i).as_dict().and_then(|x| doc.int(x, "F")).unwrap_or(0);
                    doc.edit(i, |x| {
                        x.set("F", if hide { f | 2 } else { f & !2 });
                    });
                }
            });
        }
        Target::Layers(d) => {
            let mut how = "Toggle".to_string();
            for o in t.doc.key(&d, "State").as_arr().unwrap_or(&[]).to_vec() {
                match (o.as_name(), o.as_ref_id()) {
                    (Some(n), _) => how = n.text().to_string(),
                    (_, Some(id)) => {
                        let on = match how.as_str() {
                            "ON" => true,
                            "OFF" => false,
                            _ => t.off.contains(&id),
                        };
                        t.set_layer(id, on);
                    }
                    _ => {}
                }
            }
        }
        Target::Submit(d) => {
            let to = t.doc.text(&t.doc.dict_of(&d, "F"), "F").or_else(|| t.doc.text(&d, "F")).unwrap_or_default();
            app.show_dialog(Say::new(
                "This Button Sends the Form",
                &format!("It would send what you typed to:\n\n{to}\n\nPapermoth never sends anything by itself. Save the filled-in form and send it yourself, or use the website of the sender."),
            ));
        }
        Target::Script(_) => app.say("This button runs a program inside the file. Papermoth does not run those.", true),
    }
}

/// Open a web address in the browser of the computer. Nothing but web and mail addresses.
pub fn web(app: &mut App, u: &str) {
    let l = u.to_lowercase();
    let u = if l.starts_with("www.") { format!("https://{u}") } else { u.to_string() };
    let l = u.to_lowercase();
    if l.starts_with("http://") || l.starts_with("https://") || l.starts_with("mailto:") || l.starts_with("tel:") {
        app.s.ctx.open_url(egui::OpenUrl::new_tab(&u));
    } else {
        app.say(&format!("Papermoth does not open addresses like “{u}”."), true);
    }
}

/// Open a file (or go to it) and then do something in it.
pub fn open_at(app: &mut App, p: &Path, then: impl FnOnce(&mut App) + Send + 'static) {
    if let Some(i) = app.tabs.iter().position(|t| t.path.as_deref() == Some(p)) {
        app.go_tab(i);
        return then(app);
    }
    let f = Picked::file(p.to_path_buf());
    let send = app.s.service.sender();
    platform::spawn(move || {
        let r = crate::files::read(&f, "");
        send(Box::new(move |app: &mut App| {
            let ok = matches!(r, crate::files::Opened::Doc(..) | crate::files::Opened::Made(_));
            app.opened(f, r);
            if ok {
                then(app);
            }
        }));
    });
}

fn email(app: &mut App) {
    let Some(t) = app.tab() else { return };
    let dirty = t.is_dirty() || t.path.is_none();
    let go = |app: &mut App| {
        if let Some(p) = app.tab().and_then(|t| t.path.clone()) {
            platform::email(app, &p);
        }
    };
    if dirty {
        app.show_dialog(Choose::new("Attach to Email", "Save the document first, so that the newest state is sent.", &["Save and Go On", "Cancel"], move |app, k| {
            if k == 0 {
                app.save(app.now, None, move |app, ok| {
                    if ok {
                        go(app)
                    }
                });
            }
        }));
    } else {
        go(app);
    }
}

fn next_comment(app: &mut App) {
    let Some(t) = app.tab() else { return };
    let ids = t.doc.page_ids();
    let n = ids.len();
    let (from, after) = match &t.sel {
        Sel::Notes { page, ids: v } => (ids.iter().position(|p| p == page).unwrap_or(0), v.last().copied()),
        _ => (t.page(), None),
    };
    for k in 0..=n {
        let p = (from + k) % n;
        let mut v: Vec<Annot> = t.notes(ids[p]).iter().filter(|a| a.kind.is_comment() && a.reply_to.is_none() && a.state.is_none()).cloned().collect();
        v.sort_by(|a, b| b.rect.y1.total_cmp(&a.rect.y1).then(a.rect.x0.total_cmp(&b.rect.x0)));
        let start = if k == 0 { after.and_then(|a| v.iter().position(|x| x.id == a)).map_or(0, |i| i + 1) } else { 0 };
        if let Some(a) = v.get(start) {
            let id = a.id;
            crate::panels::go_note(t, p, id, true);
            return;
        }
    }
    app.say("There are no comments in this document.", false);
}

/// Show another document next to the one in front, or go back to one.
fn beside(app: &mut App, with: Option<usize>) {
    app.s.tied = None;
    if with.is_none() && app.s.pair_on {
        app.s.pair = None;
        return;
    }
    let (now, n) = (app.now, app.tabs.len());
    let last = app.s.before.and_then(|b| app.tabs.iter().position(|t| t.id == b));
    let next = if now + 1 < n { Some(now + 1) } else { now.checked_sub(1) };
    let Some(o) = [with, last, next].into_iter().flatten().find(|i| *i != now && *i < n) else { return };
    app.s.pair = Some((app.tabs[now.min(o)].id, app.tabs[now.max(o)].id));
    app.s.reading_mode = false;
}

fn new_window(app: &mut App) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = app.tab().and_then(|t| t.path.clone());
        if platform::pretend::instead(|| "opened another window".into()) {
            return;
        }
        if let Ok(me) = std::env::current_exe() {
            let mut c = std::process::Command::new(me);
            c.arg("--new-window");
            if let Some(p) = path {
                c.arg(p);
            }
            if c.spawn().is_err() {
                app.say("Another window could not be opened.", true);
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    app.say("Open this page in another tab of the browser.", false);
}

// ---- The menu under the right mouse button -----------------------------------------------

pub fn menu_here(ui: &mut Ui, tab: &mut Tab, s: &mut Shared) {
    use Cmd::*;
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let c = |v: &[Option<Cmd>]| -> Vec<M> { v.iter().map(|c| c.map_or(M::Sep, M::C)).collect() };
    let t = |x| Some(Tool(x));
    match s.aim.clone() {
        Some(Aim::Words(_)) => {
            let mut v = c(&[
                Some(Copy), Some(CopyLines), Some(CopyTable), None, Some(EditPage), None, t(self::Tool::Highlight), t(self::Tool::Underline), t(self::Tool::Strike),
                t(self::Tool::Replace), None, Some(Find), Some(ReplaceWords), Some(AddBookmark), t(self::Tool::Redact), None, Some(ReadAloud), Some(ReadFromHere),
            ]);
            v.push(M::C(Deselect));
            kit::menu(ui, s, Some(tab), &v);
        }
        Some(Aim::Note(page, id)) => {
            let Some(a) = tab.note(page, id) else { return };
            let line = |ui: &mut Ui, s: &Shared, icon: &str, t: &str, on: bool, ok: bool| {
                let r = kit::menu_line(ui, s, &kit::Line { icon, title: t, key: "", on, enabled: ok, sub: false }).clicked();
                if r {
                    ui.close();
                }
                r
            };
            if a.kind == Kind::Link {
                if line(ui, s, "link", "Follow Link", false, true) {
                    s.follow = a.target.clone();
                }
                if line(ui, s, "", "Copy Address", false, matches!(a.target, Some(Target::Web(_))))
                    && let Some(Target::Web(u)) = &a.target
                {
                    s.copied(u.clone());
                }
                if line(ui, s, "", "Where It Leads…", false, crate::state::allowed(tab).change) {
                    s.new_link = Some((page, id));
                }
            } else if a.kind.is_comment() {
                if line(ui, s, "note", "Open Note", false, true) {
                    tab.open_popup(page, id, true);
                }
                if line(ui, s, "", "Reply", false, true) {
                    tab.open_popup(page, id, false);
                    if let Some(p) = &mut tab.popup {
                        p.reply = Some(String::new());
                    }
                }
                let r = kit::menu_line(ui, s, &kit::Line { icon: "", title: "Set Status", key: "", on: false, enabled: true, sub: true });
                egui::containers::menu::SubMenu::new().show(ui, &r, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for (n, v) in crate::popup::STATES {
                        if line(ui, s, "", n, false, true) {
                            crate::popup::set_state(tab, s, page, id, v);
                        }
                    }
                });
            }
            if a.kind == Kind::File && line(ui, s, "clip", "Open File", false, true) {
                s.open_file = Some((page, id));
            }
            kit::menu_sep(ui, s);
            kit::menu(ui, s, Some(tab), &c(&[Some(Cut), Some(Copy), Some(Delete)]));
            if crate::state::can(Some(tab), s, LineLeft) {
                kit::menu(ui, s, Some(tab), &[crate::command::line_up()]);
            }
            kit::menu_sep(ui, s);
            if line(ui, s, "", "Bring to Front", false, true) {
                tab.change("Bring to Front", page, |d| d.restack_annot(page, id, true));
            }
            if line(ui, s, "", "Send to Back", false, true) {
                tab.change("Send to Back", page, |d| d.restack_annot(page, id, false));
            }
            if line(ui, s, "lock", "Locked", a.locked, true) {
                let mut b = a.clone();
                b.locked ^= true;
                let f = if b.locked { b.flags | 128 } else { b.flags & !128 };
                tab.change(if b.locked { "Lock" } else { "Unlock" }, page, |d| {
                    d.edit(id, |x| {
                        x.set("F", f as i64);
                    });
                });
            }
        }
        Some(Aim::Field(..)) => {
            let mut v = c(&[Some(FieldProperties), Some(Cut), Some(Copy), Some(Delete), None, t(self::Tool::EditForm), Some(HighlightFields), Some(ClearForm)]);
            if crate::state::can(Some(tab), s, LineLeft) {
                v.insert(1, crate::command::line_up());
            }
            kit::menu(ui, s, Some(tab), &v);
        }
        _ => {
            let mut v = c(&[Some(EditPage), None, t(self::Tool::Select), t(self::Tool::Hand), t(self::Tool::Zoom), None, Some(PreviousView), Some(NextView), None]);
            if tab.sel != Sel::None {
                v = c(&[Some(Copy), Some(Deselect), None]);
            }
            v.extend(c(&[Some(FitWidth), Some(FitPage), Some(ActualSize), None, t(self::Tool::Note), Some(Paste), Some(AddBookmark), None]));
            v.push(M::Sub("This Page", c(&[Some(RotateLeft), Some(RotateRight), Some(InsertBlank), Some(DuplicatePages), Some(DeletePages), Some(ExtractPages), None, Some(ReadAloud)])));
            v.extend(c(&[Some(ReadFromHere), None, Some(SelectAll), Some(Print), Some(Properties)]));
            kit::menu(ui, s, Some(tab), &v);
        }
    }
}

/// Panels that the native menu switches.
pub fn panel_of(p: Panel) -> Cmd {
    Cmd::Panel(p)
}
