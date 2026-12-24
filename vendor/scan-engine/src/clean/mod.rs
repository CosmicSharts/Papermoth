//! Cleaning up a page: find the paper, straighten, turn the right way up, whiten, remove dirt.

mod dirt;
mod fold;
pub(crate) mod map;
mod paper;
mod split;
mod skew;
mod tone;
mod warp;

use crate::{Cancel, Picture, Trouble};
use map::Map;
use paper::{Pt, Quad};
use serde::{Deserialize, Serialize};

/// The four corners of a page on a picture, in pixels: top left, top right, bottom right, bottom left,
/// as the page is seen after straightening.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Corners(pub [(f32, f32); 4]);

/// Which part to keep.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Crop {
    /// Find the edges of the paper.
    #[default]
    Auto,
    /// Keep everything.
    Whole,
    /// These corners, set by hand or found by [`things`].
    Corners(Corners),
}

/// Which way up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turn {
    /// By the writing on the page. Stays as it is when that does not tell.
    #[default]
    Auto,
    /// This many quarter turns clockwise.
    Quarters(u8),
}

/// What the page should look like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Look {
    /// Colour if there is any on the page, otherwise grey. A page that is one photo is left as it is, and so
    /// is a plastic card from the glass.
    #[default]
    Auto,
    Colour,
    Grey,
    /// Pure black on white, for the smallest files. The picture is grey with only 0 and 255 in it.
    BlackWhite,
    /// A photo: crop, straighten and turn, but do not touch the colours.
    Photo,
}

/// What to do with a page. The default does everything.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CleanUp {
    pub crop: Crop,
    pub straighten: bool,
    pub turn: Turn,
    pub look: Look,
    /// Make the paper white and even. Photos and stamps keep their colours.
    pub whiten: bool,
    pub specks: bool,
    /// Dark borders and shadows along the edges.
    pub edges: bool,
    /// Holes from a ring binder.
    pub holes: bool,
}
impl Default for CleanUp {
    fn default() -> Self {
        Self {
            crop: Crop::Auto,
            straighten: true,
            turn: Turn::Auto,
            look: Look::Auto,
            whiten: true,
            specks: true,
            edges: true,
            holes: true,
        }
    }
}
impl CleanUp {
    /// Change nothing at all.
    pub fn nothing() -> Self {
        Self {
            crop: Crop::Whole,
            straighten: false,
            turn: Turn::Quarters(0),
            look: Look::Photo,
            whiten: false,
            specks: false,
            edges: false,
            holes: false,
        }
    }
}

/// A clean page, and what was found out on the way.
#[derive(Clone, Debug)]
pub struct Cleaned {
    pub picture: Picture,
    /// Where the page was on the picture that came in. Give it back as [`Crop::Corners`] after somebody
    /// has moved a corner.
    pub corners: Corners,
    /// How far the writing lay askew, in degrees. Positive: turned clockwise.
    pub tilt: f32,
    /// Quarter turns clockwise that were made.
    pub turned: u8,
    /// How it was made to look. Never `Auto`.
    pub look: Look,
    /// Nothing is written on it. Set it aside, but let people have it back.
    pub blank: bool,
}

/// Clean up a page. Takes well under a second.
pub fn clean(picture: &Picture, how: &CleanUp, cancel: &Cancel) -> Result<Cleaned, Trouble> {
    cancel.check()?;
    let found = match how.crop {
        Crop::Auto => paper::search(picture),
        Crop::Corners(_) => paper::Found { fold: paper::folded(picture), ..Default::default() },
        Crop::Whole => Default::default(),
    };
    let mut f = frame(picture, how, &found.things);
    // A book: take away the shade beside its fold before anything else looks at the page.
    let lit = found.fold.filter(|_| how.whiten && how.look != Look::Photo).map(|(k, f)| k.lit(picture, f));
    let picture = lit.as_ref().unwrap_or(picture);
    cancel.check()?;
    let mut turned = match how.turn {
        Turn::Quarters(n) => n % 4,
        Turn::Auto => 0,
    };
    if how.straighten || how.turn == Turn::Auto {
        let v = View::new(picture, &f);
        if how.straighten {
            straighten(picture, &mut f, &v, how);
        }
        if how.turn == Turn::Auto {
            turned = v.way_up();
        }
    }
    cancel.check()?;
    let mut page = lay_flat(picture, &f, turned);
    cancel.check()?;
    let tilt = f.tilt();
    let done = |picture, look, blank| Cleaned { picture, corners: Corners(f.quad), tilt, turned, look, blank };
    let touch = how.whiten || how.specks || how.edges || how.holes || how.look != Look::Photo;
    if !touch {
        return Ok(done(page, Look::Photo, false));
    }
    let ground = tone::Ground::new(&page, f.lamp, f.lamp && f.gaps(picture));
    let look = match how.look {
        Look::Auto if ground.photo || f.card() => Look::Photo,
        Look::Auto if ground.colour && page.colour => Look::Colour,
        Look::Auto => Look::Grey,
        other => other,
    };
    if look == Look::Photo {
        return Ok(done(page, look, false));
    }
    cancel.check()?;
    let white = how.whiten && !ground.lost;
    // Two shades come last, so that dust is still told from ink by its size and not by its dots.
    let first = if look == Look::BlackWhite { Look::Grey } else { look };
    ground.apply(&mut page, first, white);
    cancel.check()?;
    let paper = if white { [255.; 3] } else { ground.usual() };
    let level = map::light(paper);
    let paper = if page.colour { paper } else { [level; 3] };
    let wash = dirt::Wash {
        specks: how.specks,
        edges: how.edges,
        holes: how.holes,
        paper: paper.map(|v| v.round().clamp(0., 255.) as u8),
        ink: (level * if white { 0.8 } else { 0.78 }) as u8,
    };
    let blank = if ground.lost { false } else { dirt::wash(&mut page, &ground, &wash) };
    if look == Look::BlackWhite {
        ground.two_shades(&mut page);
    }
    Ok(done(page, look, blank))
}

/// Find separate things lying on the glass, such as four photos or a few receipts, from top left to
/// bottom right. An open book gives its two pages, the left one first, whichever way it lies. An ordinary page
/// gives one. Hand each to [`clean`] as [`Crop::Corners`].
pub fn things(picture: &Picture, cancel: &Cancel) -> Result<Vec<Corners>, Trouble> {
    cancel.check()?;
    let found = paper::search(picture);
    let mut list: Vec<Corners> = found.things.iter().map(|t| Corners(t.quad)).collect();
    if list.is_empty() {
        return Ok(vec![Corners(paper::whole(picture.width as f32, picture.height as f32))]);
    }
    if let (Some(_), [a, b]) = (&found.fold, &list[..]) {
        cancel.check()?;
        let way = |c: &Corners| View::new(picture, &frame(picture, &CleanUp { crop: Crop::Corners(*c), ..Default::default() }, &[])).way_up();
        let turn = match (way(a), way(b)) {
            (a, b) if a == b => a,
            (0, one) | (one, 0) => one,
            _ => 0,
        };
        // How far to the left a page lies once the writing is upright.
        let left = |c: &Corners| {
            let (x, y) = c.0.iter().fold((0., 0.), |s, c| (s.0 + c.0, s.1 + c.1));
            [x, -y, -x, y][turn as usize]
        };
        if left(a) > left(b) {
            list.reverse();
        }
    }
    Ok(list)
}

/// The part of the picture that is the page, and how large the page will be.
struct Frame {
    quad: Quad,
    /// In pixels.
    w: f32,
    h: f32,
    dpi: f32,
    /// Photographed: the light on it is uneven.
    lamp: bool,
    /// It is a sheet with edges. If not, this is simply the whole picture.
    seen: bool,
}

const A4: (f32, f32) = (210., 297.);
const LETTER: (f32, f32) = (215.9, 279.4);
/// Sheets that are made exactly their size when they are nearly so.
const SHEETS: [(f32, f32); 5] = [A4, LETTER, (148., 210.), (215.9, 355.6), (297., 420.)];

fn far(a: Pt, b: Pt) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn frame(p: &Picture, how: &CleanUp, things: &[paper::Thing]) -> Frame {
    let (pw, ph) = (p.width as f32, p.height as f32);
    let all = Frame { quad: paper::whole(pw, ph), w: pw, h: ph, dpi: p.dpi, lamp: false, seen: false };
    let (quad, edges, cut) = match how.crop {
        Crop::Whole => return all,
        Crop::Corners(c) => (c.0, None, paper::photographed(p).then(|| paper::cut_off(&c.0, pw, ph)).flatten()),
        Crop::Auto => match things {
            [] => return all,
            [one] => (one.quad, Some(one.seen), one.cut),
            many => {
                // Several things: everything that lies there, with a little around it.
                let around = 4. * p.dpi / 25.4;
                let c = || many.iter().flat_map(|t| t.quad);
                let l = (c().map(|c| c.0).fold(pw, f32::min) - around).max(0.);
                let t = (c().map(|c| c.1).fold(ph, f32::min) - around).max(0.);
                let r = (c().map(|c| c.0).fold(0., f32::max) + around).min(pw);
                let b = (c().map(|c| c.1).fold(0., f32::max) + around).min(ph);
                return Frame { quad: [(l, t), (r, t), (r, b), (l, b)], w: r - l, h: b - t, seen: true, ..all };
            }
        },
    };
    let sides: [f32; 4] = std::array::from_fn(|i| far(quad[i], quad[(i + 1) % 4]));
    if sides.iter().any(|s| *s < 8.) {
        return all;
    }
    let mut f = Frame { quad, w: (sides[0] + sides[2]) / 2., h: (sides[1] + sides[3]) / 2., dpi: p.dpi, lamp: false, seen: true };
    let lean = paper::lean(&quad);
    f.lamp = lean > 2.5 || paper::photographed(p) || paper::uneven(p, &quad);
    if let Some(side) = cut {
        // Only the side across from the missing one is there from end to end. It tells the size.
        let ratio = paper::shape(&quad, pw, ph)[1];
        let (whole, rest) = (sides[side].max(sides[(side + 2) % 4]), sides[(side + 1) % 4].max(sides[(side + 3) % 4]));
        let r = if side % 2 == 0 { 1. / ratio } else { ratio };
        let mm = if r > 2. { 80. } else if r < 0.72 { A4.1 } else { A4.0 };
        let whole = whole.max(rest / r);
        (f.w, f.h) = if side % 2 == 0 { (whole, whole * r) } else { (whole * r, whole) };
        f.dpi = whole / mm * 25.4;
        if edges.is_some() {
            f.usual_size(f.dpi / 25.4, std::array::from_fn(|i| i != side));
        }
    } else if f.lamp {
        // A photo of a page. Its true shape follows from the perspective, its size from the shape.
        let ratios = if lean > 0.4 { paper::shape(&quad, pw, ph) } else { [f.w / f.h; 2] };
        let (w, h) = (sides[0].max(sides[2]), sides[1].max(sides[3]));
        let upright = ratios[0] < 1.;
        let [r, usual] = ratios.map(|r| if upright { r } else { 1. / r });
        // The nearer one of the two sheets that nearly everybody uses.
        let near = |r: f32| {
            let off = |s: &(f32, f32)| (r / (s.0 / s.1) - 1.).abs();
            [A4, LETTER].into_iter().filter(|s| off(s) < 0.045).min_by(|a, b| off(a).total_cmp(&off(b)))
        };
        let size = near(r).or_else(|| near(usual));
        let r = size.map_or(r, |s| s.0 / s.1);
        // As many pixels as the longer sides have, so that nothing is lost.
        let long = if upright { h.max(w / r) } else { w.max(h / r) };
        (f.w, f.h) = if upright { (long * r, long) } else { (long, long * r) };
        // A till receipt is about 80 mm wide; everything else counts as long as A4.
        f.dpi = long / size.map_or(if r < 0.5 { 80. / r } else { 297. }, |s| s.1) * 25.4;
    } else if let Some(seen) = edges {
        f.usual_size(p.dpi / 25.4, seen);
    }
    f
}

impl Frame {
    /// Whether a part of the page is not on the picture.
    fn gaps(&self, p: &Picture) -> bool {
        self.quad.iter().any(|c| c.0 < -2. || c.1 < -2. || c.0 > p.width as f32 + 2. || c.1 > p.height as f32 + 2.)
    }
    /// An identity card or a bank card. The shade of its ground belongs to it. A photo does not tell how
    /// large a thing is, and pages of small books have the same shape.
    fn card(&self) -> bool {
        let mm = |v: f32| v / self.dpi * 25.4;
        self.seen && !self.lamp && (mm(self.w.max(self.h)) - 85.6).abs() < 3. && (mm(self.w.min(self.h)) - 54.).abs() < 3.
    }
    /// A sheet that is nearly of a usual size is made exactly that size. Edges that were seen stay where they
    /// are; the others may lie beyond the glass.
    fn usual_size(&mut self, mm: f32, seen: [bool; 4]) {
        // How much larger it has to be, if that fits.
        let more = |have: f32, want: f32, a: bool, b: bool| {
            let d = want - have / mm;
            let cut = if a && b { 1.8 } else { 14. };
            (-1.8..cut).contains(&d).then_some(d)
        };
        let best = SHEETS
            .into_iter()
            .flat_map(|s| [s, (s.1, s.0)])
            .filter_map(|(w, h)| Some((more(self.w, w, seen[3], seen[1])?, more(self.h, h, seen[0], seen[2])?)))
            .min_by(|a, b| (a.0.abs() + a.1.abs()).total_cmp(&(b.0.abs() + b.1.abs())));
        if let Some((dw, dh)) = best {
            let part = |a: bool, b: bool| if a == b { 0.5 } else if a { 0. } else { 1. };
            let (l, t) = (dw * mm * part(seen[3], seen[1]), dh * mm * part(seen[0], seen[2]));
            self.reach(-l, -t, self.w + dw * mm - l, self.h + dh * mm - t);
        }
    }
    /// Move the sides, given in pixels of the page as it is now.
    fn reach(&mut self, l: f32, t: f32, r: f32, b: f32) {
        let way = warp::Way::new(self.w, self.h, &self.quad);
        self.quad = [(l, t), (r, t), (r, b), (l, b)].map(|c| way.at(c.0, c.1));
        (self.w, self.h) = (r - l, b - t);
    }
    /// Turn it around its middle, in degrees clockwise.
    fn turn(&mut self, degrees: f32) {
        let way = warp::Way::new(self.w, self.h, &self.quad);
        let (s, c) = degrees.to_radians().sin_cos();
        let (mx, my) = (self.w / 2., self.h / 2.);
        self.quad = paper::whole(self.w, self.h).map(|p| {
            let (x, y) = (p.0 - mx, p.1 - my);
            way.at(mx + c * x - s * y, my + s * x + c * y)
        });
    }
    /// How far it lies askew on the picture.
    fn tilt(&self) -> f32 {
        let q = &self.quad;
        let a = |a: Pt, b: Pt| (b.1 - a.1).atan2(b.0 - a.0);
        let (s, c) = [(q[0], q[1]), (q[3], q[2])].iter().map(|p| a(p.0, p.1).sin_cos()).fold((0., 0.), |s, v| (s.0 + v.0, s.1 + v.1));
        s.atan2(c).to_degrees()
    }
}

/// The page as it would be laid flat now, small and with only its ink: for looking at the writing.
struct View {
    writing: skew::Writing,
    /// Pixels of the view for one of the page.
    scale: f32,
    mm: f32,
    across: skew::Slant,
    down: skew::Slant,
}

impl View {
    fn new(p: &Picture, f: &Frame) -> View {
        let step = ((f.dpi / 150.).floor() as usize).max(1);
        let small = map::shrink(p, step);
        let k = step as f32;
        let quad = f.quad.map(|c| (c.0 / k, c.1 / k));
        let scale = (150. / f.dpi).min(1.);
        let (w, h) = ((f.w * scale).round().max(16.), (f.h * scale).round().max(16.));
        let flat = warp::warp(&small, &warp::Way::new(w, h, &quad), w as u32, h as u32);
        let mm = f.dpi * scale / 25.4;
        let writing = skew::writing(&flat, &ink(&flat, mm), mm);
        let most = if f.seen { 3. } else { 15. };
        let (mut across, mut down) = (skew::Slant::default(), skew::Slant::default());
        if writing.count >= 12 {
            across = skew::slant(&writing.letters, most);
            down = skew::slant(&writing.letters.turned(), most);
            down.degrees = -down.degrees;
        }
        View { writing, scale, mm, across, down }
    }

    /// Whether the lines run down the page.
    fn lying(&self) -> bool {
        let w = &self.writing;
        if w.beside + w.below > 40 && w.beside.max(w.below) > 2 * w.beside.min(w.below) {
            return w.below > w.beside;
        }
        self.down.lines > self.across.lines * 1.25 && self.down.sure > 1.3
    }

    /// The hills on a photo have lines, too. But letters stand beside each other.
    fn written(&self) -> bool {
        let w = &self.writing;
        w.count >= 12 && (w.beside + w.below) * 5 >= w.count * 2
    }

    fn way_up(&self) -> u8 {
        if !self.written() {
            return 0;
        }
        // Few words, as on a card, have to be clearer about it.
        let enough = if self.writing.count < 120 { -0.2 } else { -0.12 };
        if self.lying() {
            // Turned once to the left, is it the right way up?
            let l = turned_left(&self.writing.letters);
            if skew::upright(&l, self.down.degrees, self.mm) >= 0. { 3 } else { 1 }
        } else if self.across.sure > 1.3 && skew::upright(&self.writing.letters, self.across.degrees, self.mm) < enough {
            2
        } else {
            0
        }
    }
}

fn turned_left(m: &Map<bool>) -> Map<bool> {
    let mut v = Vec::with_capacity(m.v.len());
    for x in (0..m.w).rev() {
        for y in 0..m.h {
            v.push(m.at(x, y));
        }
    }
    Map { w: m.h, h: m.w, v }
}

/// What is darker than the paper around it.
fn ink(p: &Picture, mm: f32) -> Map<bool> {
    let (w, h) = (p.width as usize, p.height as usize);
    let grey = Map { w, h, v: p.pixels.iter().map(|v| *v as f32).collect() };
    let around = map::blur(&grey, (3. * mm) as usize);
    Map { w, h, v: grey.v.iter().zip(&around.v).map(|(g, a)| *g < a * 0.82 - 4.).collect() }
}

/// Follow the writing, which is what people see, rather than the edge of the paper.
fn straighten(p: &Picture, f: &mut Frame, v: &View, how: &CleanUp) {
    let s = if v.lying() { v.down } else { v.across };
    if s.sure < 1.6 || s.degrees.abs() < 0.02 || !f.seen && !v.written() {
        return;
    }
    if f.seen {
        f.turn(s.degrees);
        return;
    }
    if s.degrees.abs() < 0.08 {
        return;
    }
    f.turn(s.degrees);
    if how.crop == Crop::Whole || how.crop == Crop::Auto {
        // Without edges to go by, nothing that is written may fall off at the corners.
        let l = &v.writing.letters;
        let (sn, cs) = s.degrees.to_radians().sin_cos();
        let (mx, my) = (l.w as f32 / 2., l.h as f32 / 2.);
        let mut out = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for y in 0..l.h {
            let row = l.row(y);
            for x in [row.iter().position(|v| *v), row.iter().rposition(|v| *v)].into_iter().flatten() {
                let (dx, dy) = (x as f32 - mx, y as f32 - my);
                let (u, w) = ((mx + cs * dx + sn * dy) / v.scale, (my - sn * dx + cs * dy) / v.scale);
                out = [out[0].min(u), out[1].min(w), out[2].max(u), out[3].max(w)];
            }
        }
        if out[0] < out[2] {
            let more = 2. * p.dpi / 25.4;
            let (l, t, r, b) = ((out[0] - more).min(0.), (out[1] - more).min(0.), (out[2] + more).max(f.w), (out[3] + more).max(f.h));
            if l < 0. || t < 0. || r > f.w || b > f.h {
                f.reach(l, t, r, b);
            }
        }
    }
}

/// The page by itself, straight and the right way up.
fn lay_flat(p: &Picture, f: &Frame, turned: u8) -> Picture {
    let q = &f.quad;
    let level = |a: Pt, b: Pt| (a.1 - b.1).abs() < 0.6;
    let plumb = |a: Pt, b: Pt| (a.0 - b.0).abs() < 0.6;
    let (w, h) = ((f.w.round() as u32).max(1), (f.h.round() as u32).max(1));
    // Same scale and nothing askew: take the pixels as they are.
    let same = (far(q[0], q[1]) - f.w).abs() < 1.5 && (far(q[1], q[2]) - f.h).abs() < 1.5;
    let mut out = if level(q[0], q[1]) && level(q[3], q[2]) && plumb(q[0], q[3]) && plumb(q[1], q[2]) && same {
        warp::cut(p, q[0].0.round() as i32, q[0].1.round() as i32, w, h).turned(turned)
    } else {
        let t = turned as usize;
        let from: Quad = std::array::from_fn(|i| q[(i + 4 - t) % 4]);
        let (w, h) = if t % 2 == 0 { (w, h) } else { (h, w) };
        warp::warp(p, &warp::Way::new(w as f32, h as f32, &from), w, h)
    };
    out.dpi = f.dpi;
    out
}

/// One place in a sorted stack: which page goes there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The front with this number, counted from 0 in the order they were scanned.
    Front(usize),
    /// The back with this number, counted from 0 in the order they were scanned.
    Back(usize),
}

/// The right order for a two-sided stack that went through a one-sided feeder twice: all fronts, then
/// the stack turned over, so the backs come last page first. Works when the numbers differ, too.
pub fn pair_sides(fronts: usize, backs: usize) -> Vec<Slot> {
    let mut v = Vec::with_capacity(fronts + backs);
    // The last back belongs to the first front.
    for i in 0..fronts.max(backs) {
        if i < fronts {
            v.push(Slot::Front(i));
        }
        if i < backs {
            v.push(Slot::Back(backs - 1 - i));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sides_pair_up() {
        use Slot::*;
        assert_eq!(pair_sides(3, 3), [Front(0), Back(2), Front(1), Back(1), Front(2), Back(0)]);
        assert_eq!(pair_sides(2, 0), [Front(0), Front(1)]);
    }
}
