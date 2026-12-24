//! What a scanner can do, how it is, and scanning.

use crate::{Cancel, Link, Picture, Scanner, Trouble, cable, net};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Colour {
    Colour,
    /// Also right for pages that should end up black and white: [`crate::clean`] with
    /// [`crate::Look::BlackWhite`] does that much better than a scanner.
    Grey,
}

/// Where the pages lie.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    /// The feeder if there is paper in it, otherwise the glass.
    #[default]
    Auto,
    Glass,
    Feeder,
}

/// How much of the glass or the sheet to scan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Paper {
    /// Everything the scanner can see. [`crate::clean`] then finds the paper by itself.
    #[default]
    Whole,
    /// Width and height in millimetres.
    Size(f32, f32),
}
impl Paper {
    pub const A4: Paper = Paper::Size(210., 297.);
    pub const A5: Paper = Paper::Size(148., 210.);
    pub const LETTER: Paper = Paper::Size(215.9, 279.4);
    pub const LEGAL: Paper = Paper::Size(215.9, 355.6);
}

/// What one way of scanning can do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    /// The largest page, in millimetres.
    pub width_mm: f32,
    pub height_mm: f32,
    pub colours: Vec<Colour>,
    /// Pixels per inch on offer, lowest first.
    pub dpi: Vec<u32>,
}

/// What a scanner can do.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Abilities {
    /// Maker and model as the scanner says them.
    pub name: String,
    pub glass: Option<Limits>,
    pub feeder: Option<Limits>,
    /// Scanning both sides of each sheet in one go.
    pub both_sides: Option<Limits>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Feeder {
    /// There is no feeder, or it does not tell.
    #[default]
    Unknown,
    Empty,
    Loaded,
}

/// How the scanner is at this moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// It could start now.
    pub ready: bool,
    pub feeder: Feeder,
    /// What keeps it from scanning.
    pub trouble: Option<Trouble>,
}

/// What to ask the scanner for. The default is right for almost everything.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: Source,
    /// Scan both sides, if the scanner can do that by itself.
    pub both_sides: bool,
    pub colour: Colour,
    /// The nearest one on offer is used.
    pub dpi: u32,
    pub paper: Paper,
}
impl Default for Settings {
    fn default() -> Self {
        Self { source: Source::Auto, both_sides: false, colour: Colour::Colour, dpi: 300, paper: Paper::Whole }
    }
}

/// What the scanner is doing, for a line of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Connecting,
    Waking,
    /// Waiting until it has finished with somebody else.
    Waiting,
    /// Scanning this page, counted from 1.
    Scanning(u32),
    Finishing,
}
impl Stage {
    pub fn words(&self) -> String {
        match self {
            Stage::Connecting => "Calling the scanner".into(),
            Stage::Waking => "Waking the scanner up".into(),
            Stage::Waiting => "Waiting for the scanner".into(),
            Stage::Scanning(1) => "Scanning".into(),
            Stage::Scanning(n) => format!("Scanning page {n}"),
            Stage::Finishing => "Finishing".into(),
        }
    }
}

pub enum Event {
    Stage(Stage),
    /// The page as far as it has arrived: the picture, and how many of its rows are there.
    /// Comes a few times a second when the scanner sends the page while it scans.
    Partly(Picture, u32),
    Page(Page),
}

/// A page as the scanner sent it.
pub struct Page {
    /// 1, 2, 3, in the order they arrive.
    pub number: u32,
    /// Where it was scanned: the glass or the feeder.
    pub source: Source,
    /// The back of a sheet, when scanning both sides.
    pub back: bool,
    /// `false`: the connection broke and the lower part is missing. The sheet has to be scanned again.
    pub whole: bool,
    pub picture: Picture,
    /// The JPEG file the scanner sent, if it sent one, to keep the page exactly as it came.
    pub jpeg: Option<Vec<u8>>,
}

/// Ask a scanner what it can do.
pub fn abilities(scanner: &Scanner, cancel: &Cancel) -> Result<Abilities, Trouble> {
    match &scanner.link {
        Link::Network { .. } => net::abilities(scanner, cancel),
        Link::Cable { .. } => cable::abilities(scanner, cancel),
    }
}

/// Ask a scanner how it is.
pub fn state(scanner: &Scanner, cancel: &Cancel) -> Result<State, Trouble> {
    match &scanner.link {
        Link::Network { .. } => net::state(scanner, cancel),
        Link::Cable { .. } => cable::state(scanner, cancel),
    }
}

/// Scan one page from the glass, or everything in the feeder. Each page goes to `on` as soon as it is
/// there, so the pages before a paper jam are never lost. Returns the number of pages.
pub fn scan(scanner: &Scanner, settings: &Settings, cancel: &Cancel, on: &mut dyn FnMut(Event)) -> Result<u32, Trouble> {
    match &scanner.link {
        Link::Network { .. } => net::scan(scanner, settings, cancel, on),
        Link::Cable { .. } => cable::scan(scanner, settings, cancel, on),
    }
}
