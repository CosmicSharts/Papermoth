//! Which commands can be used now, and which are switched on.

use crate::act::Sel;
use crate::app::Shared;
use crate::command::{Cmd, Panel, Tool};
use crate::tab::Tab;
use crate::view::{Mode, Zoom};

/// What a password-protected file allows.
pub fn allowed(tab: &Tab) -> papermoth_core::crypt::Allowed {
    let all = papermoth_core::crypt::Allowed { print: true, change: true, copy: true, comment: true, fill: true, assemble: true };
    if tab.doc.crypt().is_none_or(|c| c.owner) {
        return all;
    }
    let e = tab.doc.key(tab.doc.trailer(), "Encrypt");
    e.as_dict().and_then(|d| tab.doc.int(d, "P")).map_or(all, papermoth_core::crypt::Allowed::from_bits)
}

pub fn can(tab: Option<&Tab>, s: &Shared, c: Cmd) -> bool {
    use Cmd::*;
    match c {
        Open | NewBlank | NewFromFiles | Scan | Combine | Preferences | Quit | ClearRecent | MenuBar | Toolbars | SidePanels | LockToolbars
        | ResetToolbars | CustomizeToolbars | Batch | Palette | Shortcuts | HelpPage | About | MyIds | Compare | DarkWindow | ClassicLook | ModernLook | DarkPages
        | SearchAll | Escape | NewWindow | FullScreen | Bar(_) | Recent(_) | Tab(_) | Bates | Cut | Copy | Paste | SelectAll | LockTool | AddStamp => {
            match c {
                SelectAll => tab.is_some() || s.typing,
                // Words of a page can be copied, but not taken out this way.
                Cut => s.typing || tab.is_some_and(|t| matches!(t.sel, Sel::Notes { .. } | Sel::Fields { .. } | Sel::Items { .. }) || !t.picked.is_empty()),
                Copy => s.typing || tab.is_some_and(|t| t.sel != Sel::None || !t.picked.is_empty()),
                _ => true,
            }
        }
        NewFromClipboard => !cfg!(target_arch = "wasm32"),
        _ => {
            let Some(t) = tab else { return false };
            let a = allowed(t);
            match c {
                Undo => !t.undo.is_empty() || s.typing,
                Redo => !t.redo.is_empty() || s.typing,
                Save => t.is_dirty() || t.path.is_none(),
                Revert => (t.is_dirty() || t.outside) && t.path.is_some(),
                ShowInFolder => t.path.is_some(),
                Email => true,
                Delete => match &t.sel {
                    Sel::Notes { .. } => a.comment || a.change,
                    Sel::Fields { .. } | Sel::Items { .. } => a.change,
                    _ => !t.picked.is_empty() && a.assemble,
                },
                Deselect => t.sel != Sel::None || !t.picked.is_empty(),
                CopyLines | CopyTable => matches!(t.sel, Sel::Words { .. }) && a.copy,
                ExportWord | ExportExcel | ExportText | ExportHtml | ExportMarkdown | ExtractImages => a.copy,
                FindNext | FindPrevious => !t.find.words.is_empty(),
                PreviousView => !t.views[t.focus].back.is_empty(),
                NextView => !t.views[t.focus].ahead.is_empty(),
                FirstPage | PreviousPage => t.page() > 0,
                LastPage | NextPage => t.page() + 1 < t.doc.page_count(),
                Print => a.print,
                InsertPages | InsertBlank | InsertClipboard | ReplacePages | RotatePages | RotateLeft | RotateRight | DuplicatePages => a.assemble || a.change,
                DeletePages => (a.assemble || a.change) && t.doc.page_count() > 1,
                HeaderFooter | Background | Watermark | RemoveMarks | CropPages | NumberPages | Ocr | Straighten | AttachToFile | Flatten | DetectFields
                | FieldProperties | ApplyRedactions | MarkText | MarkPages | MakeLinks | RemoveLinks | AddBookmark | Optimize | ReplaceWords | EditPage => a.change,
                ClearForm | ImportForm => (a.fill || a.change) && t.doc.has_form(),
                ExportForm | HighlightFields => t.doc.has_form(),
                FlattenForm => a.change && t.doc.has_form(),
                MySignature | MySign(_) => a.comment || a.change,
                RemovePassword => t.doc.crypt().is_some(),
                Password => a.change,
                ImportComments => a.comment || a.change,
                Tool(x) => match x {
                    crate::command::Tool::Select | crate::command::Tool::Hand | crate::command::Tool::Zoom => true,
                    crate::command::Tool::Snapshot => a.copy,
                    x if x.is_comment() => a.comment || a.change,
                    _ => a.change,
                },
                StopReading => t.reading.is_some(),
                SideBySide => s.tab_names.len() > 1,
                ScrollTogether => s.pair_on,
                LineLeft | LineCenter | LineRight | LineTop | LineMiddle | LineBottom => (a.change || a.comment) && many(t) > 1,
                SpreadAcross | SpreadDown => (a.change || a.comment) && many(t) > 2,
                SameWidth | SameHeight => a.change && matches!(t.sel, Sel::Fields { .. }) && many(t) > 1,
                Stamp(_) | MyStamp(_) => a.comment || a.change,
                _ => true,
            }
        }
    }
}

/// How many fields or comments are chosen.
fn many(t: &Tab) -> usize {
    match &t.sel {
        Sel::Fields { ids, .. } | Sel::Notes { ids, .. } => ids.len(),
        _ => 0,
    }
}

pub fn is_on(tab: Option<&Tab>, s: &Shared, c: Cmd) -> bool {
    use Cmd::*;
    match c {
        Tool(t) => s.tool == t,
        LockTool => s.lock,
        EditPage => s.edit_all,
        Bar(b) => s.prefs.bars.contains(&b),
        MenuBar => s.prefs.show_menu,
        Toolbars => s.prefs.show_bars,
        SidePanels => s.prefs.show_side,
        LockToolbars => s.prefs.lock_bars,
        DarkPages => s.prefs.dark_pages,
        DarkWindow => s.prefs.dark(),
        ClassicLook => !s.prefs.modern,
        ModernLook => s.prefs.modern,
        FullScreen => s.full_screen,
        ReadMode => s.reading_mode,
        HighlightFields => s.prefs.shade_fields,
        ShowGrid => s.grid,
        ShowRulers => s.rulers,
        SideBySide => s.pair_on,
        ScrollTogether => s.pair_on && s.together,
        CoverPage => tab.map_or(s.prefs.cover, |t| t.views[t.focus].cover),
        Tab(i) => i as usize == s.tab_now,
        _ => {
            let Some(t) = tab else { return false };
            let v = &t.views[t.focus.min(t.views.len() - 1)];
            match c {
                Panel(crate::command::Panel::Comments) | CommentsList => t.list,
                Panel(p) => t.panel == Some(p),
                SinglePage => v.mode == Mode::Single,
                Continuous => v.mode == Mode::Continuous,
                TwoUp => v.mode == Mode::Two,
                TwoUpContinuous => v.mode == Mode::TwoContinuous,
                FitPage => v.zoom == Zoom::Page,
                FitWidth => v.zoom == Zoom::Width,
                FitVisible => v.zoom == Zoom::Visible,
                ActualSize => matches!(v.zoom, Zoom::At(z) if (z - 1.).abs() < 0.001),
                ZoomTo(z) => matches!(v.zoom, Zoom::At(x) if (x * 100. - z as f64).abs() < 0.01),
                SplitView => t.views.len() > 1,
                HideComments => t.hide_notes,
                ReadAloud | ReadToEnd => t.reading.is_some(),
                _ => false,
            }
        }
    }
}

impl Tool {
    pub fn is_comment(self) -> bool {
        use Tool::*;
        matches!(
            self,
            Note | Highlight | Underline | Strike | Squiggly | Replace | Insert | TextBox | Typewriter | Callout | Line | Arrow | Rect | Oval | Polygon
                | Cloud | PolyLine | Pencil | Eraser | Stamp | AttachFile | Tick | Cross | Dot | Distance | Perimeter | Area
        )
    }
}

/// Whether a panel has something to show, for a small mark on its button.
pub fn has(tab: &Tab, p: Panel) -> bool {
    match p {
        Panel::Bookmarks | Panel::Attachments | Panel::Fields => {
            let (d, c) = (&tab.doc, tab.doc.catalog());
            let Some(c) = c.as_dict() else { return false };
            match p {
                Panel::Bookmarks => d.key(c, "Outlines").as_dict().is_some_and(|o| o.has("First")),
                Panel::Fields => d.key(c, "AcroForm").as_dict().is_some_and(|f| d.key(f, "Fields").as_arr().is_some_and(|v| !v.is_empty())),
                _ => d.key(c, "Names").as_dict().is_some_and(|n| {
                    d.key(n, "EmbeddedFiles").as_dict().is_some_and(|f| f.has("Kids") || d.key(f, "Names").as_arr().is_some_and(|v| !v.is_empty()))
                }),
            }
        }
        Panel::Layers => !tab.layer_list.1.is_empty(),
        Panel::Signatures => !tab.signs.list.is_empty(),
        Panel::History => !tab.undo.is_empty() || !tab.redo.is_empty(),
        _ => false,
    }
}
