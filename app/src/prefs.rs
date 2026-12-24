//! Settings, kept in one small readable file.

use crate::command::{Bar, Cmd, Panel, Tool};
use crate::view::{Mode, Zoom};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Unit {
    Mm,
    Inch,
    Point,
}
impl Unit {
    pub const ALL: [Unit; 3] = [Unit::Mm, Unit::Inch, Unit::Point];
    pub fn title(self) -> &'static str {
        match self {
            Unit::Mm => "Millimeters",
            Unit::Inch => "Inches",
            Unit::Point => "Points",
        }
    }
    pub fn short(self) -> &'static str {
        match self {
            Unit::Mm => "mm",
            Unit::Inch => "in",
            Unit::Point => "pt",
        }
    }
    /// Points in one unit.
    pub fn points(self) -> f64 {
        match self {
            Unit::Mm => 72. / 25.4,
            Unit::Inch => 72.,
            Unit::Point => 1.,
        }
    }
    pub fn show(self, pt: f64) -> String {
        match self {
            Unit::Mm => format!("{:.0}", pt / self.points()),
            Unit::Inch => format!("{:.2}", pt / 72.),
            Unit::Point => format!("{pt:.0}"),
        }
    }
}

/// How a tool draws: remembered for each tool.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub color: [f32; 3],
    pub fill: Option<[f32; 3]>,
    pub opacity: f32,
    pub width: f64,
    pub dash: u8,
    pub start: String,
    pub end: String,
    pub family: String,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    pub ink: [f32; 3],
    pub icon: String,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            color: [0.90, 0.13, 0.16],
            fill: None,
            opacity: 1.,
            width: 1.5,
            dash: 0,
            start: "None".into(),
            end: "None".into(),
            family: "Helvetica".into(),
            size: 12.,
            bold: false,
            italic: false,
            ink: [0., 0., 0.],
            icon: String::new(),
        }
    }
}
impl Style {
    pub fn of(t: Tool) -> Self {
        let d = Self::default();
        match t {
            Tool::Note => Self { color: [1., 0.82, 0.], icon: "Note".into(), ..d },
            Tool::Highlight => Self { color: [1., 0.88, 0.2], ..d },
            Tool::Redact => Self { fill: Some([0.; 3]), ink: [1.; 3], size: 9., ..d },
            Tool::Underline => Self { color: [0.13, 0.65, 0.25], ..d },
            Tool::Squiggly => Self { color: [0.13, 0.65, 0.25], ..d },
            Tool::Replace | Tool::Insert => Self { color: [0.1, 0.35, 0.85], ..d },
            Tool::TextBox => Self { width: 1., fill: Some([1., 1., 1.]), ..d },
            Tool::Callout => Self { width: 1., fill: Some([1., 1., 1.]), end: "OpenArrow".into(), ..d },
            Tool::Arrow => Self { end: "OpenArrow".into(), ..d },
            Tool::Pencil => Self { width: 2., ..d },
            Tool::Tick => Self { color: [0.05, 0.45, 0.15], ..d },
            Tool::Cross | Tool::Dot => Self { color: [0.1, 0.1, 0.1], ..d },
            Tool::Distance | Tool::Perimeter | Tool::Area => Self { color: [0.1, 0.35, 0.85], width: 1., start: "Butt".into(), end: "Butt".into(), ..d },
            _ => d,
        }
    }
}

/// A file opened before, and where the reader was in it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    pub path: PathBuf,
    pub page: usize,
    pub pages: usize,
    pub off: (f64, f64),
    pub zoom: Zoom,
    pub mode: Mode,
    pub panel: Option<Panel>,
    pub when: i64,
    /// Kept at the top of the list.
    pub pin: bool,
}
impl Default for Recent {
    fn default() -> Self {
        Self { path: PathBuf::new(), page: 0, pages: 0, off: (0., 0.), zoom: Zoom::Width, mode: Mode::Continuous, panel: None, when: 0, pin: false }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub author: String,
    pub dark_window: bool,
    /// The modern look instead of the classic one, and whether it is light.
    pub modern: bool,
    pub modern_light: bool,
    /// In the modern look: the list of tools at the right, the panels at the left, boxes round what can be edited.
    pub tool_list: bool,
    pub nav: bool,
    pub boxes: bool,
    pub dark_pages: bool,
    /// Groups of buttons in order; hidden ones are left out.
    pub bars: Vec<Bar>,
    /// Buttons taken off, by command name.
    pub off: Vec<String>,
    pub lock_bars: bool,
    pub show_menu: bool,
    pub show_bars: bool,
    pub show_side: bool,
    pub show_labels: bool,
    pub side_width: f32,
    pub list_height: f32,
    pub keys: BTreeMap<String, String>,
    /// Single letters choose tools.
    pub letters: bool,
    pub mode: Mode,
    pub zoom: Zoom,
    pub cover: bool,
    pub unit: Unit,
    /// Window units in one inch of paper at 100 %.
    pub ppi: f64,
    pub recent: Vec<Recent>,
    /// Open the same files again at the next start.
    pub reopen: bool,
    /// Open a new file at the place and with the panels it asks for.
    pub follow: bool,
    pub open_files: Vec<PathBuf>,
    pub styles: BTreeMap<String, Style>,
    pub smooth: bool,
    /// How strong letters are on the screen: 0 fine, 1 normal, 2 strong.
    pub text: u8,
    /// The Hand tool instead of the Select tool when no other is in use.
    pub hand: bool,
    pub shade_fields: bool,
    pub backups: bool,
    pub thumb: f32,
    /// Where the window was, and the size of its inside.
    pub window: Option<[f32; 4]>,
    pub maximized: bool,
    pub stamps: Vec<MyStamp>,
    pub signs: Vec<MySign>,
    pub scanner: String,
    pub last_folder: PathBuf,
    /// The measure for distances: so many points stand for so many units.
    pub measure: (f64, String),
}

/// A stamp made by the user: words, or a picture from a file kept with the settings.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MyStamp {
    pub name: String,
    pub words: String,
    pub color: [f32; 3],
    /// A small PDF of one page, stored next to the settings.
    pub file: String,
}

/// A drawn, typed or photographed signature.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MySign {
    pub name: String,
    pub file: String,
    pub initials: bool,
}

pub const BARS: [Bar; 6] = [Bar::File, Bar::Navigate, Bar::Select, Bar::Zoom, Bar::Display, Bar::Find];

impl Default for Prefs {
    fn default() -> Self {
        Self {
            author: crate::platform::user_name(),
            dark_window: false,
            modern: false,
            modern_light: false,
            tool_list: true,
            nav: false,
            boxes: true,
            dark_pages: false,
            bars: BARS.to_vec(),
            off: vec![],
            lock_bars: false,
            show_menu: true,
            show_bars: true,
            show_side: true,
            show_labels: true,
            side_width: 210.,
            list_height: 190.,
            keys: BTreeMap::new(),
            letters: true,
            mode: Mode::Continuous,
            zoom: Zoom::Width,
            cover: false,
            unit: if crate::platform::uses_inches() { Unit::Inch } else { Unit::Mm },
            ppi: 96.,
            recent: vec![],
            reopen: false,
            follow: true,
            open_files: vec![],
            styles: BTreeMap::new(),
            smooth: true,
            text: 1,
            hand: false,
            shade_fields: true,
            backups: true,
            thumb: 104.,
            window: None,
            maximized: false,
            stamps: vec![],
            signs: vec![],
            scanner: String::new(),
            last_folder: PathBuf::new(),
            measure: (1., String::new()),
        }
    }
}

impl Prefs {
    pub fn load() -> Self {
        crate::platform::read_setting("settings.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            crate::platform::write_setting("settings.json", &b);
        }
    }

    pub fn dark(&self) -> bool {
        if self.modern { !self.modern_light } else { self.dark_window }
    }

    pub fn style(&self, t: Tool) -> Style {
        self.styles.get(&format!("{t:?}")).cloned().unwrap_or_else(|| Style::of(t))
    }
    pub fn set_style(&mut self, t: Tool, s: Style) {
        self.styles.insert(format!("{t:?}"), s);
    }

    /// The key press for a command, as the user set it.
    pub fn key(&self, c: Cmd) -> String {
        self.keys.get(&c.name()).cloned().unwrap_or_else(|| c.key().to_string())
    }

    /// Put a file on top of the list of recent files.
    pub fn remember(&mut self, r: Recent) {
        let pin = self.recent.iter().any(|x| x.path == r.path && x.pin);
        self.recent.retain(|x| x.path != r.path);
        self.recent.insert(0, Recent { pin, ..r });
        let mut n = 0;
        self.recent.retain(|r| {
            n += !r.pin as usize;
            r.pin || n <= 40
        });
    }
    pub fn known(&self, p: &std::path::Path) -> Option<&Recent> {
        self.recent.iter().find(|r| r.path == p)
    }
}
