//! Everything the program can do: names, icons, keys and hints in one place.

use papermoth_core::forms::FieldKind;
use serde::{Deserialize, Serialize};

/// What the pointer does on a page.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub enum Tool {
    Select, Hand, Zoom, Snapshot,
    Note, Highlight, Underline, Strike, Squiggly, Replace, Insert,
    TextBox, Typewriter, Callout, Line, Arrow, Rect, Oval, Polygon, Cloud, PolyLine, Pencil, Eraser,
    Stamp, AttachFile, Tick, Cross, Dot, Distance, Perimeter, Area,
    Link, Crop, Redact, EditText, EditObject, AddText, AddImage,
    TextField, CheckBox, Radio, Combo, List, Button, SignField, EditForm,
    PlaceSign,
}

impl Tool {
    pub fn field(self) -> Option<FieldKind> {
        Some(match self {
            Tool::TextField => FieldKind::Text,
            Tool::CheckBox => FieldKind::Check,
            Tool::Radio => FieldKind::Radio,
            Tool::Combo => FieldKind::Combo,
            Tool::List => FieldKind::List,
            Tool::Button => FieldKind::Button,
            Tool::SignField => FieldKind::Sign,
            _ => return None,
        })
    }
    /// Tools that stay chosen without being locked.
    pub fn stays(self) -> bool {
        use Tool::*;
        matches!(self, Select | Hand | Zoom | EditText | EditObject | EditForm | Crop | Redact | Eraser | Pencil | Tick | Cross | Dot | Typewriter)
    }
    pub fn edits_page(self) -> bool {
        use Tool::*;
        matches!(self, EditText | EditObject | AddText | AddImage)
    }
    pub fn cursor(self) -> egui::CursorIcon {
        use egui::CursorIcon as C;
        match self {
            Tool::Hand => C::Grab,
            Tool::Zoom => C::ZoomIn,
            Tool::Select => C::Default,
            Tool::EditText | Tool::AddText | Tool::Typewriter | Tool::Highlight | Tool::Underline | Tool::Strike | Tool::Squiggly | Tool::Replace | Tool::Insert => C::Text,
            Tool::EditObject | Tool::EditForm => C::Default,
            _ => C::Crosshair,
        }
    }
}

/// Panels at the side and the bottom.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub enum Panel {
    Pages, Bookmarks, Signatures, Attachments, Layers, Comments, Fields, Search, History,
}

impl Panel {
    pub const SIDE: [Panel; 8] = [
        Panel::Pages, Panel::Bookmarks, Panel::Signatures, Panel::Attachments, Panel::Layers, Panel::Fields, Panel::Search, Panel::History,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Panel::Pages => "Pages",
            Panel::Bookmarks => "Bookmarks",
            Panel::Signatures => "Signatures",
            Panel::Attachments => "Attachments",
            Panel::Layers => "Layers",
            Panel::Comments => "Comments",
            Panel::Fields => "Fields",
            Panel::Search => "Search",
            Panel::History => "History",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Panel::Pages => "pages",
            Panel::Bookmarks => "bookmark",
            Panel::Signatures => "sign",
            Panel::Attachments => "clip",
            Panel::Layers => "layers",
            Panel::Comments => "note",
            Panel::Fields => "forms",
            Panel::Search => "search",
            Panel::History => "history",
        }
    }
}

/// Groups of buttons that can be shown, hidden and moved.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub enum Bar {
    File, Navigate, Select, Zoom, Display, Find, Comment, Draw, Edit, Forms, Measure, Pages,
}

impl Bar {
    pub fn title(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Navigate => "Page Navigation",
            Self::Select => "Select",
            Self::Zoom => "Zoom",
            Self::Display => "Page Display",
            Self::Find => "Find",
            Self::Comment => "Comment & Markup",
            Self::Draw => "Drawing",
            Self::Edit => "Advanced Editing",
            Self::Forms => "Forms",
            Self::Measure => "Measuring",
            Self::Pages => "Pages",
        }
    }
}

macro_rules! commands {
    ($($name:ident, $title:literal, $icon:literal, $key:literal, $tip:literal;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
        pub enum Cmd {
            $($name,)*
            Tool(Tool),
            Panel(Panel),
            Bar(Bar),
            /// A percentage.
            ZoomTo(u16),
            Recent(u8),
            Tab(u8),
            Stamp(u8),
            MyStamp(u8),
            MySign(u8),
        }
        impl Cmd {
            pub const PLAIN: &'static [Cmd] = &[$(Cmd::$name,)*];
            /// Title, icon, key and hint.
            pub fn info(self) -> (&'static str, &'static str, &'static str, &'static str) {
                match self {
                    $(Cmd::$name => ($title, $icon, $key, $tip),)*
                    Cmd::Tool(t) => tool_info(t),
                    Cmd::Panel(p) => (p.title(), p.icon(), match p { Panel::Comments => "", _ => "" }, ""),
                    Cmd::Bar(b) => (b.title(), "", "", ""),
                    Cmd::ZoomTo(_) | Cmd::Recent(_) | Cmd::Tab(_) | Cmd::Stamp(_) | Cmd::MyStamp(_) | Cmd::MySign(_) => ("", "", "", ""),
                }
            }
        }
    };
}

commands! {
    // File
    Open, "Open…", "open", "Cmd+O", "Open a PDF or a picture";
    NewBlank, "Blank Page", "blank", "", "Start with an empty page";
    NewFromFiles, "From Files…", "create", "Cmd+Shift+N", "Make a PDF from pictures, text or web pages";
    NewFromClipboard, "From Clipboard", "paste", "", "Make a PDF from what you copied";
    Scan, "Scan…", "scan", "Cmd+Shift+S", "Scan paper into a PDF. No account needed";
    Combine, "Combine Files…", "combine", "", "Join files into one PDF";
    Close, "Close", "x", "Cmd+W", "Close this document";
    Save, "Save", "save", "Cmd+S", "Save to the same file";
    SaveAs, "Save As…", "saveas", "Cmd+Alt+S", "Save under another name";
    SaveCopy, "Save a Copy…", "saveas", "", "Save a copy and stay in this file";
    Shrink, "Reduce File Size…", "shrink", "", "Make the file smaller, and see how it will look first";
    Revert, "Revert", "undo", "", "Go back to the file as it was saved";
    ExportWord, "Word Document…", "word", "", "Save as a Word file";
    ExportExcel, "Excel Workbook…", "excel", "", "Save the tables as a workbook";
    ExportText, "Plain Text…", "text", "", "Save the words only";
    ExportHtml, "Web Page…", "web", "", "Save as a web page";
    ExportMarkdown, "Markdown…", "text", "", "Save as Markdown";
    ExportImages, "Pages as Pictures…", "image", "", "Save every page as a picture";
    ExtractImages, "Pictures in the Document…", "image", "", "Save the pictures used on the pages";
    Email, "Attach to Email…", "email", "", "Send this file by email";
    Properties, "Properties…", "info", "Cmd+D", "Title, size, fonts and safety of this file";
    Print, "Print…", "print", "Cmd+P", "Print this document";
    Quit, "Quit Papermoth", "", "Cmd+Q", "";
    ShowInFolder, "Show in Folder", "open", "", "Show this file where it is kept";
    ClearRecent, "Clear List", "", "", "";
    // Edit
    Undo, "Undo", "undo", "Cmd+Z", "Take back the last change";
    Redo, "Redo", "redo", "Cmd+Shift+Z", "Do it again";
    Cut, "Cut", "cut", "Cmd+X", "";
    Copy, "Copy", "copy", "Cmd+C", "";
    CopyLines, "Copy with Line Breaks", "copy", "", "Copy the words line by line, as they stand on the page";
    CopyTable, "Copy as Table", "excel", "", "Copy the chosen words as a table";
    Paste, "Paste", "paste", "Cmd+V", "";
    Delete, "Delete", "trash", "", "";
    SelectAll, "Select All", "", "Cmd+A", "";
    Deselect, "Deselect All", "", "Cmd+Shift+A", "";
    Find, "Find", "find", "Cmd+F", "Find words in this document";
    FindNext, "Find Next", "down", "Cmd+G", "";
    FindPrevious, "Find Previous", "up", "Cmd+Shift+G", "";
    SearchAll, "Search…", "search", "Cmd+Shift+F", "Search open documents or a whole folder";
    EditPage, "Edit Text & Pictures", "edittext", "Cmd+E", "Click words to change them. Click the frame around them, or a picture, to move it";
    ReplaceWords, "Find and Replace…", "edittext", "Cmd+Shift+H", "Change words everywhere in this document";
    Preferences, "Preferences…", "gear", "Cmd+,", "";
    // View
    FirstPage, "First Page", "first", "Home", "First page";
    PreviousPage, "Previous Page", "prev", "Left", "Previous page";
    NextPage, "Next Page", "next", "Right", "Next page";
    LastPage, "Last Page", "last", "End", "Last page";
    GoToPage, "Page…", "", "Cmd+Shift+P", "";
    PreviousView, "Previous View", "back", "Alt+Left", "Back to where you were";
    NextView, "Next View", "forward", "Alt+Right", "Forward again";
    ZoomIn, "Zoom In", "zoomin", "Cmd+=", "Zoom in";
    ZoomOut, "Zoom Out", "zoomout", "Cmd+-", "Zoom out";
    ActualSize, "Actual Size", "actual", "Cmd+1", "Actual size";
    FitPage, "Fit Page", "fitpage", "Cmd+0", "Fit the whole page in the window";
    FitWidth, "Fit Width", "fitwidth", "Cmd+2", "Fit the width of the page in the window";
    FitVisible, "Fit Visible", "fitvis", "Cmd+3", "Fit what is on the page, without its margins";
    SinglePage, "Single Page", "single", "", "One page at a time";
    Continuous, "Single Page Continuous", "cont", "", "One long column of pages";
    TwoUp, "Two-Up", "two", "", "Two pages side by side";
    TwoUpContinuous, "Two-Up Continuous", "twocont", "", "Two columns of pages";
    CoverPage, "Show Cover Page During Two-Up", "", "", "";
    RotateViewLeft, "Counterclockwise", "rotl", "Cmd+Shift+-", "Turn the view, not the file";
    RotateViewRight, "Clockwise", "rotr", "Cmd+Shift+=", "Turn the view, not the file";
    SplitView, "Split Window", "split", "", "See two places of the document at once";
    ReadMode, "Reading Mode", "read", "Cmd+H", "Hide everything but the page";
    FullScreen, "Full Screen", "full", "Cmd+L", "Show only the pages";
    DarkPages, "Dark Pages", "night", "", "White letters on dark paper, on screen only";
    ClassicLook, "Classic", "", "", "Menus and small toolbars, as Acrobat used to be";
    ModernLook, "Modern", "", "", "One toolbar and a list of tools at the right";
    DarkWindow, "Dark Window", "night", "", "";
    ShowGrid, "Grid", "grid", "Cmd+U", "";
    ShowRulers, "Rulers", "ruler", "Cmd+R", "";
    MenuBar, "Menu Bar", "", "F9", "";
    Toolbars, "Toolbars", "", "F8", "";
    SidePanels, "Navigation Panels", "", "F4", "";
    LockToolbars, "Lock Toolbars", "lock", "", "";
    ResetToolbars, "Reset Toolbars", "", "Alt+F8", "";
    CustomizeToolbars, "Customize Toolbars…", "gear", "", "Choose which buttons are shown";
    ReadAloud, "Read This Page Aloud", "speaker", "Cmd+Shift+V", "Hear the page";
    ReadToEnd, "Read To End of Document", "speaker", "Cmd+Shift+B", "";
    ReadFromHere, "Read From Here", "speaker", "", "Read aloud from this place on";
    StopReading, "Stop Reading", "", "Cmd+Shift+E", "";
    // Document
    HeaderFooter, "Header & Footer…", "header", "", "Add words at the top or bottom of pages";
    Background, "Background…", "background", "", "Add a color or a picture behind the pages";
    Watermark, "Watermark…", "watermark", "", "Add words or a picture across the pages";
    Bates, "Bates Numbering…", "number", "", "Number the pages of many files in one series";
    RemoveMarks, "Remove Headers, Watermarks and Numbers", "", "", "Take off what Papermoth or Acrobat put on";
    InsertPages, "Insert Pages from File…", "insertpages", "Cmd+Shift+I", "Put pages of another file into this one";
    InsertBlank, "Insert Blank Page", "blank", "", "";
    InsertClipboard, "Insert from Clipboard", "paste", "", "";
    ExtractPages, "Extract Pages…", "extract", "", "Copy pages into a new file";
    ReplacePages, "Replace Pages…", "replacepages", "", "Swap pages for those of another file";
    DeletePages, "Delete Pages…", "deletepages", "Cmd+Shift+D", "Take pages out";
    DuplicatePages, "Duplicate Pages", "duplicate", "", "";
    SplitDocument, "Split Document…", "split", "", "Cut into several files";
    CropPages, "Crop Pages…", "crop", "Cmd+Shift+T", "Cut the margins";
    RotatePages, "Rotate Pages…", "rotr", "Cmd+Shift+R", "Turn pages in the file";
    RotateLeft, "Rotate Left", "rotl", "", "Turn the chosen pages to the left";
    RotateRight, "Rotate Right", "rotr", "", "Turn the chosen pages to the right";
    NumberPages, "Number Pages…", "number", "", "Name pages i, ii, iii, 1, 2, 3";
    Ocr, "Recognize Text…", "ocr", "", "Make scanned pages searchable, on this computer";
    Straighten, "Straighten and Clean Scanned Pages…", "scan", "", "";
    AttachToFile, "Attach a File…", "clip", "", "Put another file inside this one";
    Examine, "Examine and Clean Document…", "search", "", "Find and remove hidden information";
    Versions, "Earlier Versions…", "versions", "", "Go back to a version kept inside the file";
    Compare, "Compare Documents…", "compare", "", "See what changed between two files";
    Flatten, "Flatten…", "flatten", "", "Make comments and fields part of the page";
    // Comments
    CommentsList, "Show Comments List", "note", "", "";
    HideComments, "Hide All Comments", "eyeoff", "", "";
    ExportComments, "Export Comments…", "export", "", "Save comments to a file others can import";
    ImportComments, "Import Comments…", "", "", "";
    SummarizeComments, "Summarize Comments…", "text", "", "Make a PDF with all comments listed";
    NextComment, "Next Comment", "down", "F2", "";
    AddStamp, "Create a Stamp…", "stamp", "", "Make a stamp from a picture or your own words";
    // Forms
    DetectFields, "Find Fields on This Form…", "forms", "", "Look for lines and boxes and make fields of them";
    HighlightFields, "Highlight Fields", "highlight", "", "";
    ClearForm, "Clear Form", "trash", "", "Empty all fields";
    ImportForm, "Import Form Data…", "", "", "";
    ExportForm, "Export Form Data…", "export", "", "";
    FlattenForm, "Flatten Form Fields", "flatten", "", "Make the filled-in fields part of the page";
    FieldProperties, "Field Properties…", "gear", "", "";
    LineLeft, "Line Up Left Edges", "", "", "Move the chosen fields or comments in line with the one chosen last";
    LineCenter, "Line Up Centers", "", "", "Move the chosen fields or comments in line with the one chosen last";
    LineRight, "Line Up Right Edges", "", "", "Move the chosen fields or comments in line with the one chosen last";
    LineTop, "Line Up Top Edges", "", "", "Move the chosen fields or comments in line with the one chosen last";
    LineMiddle, "Line Up Middles", "", "", "Move the chosen fields or comments in line with the one chosen last";
    LineBottom, "Line Up Bottom Edges", "", "", "Move the chosen fields or comments in line with the one chosen last";
    SameWidth, "Make Equally Wide", "", "", "As wide as the field chosen last";
    SameHeight, "Make Equally High", "", "", "As high as the field chosen last";
    SpreadAcross, "Spread Out Evenly Across", "", "", "The same space between all of them";
    SpreadDown, "Spread Out Evenly Down", "", "", "The same space between all of them";
    // Signing and safety
    SignDocument, "Sign Document…", "sign", "", "Sign with a certificate";
    CertifyDocument, "Certify Document…", "certificate", "", "Sign, and say what others may change";
    MySignature, "My Signatures…", "initials", "", "Put your handwritten signature or initials on a page";
    MyIds, "My Digital IDs…", "certificate", "", "";
    ValidateAll, "Check All Signatures", "verify", "", "";
    Password, "Encrypt with Password…", "lock", "", "Ask for a password to open the file";
    RemovePassword, "Remove Security…", "unlock", "", "";
    MarkText, "Search and Redact…", "search", "", "Find names, numbers and emails, and mark them for removal";
    MarkPages, "Mark Pages to Redact…", "redact", "", "";
    ApplyRedactions, "Apply Redactions", "redact", "", "Remove what is marked, for good";
    // Advanced
    Optimize, "PDF Optimizer…", "shrink", "", "Choose exactly how to make the file smaller";
    Batch, "Batch Processing…", "batch", "", "Do the same thing to many files";
    MakeLinks, "Make Links from Web Addresses", "link", "", "";
    RemoveLinks, "Remove All Links", "", "", "";
    AccessCheck, "Accessibility Check…", "verify", "", "";
    NewWindow, "New Window", "", "", "";
    SideBySide, "Two Documents Side by Side", "beside", "", "See this document next to another one that is open";
    ScrollTogether, "Scroll Together", "link", "", "Move both documents as one. Hold Alt to move only one of them";
    AddBookmark, "New Bookmark", "bookmark", "Cmd+B", "Mark this place";
    // Help
    Palette, "Find a Tool…", "search", "Cmd+K", "Type what you want to do";
    Shortcuts, "Keyboard Shortcuts…", "", "", "";
    HelpPage, "Papermoth Help", "help", "F1", "";
    About, "About Papermoth", "logo", "", "";
    // Used by keys only
    Escape, "", "", "", "";
    LockTool, "Keep This Tool", "lock", "", "";
}

fn tool_info(t: Tool) -> (&'static str, &'static str, &'static str, &'static str) {
    use Tool::*;
    match t {
        Select => ("Select Tool", "select", "V", "Select words and pictures"),
        Hand => ("Hand Tool", "hand", "H", "Drag the page"),
        Zoom => ("Marquee Zoom", "zoom", "Z", "Drag a box to zoom in; hold Alt to zoom out"),
        Snapshot => ("Snapshot Tool", "snapshot", "", "Drag a box to copy it as a picture"),
        Note => ("Sticky Note", "note", "Cmd+6", "Click to leave a note"),
        Highlight => ("Highlight Text", "highlight", "U", "Drag over words to highlight them"),
        Underline => ("Underline Text", "underline", "", "Drag over words to underline them"),
        Strike => ("Cross Out Text", "strike", "", "Drag over words to cross them out"),
        Squiggly => ("Squiggly Underline", "squiggly", "", "Drag over words to question them"),
        Replace => ("Replace Text", "replace", "", "Cross words out and write the new ones"),
        Insert => ("Insert Text Here", "insert", "", "Click between letters and write what is missing"),
        TextBox => ("Text Box", "textbox", "X", "Drag a box and write in it"),
        Typewriter => ("Typewriter", "typewriter", "", "Click and type, on any form"),
        Callout => ("Callout", "callout", "", "Drag from the thing to the place for the words"),
        Line => ("Line", "line", "", "Drag a line. Shift keeps it straight"),
        Arrow => ("Arrow", "arrow", "", "Drag from the tail to the point"),
        Rect => ("Rectangle", "rect", "", "Drag a box. Shift makes it square"),
        Oval => ("Oval", "oval", "", "Drag an oval. Shift makes it round"),
        Polygon => ("Polygon", "polygon", "", "Click corners; double-click to finish"),
        Cloud => ("Cloud", "cloud", "", "Click corners; double-click to finish"),
        PolyLine => ("Connected Lines", "polyline", "", "Click points; double-click to finish"),
        Pencil => ("Pencil", "pencil", "D", "Draw freely"),
        Eraser => ("Pencil Eraser", "eraser", "", "Rub out pencil lines"),
        Stamp => ("Stamp", "stamp", "K", "Click to place the stamp"),
        AttachFile => ("Attach File as Comment", "clip", "J", "Click where the file belongs"),
        Tick => ("Tick", "tick", "", "Click to put a tick"),
        Cross => ("Cross", "cross", "", "Click to put a cross"),
        Dot => ("Dot", "dot", "", "Click to put a dot"),
        Distance => ("Distance", "ruler", "", "Drag to measure"),
        Perimeter => ("Perimeter", "perimeter", "", "Click points; double-click to finish"),
        Area => ("Area", "area", "", "Click corners; double-click to finish"),
        Link => ("Link Tool", "link", "L", "Drag a box that leads somewhere"),
        Crop => ("Crop Tool", "crop", "C", "Drag the part to keep, then press Enter"),
        Redact => ("Mark for Redaction", "redact", "", "Drag over what must go, then apply"),
        EditText => ("Edit Text", "edittext", "E", "Click words to change them"),
        EditObject => ("Edit Pictures & Shapes", "editobject", "O", "Move, resize, turn, replace or delete"),
        AddText => ("Add Text", "addtext", "", "Click and type new words into the page"),
        AddImage => ("Add Picture", "image", "", "Choose a picture, then drag its place"),
        TextField => ("Text Field", "textfield", "", "Drag a place to type"),
        CheckBox => ("Check Box", "checkbox", "", "Click to add a check box"),
        Radio => ("Radio Button", "radio", "", "Click to add buttons of one group"),
        Combo => ("Drop-Down List", "combo", "", "Drag a list that opens"),
        List => ("List Box", "listbox", "", "Drag a list"),
        Button => ("Button", "button", "", "Drag a button"),
        SignField => ("Signature Field", "sigfield", "", "Drag a place to sign"),
        EditForm => ("Select Fields", "forms", "F", "Move, resize and set up fields"),
        PlaceSign => ("Place Signature", "sign", "", "Drag the place for the signature"),
    }
}

impl Cmd {
    pub fn title(self) -> &'static str {
        self.info().0
    }
    /// Its key as the program comes. On a Mac, some keys belong to the system.
    pub fn key(self) -> &'static str {
        match self {
            Cmd::ReadMode if cfg!(target_os = "macos") => "Ctrl+Cmd+H",
            _ => self.info().2,
        }
    }
    pub fn icon(self) -> &'static str {
        self.info().1
    }
    /// A name that stays the same between versions, for settings.
    pub fn name(self) -> String {
        format!("{self:?}")
    }
    /// Every command that can be chosen by name.
    pub fn all() -> impl Iterator<Item = Cmd> {
        use Tool::*;
        let tools = [
            Select, Hand, Zoom, Snapshot, Note, Highlight, Underline, Strike, Squiggly, Replace, Insert, TextBox, Typewriter,
            Callout, Line, Arrow, Rect, Oval, Polygon, Cloud, PolyLine, Pencil, Eraser, Stamp, AttachFile, Tick, Cross, Dot,
            Distance, Perimeter, Area, Link, Crop, Redact, EditText, EditObject, AddText, AddImage, TextField, CheckBox, Radio,
            Combo, List, Button, SignField, EditForm,
        ];
        Cmd::PLAIN
            .iter()
            .copied()
            .filter(|c| !c.title().is_empty())
            .chain(tools.into_iter().map(Cmd::Tool))
            .chain(Panel::SIDE.into_iter().map(Cmd::Panel))
    }
}

/// A line of a menu.
pub enum M {
    C(Cmd),
    /// A command under another name.
    Named(&'static str, Cmd),
    Sep,
    Sub(&'static str, Vec<M>),
    /// The recently opened files, the open tabs, the stamps, and the signatures of the user.
    Recents,
    Tabs,
    Stamps,
    Signs,
}

pub fn menus() -> Vec<(&'static str, Vec<M>)> {
    use Cmd::*;
    use M::*;
    let t = |t| C(Tool(t));
    use self::Tool as T;
    let mut file = vec![
        C(Open), Sub("Open Recent", vec![Recents]),
        Sub("Create PDF", vec![C(NewFromFiles), C(Scan), C(NewFromClipboard), C(NewBlank)]),
        C(Combine), Sep, C(Close), C(Save), C(SaveAs), C(SaveCopy),
        Sub("Export", vec![C(ExportWord), C(ExportExcel), C(ExportText), C(ExportHtml), C(ExportMarkdown), Sep, C(ExportImages), C(ExtractImages)]),
        C(Shrink), C(Revert), Sep, C(Email), C(ShowInFolder), C(Properties), Sep, C(Print),
    ];
    if !cfg!(target_os = "macos") {
        file.extend([Sep, C(Quit)]);
    }
    vec![
        ("File", file),
        ("Edit", vec![
            C(Undo), C(Redo), Sep, C(Cut), C(Copy), C(CopyLines), C(CopyTable), C(Paste), C(Delete), Sep, C(SelectAll), C(Deselect), Sep, C(EditPage), Sep,
            C(Find), C(FindNext), C(FindPrevious), C(SearchAll), C(ReplaceWords), Sep, C(Preferences),
        ]),
        ("View", vec![
            Sub("Navigation Panels", self::Panel::SIDE.iter().map(|p| C(Panel(*p))).chain([C(CommentsList), Sep, C(SidePanels)]).collect()),
            Sub("Toolbars", vec![
                C(Bar(self::Bar::File)), C(Bar(self::Bar::Navigate)), C(Bar(self::Bar::Select)), C(Bar(self::Bar::Zoom)), C(Bar(self::Bar::Display)),
                C(Bar(self::Bar::Find)), Sep, C(Bar(self::Bar::Comment)), C(Bar(self::Bar::Draw)), C(Bar(self::Bar::Edit)), C(Bar(self::Bar::Pages)),
                C(Bar(self::Bar::Forms)), C(Bar(self::Bar::Measure)), Sep, C(CustomizeToolbars), C(LockToolbars), C(ResetToolbars), C(Toolbars),
            ]),
            Sep,
            Sub("Go To", vec![C(FirstPage), C(PreviousPage), C(NextPage), C(LastPage), C(GoToPage), Sep, C(PreviousView), C(NextView)]),
            Sub("Zoom", vec![C(ZoomIn), C(ZoomOut), t(T::Zoom), Sep, C(ActualSize), C(FitPage), C(FitWidth), C(FitVisible), Sep,
                C(ZoomTo(50)), C(ZoomTo(75)), C(ZoomTo(100)), C(ZoomTo(125)), C(ZoomTo(150)), C(ZoomTo(200)), C(ZoomTo(400)), C(ZoomTo(800))]),
            Sub("Page Display", vec![C(SinglePage), C(Continuous), C(TwoUp), C(TwoUpContinuous), Sep, C(CoverPage)]),
            Sub("Rotate View", vec![C(RotateViewRight), C(RotateViewLeft)]),
            Sep, C(SplitView), C(ShowRulers), C(ShowGrid), Sep, Sub("Look", vec![C(ClassicLook), C(ModernLook), Sep, C(DarkWindow)]), C(DarkPages), C(ReadMode), C(FullScreen), Sep,
            Sub("Read Out Loud", vec![C(ReadAloud), C(ReadToEnd), C(StopReading)]),
        ]),
        ("Document", vec![
            C(HeaderFooter), C(Background), C(Watermark), C(Bates), C(RemoveMarks), Sep,
            Sub("Insert Pages", vec![C(InsertPages), C(InsertBlank), C(InsertClipboard)]),
            C(ExtractPages), C(ReplacePages), C(DeletePages), C(DuplicatePages), C(SplitDocument), Sep,
            C(CropPages), C(RotatePages), C(NumberPages), Sep, C(Ocr), C(Straighten), Sep,
            C(AttachToFile), C(Examine), C(Versions), C(Compare), C(Flatten),
        ]),
        ("Comments", vec![
            C(CommentsList), C(NextComment), C(HideComments), Sep,
            t(T::Note), t(T::Highlight), t(T::Underline), t(T::Strike), t(T::Squiggly), t(T::Replace), t(T::Insert), Sep,
            t(T::TextBox), t(T::Callout),
            Sub("Drawing", vec![t(T::Line), t(T::Arrow), t(T::Rect), t(T::Oval), t(T::Polygon), t(T::PolyLine), t(T::Cloud), t(T::Pencil), t(T::Eraser)]),
            Sub("Stamps", vec![Stamps, Sep, C(AddStamp)]),
            t(T::AttachFile), Sep, C(ImportComments), C(ExportComments), C(SummarizeComments),
        ]),
        ("Forms", vec![
            t(T::Typewriter), t(T::Tick), t(T::Cross), Sep, C(DetectFields), t(T::EditForm),
            Sub("Add a Field", vec![t(T::TextField), t(T::CheckBox), t(T::Radio), t(T::Combo), t(T::List), t(T::Button), t(T::SignField)]),
            C(FieldProperties), line_up(), Sep, C(HighlightFields), C(ClearForm), C(ImportForm), C(ExportForm), C(FlattenForm),
        ]),
        ("Tools", vec![
            C(EditPage), Sep,
            Sub("Select & Zoom", vec![t(T::Select), t(T::Hand), t(T::Zoom), t(T::Snapshot)]),
            Sub("Advanced Editing", vec![t(T::EditText), t(T::EditObject), t(T::AddText), t(T::AddImage), Sep, t(T::Crop), t(T::Link)]),
            Sub("Measuring", vec![t(T::Distance), t(T::Perimeter), t(T::Area)]),
            Sub("Redaction", vec![t(T::Redact), C(MarkText), C(MarkPages), Sep, C(ApplyRedactions)]),
            Sep, C(LockTool), C(Palette), C(CustomizeToolbars),
        ]),
        ("Advanced", vec![
            Sub("Sign & Certify", vec![Signs, C(MySignature), Sep, C(SignDocument), C(CertifyDocument), C(ValidateAll), Sep, C(MyIds)]),
            Sub("Security", vec![C(Password), C(RemovePassword)]),
            Sep, C(Optimize), C(Batch), Sep, C(MakeLinks), C(RemoveLinks), C(AccessCheck),
        ]),
        ("Window", vec![C(NewWindow), C(SideBySide), C(ScrollTogether), C(SplitView), C(FullScreen), Sep, Tabs]),
        ("Help", vec![C(HelpPage), C(Shortcuts), C(Palette), Sep, C(About)]),
    ]
}

/// Putting several chosen things in order.
pub fn line_up() -> M {
    use Cmd::*;
    use M::*;
    Sub("Line Up", vec![
        C(LineLeft), C(LineCenter), C(LineRight), Sep, C(LineTop), C(LineMiddle), C(LineBottom), Sep, C(SameWidth), C(SameHeight), Sep, C(SpreadAcross), C(SpreadDown),
    ])
}

/// The buttons of each group.
pub fn bar_items(b: Bar) -> Vec<Cmd> {
    use Cmd::*;
    use self::Tool as T;
    match b {
        self::Bar::File => vec![Open, Save, Print, Email, Scan, Undo, Redo],
        self::Bar::Navigate => vec![FirstPage, PreviousPage, NextPage, LastPage, PreviousView, NextView],
        self::Bar::Select => vec![Tool(T::Select), Tool(T::Hand), Tool(T::Snapshot)],
        self::Bar::Zoom => vec![Tool(T::Zoom), ZoomOut, ZoomIn, ActualSize, FitPage, FitWidth, FitVisible],
        self::Bar::Display => vec![SinglePage, Continuous, TwoUp, TwoUpContinuous, RotateViewLeft, RotateViewRight, SplitView, DarkPages, ReadMode, FullScreen],
        self::Bar::Find => vec![Find, SearchAll],
        self::Bar::Comment => [T::Note, T::Highlight, T::Underline, T::Strike, T::Squiggly, T::Replace, T::Insert, T::TextBox, T::Typewriter, T::Stamp, T::AttachFile].map(Tool).to_vec(),
        self::Bar::Draw => [T::Callout, T::Line, T::Arrow, T::Rect, T::Oval, T::Polygon, T::PolyLine, T::Cloud, T::Pencil, T::Eraser].map(Tool).to_vec(),
        self::Bar::Edit => vec![Tool(T::EditText), Tool(T::EditObject), Tool(T::AddText), Tool(T::AddImage), Tool(T::Link), Tool(T::Crop), Tool(T::Redact), ApplyRedactions],
        self::Bar::Forms => vec![Tool(T::EditForm), Tool(T::TextField), Tool(T::CheckBox), Tool(T::Radio), Tool(T::Combo), Tool(T::List), Tool(T::Button), Tool(T::SignField), DetectFields],
        self::Bar::Measure => vec![Tool(T::Distance), Tool(T::Perimeter), Tool(T::Area)],
        self::Bar::Pages => vec![InsertPages, ExtractPages, DeletePages, RotateLeft, RotateRight, Tool(T::Crop), SplitDocument],
    }
}

/// A key press such as `Cmd+Shift+I`, where Cmd is Ctrl on Windows and Linux.
pub fn read_key(s: &str) -> Option<egui::KeyboardShortcut> {
    let mut m = egui::Modifiers::NONE;
    let mut key = None;
    // A plus sign can be the key itself.
    for p in s.replace("++", "+Plus").split('+') {
        match p {
            "" => {}
            "Cmd" => m = m | egui::Modifiers::COMMAND,
            "Ctrl" => m = m | egui::Modifiers::CTRL,
            "Shift" => m = m | egui::Modifiers::SHIFT,
            "Alt" => m = m | egui::Modifiers::ALT,
            "Left" => key = Some(egui::Key::ArrowLeft),
            "Right" => key = Some(egui::Key::ArrowRight),
            "Up" => key = Some(egui::Key::ArrowUp),
            "Down" => key = Some(egui::Key::ArrowDown),
            p => key = egui::Key::from_name(p),
        }
    }
    Some(egui::KeyboardShortcut::new(m, key?))
}

/// How a key press is shown to people.
pub fn show_key(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mut o = String::new();
    let mac = cfg!(target_os = "macos");
    let parts: Vec<&str> = s.split('+').collect();
    let has = |k: &str| parts.contains(&k);
    if mac {
        // The order the Mac uses.
        for (k, c) in [("Ctrl", "⌃"), ("Alt", "⌥"), ("Shift", "⇧"), ("Cmd", "⌘")] {
            if has(k) {
                o += c;
            }
        }
    } else {
        for (k, c) in [("Cmd", "Ctrl+"), ("Ctrl", "Ctrl+"), ("Alt", "Alt+"), ("Shift", "Shift+")] {
            if has(k) {
                o += c;
            }
        }
    }
    let last = parts.last().copied().unwrap_or("");
    o += match last {
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "" => "+",
        "=" => "+",
        k => k,
    };
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_and_icons() {
        let mut seen = std::collections::HashMap::new();
        for c in Cmd::all() {
            let (t, i, k, _) = c.info();
            assert!(!t.is_empty());
            if !k.is_empty() {
                let s = read_key(k).unwrap_or_else(|| panic!("{c:?} {k}"));
                if let Some(o) = seen.insert(format!("{s:?}"), c) {
                    panic!("{c:?} and {o:?} share {k}");
                }
            }
            assert!(i.is_empty() || crate::icons::NAMES.contains(&i), "{c:?} wants icon {i}");
        }
        for (_, v) in menus() {
            assert!(!v.is_empty());
        }
    }
}
