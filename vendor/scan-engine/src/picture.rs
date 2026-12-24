//! Pictures in memory, and reading and writing them as files.

use crate::Trouble;
use std::cell::RefCell;
use std::rc::Rc;
use zune_core::bytestream::{ZByteIoError, ZByteReaderTrait, ZSeekFrom};
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

#[cfg(target_os = "macos")]
#[path = "other_mac.rs"]
mod other;
#[cfg(windows)]
#[path = "other_win.rs"]
mod other;
#[cfg(not(any(target_os = "macos", windows)))]
mod other {
    pub(crate) fn open(_: &[u8]) -> Result<(super::Picture, u16), crate::Trouble> {
        Err(crate::Trouble::NotAPicture("this kind of file is not known".into()))
    }
}

/// A picture in memory: rows from top to bottom, 8 bits for each value, no gaps between rows.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// `true`: three bytes for each pixel, red, green, blue. `false`: one byte, 0 black to 255 white.
    pub colour: bool,
    /// Pixels per inch, the same both ways.
    pub dpi: f32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} x {}, {}, {} dpi)", self.width, self.height, if self.colour { "colour" } else { "grey" }, self.dpi)
    }
}

impl Picture {
    /// A picture of one shade.
    pub fn filled(width: u32, height: u32, colour: bool, dpi: f32, value: u8) -> Self {
        let n = width as usize * height as usize * if colour { 3 } else { 1 };
        Self { width, height, colour, dpi, pixels: vec![value; n] }
    }
    /// Bytes for each pixel: 3 or 1.
    pub fn channels(&self) -> usize {
        if self.colour { 3 } else { 1 }
    }
    /// Bytes in a row.
    pub fn stride(&self) -> usize {
        self.width as usize * self.channels()
    }
    pub fn row(&self, y: u32) -> &[u8] {
        let s = self.stride();
        &self.pixels[y as usize * s..(y as usize + 1) * s]
    }
    /// Width and height in millimetres.
    pub fn size_mm(&self) -> (f32, f32) {
        (self.width as f32 / self.dpi * 25.4, self.height as f32 / self.dpi * 25.4)
    }

    /// Open a JPEG or PNG file, turned the way it was photographed. On a Mac and on Windows also what the
    /// computer itself can open, such as TIFF files and the HEIC photos of a phone.
    pub fn open(file: &[u8]) -> Result<Picture, Trouble> {
        let mine = file.starts_with(&[0xFF, 0xD8]) || file.starts_with(b"\x89PNG");
        match Self::open_here(file) {
            // Rare kinds of JPEG are left to the computer too, but not files with a part missing.
            Err(Trouble::NotAPicture(why)) if why != CUT => {
                let r = other::open(file).map(|(p, turn)| p.upright(turn).with_guess());
                r.map_err(|e| if mine { Trouble::NotAPicture(why) } else { e })
            }
            r => r,
        }
    }

    /// JPEG and PNG, which this crate reads by itself.
    fn open_here(file: &[u8]) -> Result<Picture, Trouble> {
        if file.starts_with(&[0xFF, 0xD8]) {
            let mut p = Incoming::new(0., f32::INFINITY);
            p.push(file);
            let (dpi, turn) = notes(file);
            let (mut p, _, _) = p.finish()?;
            p.dpi = dpi;
            return Ok(p.upright(turn).with_guess());
        }
        if file.starts_with(b"\x89PNG") {
            return Ok(from_png(file)?.with_guess());
        }
        Err(Trouble::NotAPicture("this kind of file is not known".into()))
    }

    /// Files without a resolution, such as photos: assume that the page is about as long as A4.
    fn with_guess(mut self) -> Picture {
        if !(50. ..=2400.).contains(&self.dpi) || self.dpi == 72. {
            self.dpi = (self.width.max(self.height) as f32 / 11.7).clamp(50., 1200.).round();
        }
        self
    }

    /// Undo the way a camera was held. The number is the one cameras write into their files.
    fn upright(self, how: u16) -> Picture {
        match how {
            3 => self.turned(2),
            6 => self.turned(1),
            8 => self.turned(3),
            _ => self,
        }
    }

    /// Turned by quarter turns, clockwise.
    pub fn turned(&self, quarters: u8) -> Picture {
        let (w, h, c) = (self.width as usize, self.height as usize, self.channels());
        let q = quarters % 4;
        if q == 0 {
            return self.clone();
        }
        let (nw, nh) = if q == 2 { (w, h) } else { (h, w) };
        let mut out = Picture { width: nw as u32, height: nh as u32, colour: self.colour, dpi: self.dpi, pixels: vec![0; self.pixels.len()] };
        let from = &self.pixels;
        crate::parallel::bands(&mut out.pixels, nw * c, |first, band| {
            // Small tiles keep both sides close together in memory.
            for (t, tile) in band.chunks_mut(32 * nw * c).enumerate() {
                for x0 in (0..nw).step_by(32) {
                    for (r, row) in tile.chunks_exact_mut(nw * c).enumerate() {
                        let y = first + t * 32 + r;
                        for x in x0..(x0 + 32).min(nw) {
                            let (sx, sy) = match q {
                                1 => (y, h - 1 - x),
                                2 => (w - 1 - x, h - 1 - y),
                                _ => (w - 1 - y, x),
                            };
                            let s = (sy * w + sx) * c;
                            row[x * c..x * c + c].copy_from_slice(&from[s..s + c]);
                        }
                    }
                }
            }
        });
        out
    }

    /// As a JPEG file. Quality from 1 to 100; 80 is good for pages.
    pub fn to_jpeg(&self, quality: u8) -> Vec<u8> {
        crate::jpeg::write(self, quality)
    }

    /// As a PNG file, which keeps every pixel. Pages of pure black and white get one bit for each.
    pub fn to_png(&self) -> Vec<u8> {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, self.width, self.height);
        let two = !self.colour && self.pixels.iter().all(|v| matches!(v, 0 | 255));
        e.set_color(if self.colour { png::ColorType::Rgb } else { png::ColorType::Grayscale });
        e.set_depth(if two { png::BitDepth::One } else { png::BitDepth::Eight });
        e.set_compression(png::Compression::Fast);
        let ppu = (self.dpi / 0.0254).round() as u32;
        e.set_pixel_dims(Some(png::PixelDimensions { xppu: ppu, yppu: ppu, unit: png::Unit::Meter }));
        let done = e.write_header().and_then(|mut w| if two { w.write_image_data(&self.bits()) } else { w.write_image_data(&self.pixels) });
        if done.is_err() {
            out.clear();
        }
        out
    }

    /// One bit for each pixel, 1 for white, each row filled up to whole bytes. For grey pictures.
    pub fn bits(&self) -> Vec<u8> {
        let c = self.channels();
        let mut v = Vec::with_capacity((self.width as usize).div_ceil(8) * self.height as usize);
        for row in self.pixels.chunks_exact(self.stride().max(1)) {
            for eight in row.chunks(8 * c) {
                let mut b = 0u8;
                for (i, p) in eight.chunks(c).enumerate() {
                    b |= u8::from(p[0] >= 128) << (7 - i);
                }
                v.push(b);
            }
        }
        v
    }

    /// Without colour.
    pub fn grey(&self) -> Picture {
        if !self.colour {
            return self.clone();
        }
        let mut out = Picture::filled(self.width, self.height, false, self.dpi, 0);
        let (w, from) = (self.width as usize, &self.pixels);
        crate::parallel::bands(&mut out.pixels, w, |y, band| {
            for (o, p) in band.iter_mut().zip(from[y * w * 3..].chunks_exact(3)) {
                *o = ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29 + 128) >> 8) as u8;
            }
        });
        out
    }
}

/// The resolution (0 when it is not told) and the camera's turn from the notes in a JPEG file.
fn notes(f: &[u8]) -> (f32, u16) {
    let (mut dpi, mut turn) = (0., 1);
    let mut at = 2;
    while let Some(&[0xFF, m, a, b]) = f.get(at..at + 4) {
        let n = u16::from_be_bytes([a, b]) as usize;
        if m == 0xDA || n < 2 {
            break;
        }
        let d = f.get(at + 4..at + 2 + n).unwrap_or(&[]);
        if m == 0xE0 && d.starts_with(b"JFIF\0") && d.len() >= 12 {
            let x = u16::from_be_bytes([d[8], d[9]]) as f32;
            dpi = match d[7] {
                1 => x,
                2 => x * 2.54,
                _ => dpi,
            };
        }
        if m == 0xE1 && d.starts_with(b"Exif\0\0") {
            turn = camera_turn(&d[6..]).unwrap_or(1);
        }
        at += 2 + n;
    }
    (dpi, turn)
}

fn camera_turn(t: &[u8]) -> Option<u16> {
    let little = t.starts_with(b"II");
    let two = |i: usize| {
        let b = [*t.get(i)?, *t.get(i + 1)?];
        Some(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let four = |i: usize| Some(if little { two(i)? as u32 | (two(i + 2)? as u32) << 16 } else { (two(i)? as u32) << 16 | two(i + 2)? as u32 });
    let at = four(4)? as usize;
    (0..two(at)? as usize).map(|i| at + 2 + i * 12).find(|e| two(*e) == Some(0x0112)).and_then(|e| two(e + 8))
}

/// The largest picture taken from a file, to keep a broken one from filling the memory.
const MOST_SIDE: usize = 60_000;
const CUT: &str = "it is not complete";

/// A file that is still growing while the decoder reads it.
#[derive(Clone, Default)]
struct Growing {
    file: Rc<RefCell<Vec<u8>>>,
    at: usize,
}

impl Growing {
    fn peek(&self, buf: &mut [u8]) -> usize {
        let f = self.file.borrow();
        let n = f.len().saturating_sub(self.at).min(buf.len());
        buf[..n].copy_from_slice(&f[self.at.min(f.len())..][..n]);
        n
    }
}
impl ZByteReaderTrait for Growing {
    fn read_byte_no_error(&mut self) -> u8 {
        let b = self.file.borrow().get(self.at).copied().unwrap_or(0);
        self.at += 1;
        b
    }
    fn read_exact_bytes(&mut self, buf: &mut [u8]) -> Result<(), ZByteIoError> {
        self.peek_exact_bytes(buf)?;
        self.at += buf.len();
        Ok(())
    }
    fn read_bytes(&mut self, buf: &mut [u8]) -> Result<usize, ZByteIoError> {
        let n = self.peek(buf);
        self.at += n;
        Ok(n)
    }
    fn peek_bytes(&mut self, buf: &mut [u8]) -> Result<usize, ZByteIoError> {
        Ok(self.peek(buf))
    }
    fn peek_exact_bytes(&mut self, buf: &mut [u8]) -> Result<(), ZByteIoError> {
        let n = self.peek(buf);
        if n == buf.len() { Ok(()) } else { Err(ZByteIoError::NotEnoughBytes(n, buf.len())) }
    }
    fn z_seek(&mut self, from: ZSeekFrom) -> Result<u64, ZByteIoError> {
        let to = match from {
            ZSeekFrom::Start(n) => n as i64,
            ZSeekFrom::End(n) => self.file.borrow().len() as i64 + n,
            ZSeekFrom::Current(n) => self.at as i64 + n,
        };
        self.at = usize::try_from(to).map_err(|_| ZByteIoError::SeekError("before the start"))?;
        Ok(self.at as u64)
    }
    fn is_eof(&mut self) -> Result<bool, ZByteIoError> {
        Ok(self.at >= self.file.borrow().len())
    }
    fn z_position(&mut self) -> Result<u64, ZByteIoError> {
        Ok(self.at as u64)
    }
    fn read_remaining(&mut self, sink: &mut Vec<u8>) -> Result<usize, ZByteIoError> {
        let f = self.file.borrow();
        let rest = f.get(self.at..).unwrap_or(&[]);
        sink.extend_from_slice(rest);
        self.at = f.len();
        Ok(rest.len())
    }
}

/// Where a JPEG file says its size: the place of the height, the height and the width. `Ok(None)` when
/// that part has not arrived yet, `Err` when this is no JPEG file.
fn frame(f: &[u8]) -> Result<Option<(usize, usize, usize)>, ()> {
    if f.len() < 2 {
        return Ok(None);
    }
    if f[..2] != [0xFF, 0xD8] {
        return Err(());
    }
    let mut at = 2;
    loop {
        // Filling between the parts.
        while f.get(at) == Some(&0xFF) && f.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let Some(&[m0, m, a, b]) = f.get(at..at + 4).and_then(|s| s.first_chunk::<4>()) else { return Ok(None) };
        if m0 != 0xFF || m == 0xDA || m == 0xD9 {
            return Err(());
        }
        if matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            let Some(s) = f.get(at + 5..at + 9) else { return Ok(None) };
            return Ok(Some((at + 5, u16::from_be_bytes([s[0], s[1]]) as usize, u16::from_be_bytes([s[2], s[3]]) as usize)));
        }
        at += 2 + u16::from_be_bytes([a, b]) as usize;
    }
}

/// How many rows of the picture become one in the preview.
const SMALLER: usize = 4;

/// A JPEG page that is still arriving. It is decoded as it comes, so there is something to show, and
/// the page is ready the moment its last byte is.
pub(crate) struct Incoming {
    file: Rc<RefCell<Vec<u8>>>,
    decoder: JpegDecoder<Growing>,
    dpi: f32,
    /// Width, height, channels, once they are known.
    shape: Option<(usize, usize, usize)>,
    out: Vec<u8>,
    rows: usize,
    small: Picture,
    small_rows: usize,
    over: bool,
    broken: bool,
    tried: usize,
    /// The longest a page can be, as a multiple of its width.
    longest: f32,
    /// Where in the file the height is.
    height_at: usize,
}

impl Incoming {
    /// `longest` says how long a page can be, as a multiple of its width: some scanners do not know the
    /// height in advance, and write none or too much.
    pub fn new(dpi: f32, longest: f32) -> Self {
        let g = Growing::default();
        let options = DecoderOptions::default().set_strict_mode(false).set_max_width(MOST_SIDE).set_max_height(MOST_SIDE);
        let file = g.file.clone();
        let mut decoder = JpegDecoder::new_with_options(g, options);
        decoder.set_incremental_mode(true);
        Self {
            file,
            decoder,
            dpi,
            shape: None,
            out: vec![],
            rows: 0,
            small: Picture::filled(0, 0, true, dpi / SMALLER as f32, 255),
            small_rows: 0,
            over: false,
            broken: false,
            tried: 0,
            longest,
            height_at: 0,
        }
    }
    pub fn len(&self) -> usize {
        self.file.borrow().len()
    }
    pub fn push(&mut self, bytes: &[u8]) {
        self.file.borrow_mut().extend_from_slice(bytes);
    }
    pub fn starts_with(&self, bytes: &[u8]) -> bool {
        self.file.borrow().starts_with(bytes)
    }
    /// What has arrived, as it came.
    pub fn copy(&self) -> Vec<u8> {
        self.file.borrow().clone()
    }
    /// The file and the resolution it was made for.
    pub fn into_file(self) -> (Vec<u8>, f32) {
        (self.file.take(), self.dpi)
    }

    /// Decode what has arrived since the last time.
    fn advance(&mut self) {
        let len = self.len();
        if self.over || self.broken || len == self.tried {
            return;
        }
        self.tried = len;
        if self.shape.is_none() {
            let place = frame(&self.file.borrow());
            match place {
                Ok(None) => return,
                Ok(Some((at, h, w))) => {
                    self.height_at = at;
                    let most = ((w as f32 * self.longest) as usize).clamp(64, MOST_SIDE - 64) + 64;
                    if h == 0 || h > most {
                        self.set_height(most);
                    }
                }
                Err(()) => {
                    self.broken = true;
                    return;
                }
            }
            match self.decoder.decode_headers() {
                Ok(()) => {}
                Err(e) if e.is_recoverable_eof() => return,
                Err(_) => {
                    self.broken = true;
                    return;
                }
            }
            let grey = self.decoder.input_colorspace() == Some(ColorSpace::Luma);
            let o = self.decoder.options().jpeg_set_out_colorspace(if grey { ColorSpace::Luma } else { ColorSpace::RGB });
            self.decoder.set_options(o);
            let (Some((w, h)), Some(size)) = (self.decoder.output_dimensions(), self.decoder.output_buffer_size()) else {
                self.broken = true;
                return;
            };
            self.out = vec![255; size];
            let c = if grey { 1 } else { 3 };
            let h = if h == 0 { size / (w * c).max(1) } else { h };
            self.shape = Some((w, h, c));
            self.small = Picture::filled((w / SMALLER) as u32, (h / SMALLER) as u32, !grey, self.dpi / SMALLER as f32, 255);
        }
        match self.decoder.decode_into(&mut self.out) {
            Ok(()) => {
                self.over = true;
                let (w, h, c) = self.shape.unwrap_or_default();
                // The true height may only be known now.
                let known = self.decoder.output_dimensions().map_or(h, |d| if d.1 == 0 { h } else { d.1.min(h) });
                // A page that is shorter than its file says is filled up with one exact grey.
                let filled = self.out[..w * known * c].chunks_exact(w * c).rev().take_while(|r| r.iter().all(|v| *v == 128)).count();
                let real = if (9..known).contains(&filled) { known - filled } else { known };
                if real < known {
                    self.set_height(real);
                }
                self.shape = Some((w, real, c));
                self.rows = real;
            }
            Err(e) if e.is_recoverable_eof() => self.rows = self.rows.max(self.decoder.decoded_scanlines().unwrap_or(0)),
            Err(_) => {
                self.rows = self.rows.max(self.decoder.decoded_scanlines().unwrap_or(0));
                self.broken = true;
            }
        }
    }

    fn set_height(&mut self, h: usize) {
        if let Some(b) = self.file.borrow_mut().get_mut(self.height_at..self.height_at + 2) {
            b.copy_from_slice(&(h.min(MOST_SIDE) as u16).to_be_bytes());
        }
    }

    /// The page so far, at a quarter of its size, and how many of those rows are there. `None` when
    /// nothing new can be shown.
    pub fn partly(&mut self) -> Option<(Picture, u32)> {
        self.advance();
        let (w, _, c) = self.shape?;
        let ready = (self.rows / SMALLER).min(self.small.height as usize);
        if ready <= self.small_rows {
            return None;
        }
        let sw = self.small.width as usize;
        for y in self.small_rows..ready {
            for x in 0..sw {
                for k in 0..c {
                    let mut sum = 0u32;
                    for r in 0..SMALLER {
                        let at = ((y * SMALLER + r) * w + x * SMALLER) * c + k;
                        for i in 0..SMALLER {
                            sum += self.out[at + i * c] as u32;
                        }
                    }
                    self.small.pixels[(y * sw + x) * c + k] = (sum / (SMALLER * SMALLER) as u32) as u8;
                }
            }
        }
        self.small_rows = ready;
        Some((self.small.clone(), ready as u32))
    }

    /// The whole page and its file. `false` when the end is missing: the picture stops at the last row
    /// that arrived.
    pub fn finish(mut self) -> Result<(Picture, Vec<u8>, bool), Trouble> {
        self.advance();
        let Some((w, h, c)) = self.shape else {
            return Err(Trouble::NotAPicture(if self.len() == 0 { "it is empty".into() } else { "it is not a JPEG".into() }));
        };
        let rows = if self.over { h } else { self.rows.min(h) };
        if rows < 8 && !self.over {
            return Err(Trouble::NotAPicture(CUT.into()));
        }
        self.out.truncate(w * rows * c);
        self.out.shrink_to_fit();
        let p = Picture { width: w as u32, height: rows as u32, colour: c == 3, dpi: self.dpi, pixels: std::mem::take(&mut self.out) };
        Ok((p, self.file.take(), self.over))
    }
}

fn png_trouble(e: png::DecodingError) -> Trouble {
    Trouble::NotAPicture(e.to_string())
}

/// Read a PNG file. What is see-through becomes white.
pub(crate) fn from_png(file: &[u8]) -> Result<Picture, Trouble> {
    let mut d = png::Decoder::new(std::io::Cursor::new(file));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().map_err(png_trouble)?;
    let (w, h) = (r.info().width, r.info().height);
    if w as usize > MOST_SIDE || h as usize > MOST_SIDE {
        return Err(Trouble::NotAPicture("it is too large".into()));
    }
    let dpi = r.info().pixel_dims.filter(|d| d.unit == png::Unit::Meter && d.xppu > 0).map_or(0., |d| d.xppu as f32 * 0.0254);
    let mut buf = vec![0; r.output_buffer_size().ok_or_else(|| Trouble::NotAPicture("it is too large".into()))?];
    let info = r.next_frame(&mut buf).map_err(png_trouble)?;
    buf.truncate(info.buffer_size());
    let over_white = |v: u8, a: u8| ((v as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
    let (colour, pixels) = match info.color_type {
        png::ColorType::Grayscale => (false, buf),
        png::ColorType::Rgb => (true, buf),
        png::ColorType::GrayscaleAlpha => (false, buf.chunks_exact(2).map(|p| over_white(p[0], p[1])).collect()),
        _ => (true, buf.chunks_exact(4).flat_map(|p| [over_white(p[0], p[3]), over_white(p[1], p[3]), over_white(p[2], p[3])]).collect()),
    };
    Ok(Picture { width: w, height: h, colour, dpi, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something to look at, never flat.
    fn pattern(w: u32, h: u32, colour: bool) -> Picture {
        let mut p = Picture::filled(w, h, colour, 75., 0);
        for (i, v) in p.pixels.iter_mut().enumerate() {
            *v = (i * 7 % 251) as u8;
        }
        p
    }

    #[test]
    fn wrong_heights() {
        for colour in [false, true] {
            for (h, claim) in [(877, 877), (877, 1096), (880, 1000), (873, 900), (877, 0)] {
                let mut f = pattern(637, h, colour).to_jpeg(80);
                let (at, _, _) = frame(&f).unwrap().unwrap();
                f[at..at + 2].copy_from_slice(&(claim as u16).to_be_bytes());
                let mut i = Incoming::new(75., 1.5);
                for b in f.chunks(5000) {
                    i.push(b);
                    i.partly();
                }
                let (p, file, whole) = i.finish().unwrap();
                assert!(whole && p.height.abs_diff(h) < 32, "{h} claimed {claim}: {p:?}");
                // The file is put right as well.
                let again = Picture::open(&file).unwrap();
                assert_eq!((again.width, again.height), (637, p.height));
            }
        }
    }

    #[test]
    fn cut_off() {
        let f = pattern(637, 877, true).to_jpeg(80);
        let mut i = Incoming::new(75., 1.5);
        i.push(&f[..f.len() / 2]);
        let (p, _, whole) = i.finish().unwrap();
        assert!(!whole && (380..=440).contains(&p.height), "{p:?}");
        let mut i = Incoming::new(75., 1.5);
        i.push(&f[..300]);
        assert!(i.finish().is_err());
        let mut i = Incoming::new(75., 1.5);
        i.push(b"<html>no picture</html>");
        assert!(i.finish().is_err());
        assert!(Picture::open(b"").is_err());
    }

    #[test]
    fn turning() {
        let p = pattern(70, 45, true);
        let once = p.turned(1);
        assert_eq!((once.width, once.height), (45, 70));
        // The top left corner goes to the top right.
        assert_eq!(once.row(0)[44 * 3..], p.row(0)[..3]);
        assert_eq!(once.turned(1).pixels, p.turned(2).pixels);
        assert_eq!(p.turned(3).turned(1), p);
    }

    #[test]
    fn png_there_and_back() {
        let p = pattern(61, 40, false);
        let q = Picture::open(&p.to_png()).unwrap();
        assert_eq!(q.pixels, p.pixels);
        assert!((q.dpi - 75.).abs() < 0.1);
        // Pure black and white, one bit for each pixel.
        let mut b = Picture::filled(61, 40, false, 300., 255);
        b.pixels[5] = 0;
        b.pixels[61 * 39 + 60] = 0;
        assert_eq!(Picture::open(&b.to_png()).unwrap().pixels, b.pixels);
    }

    #[test]
    fn photos_are_turned_upright() {
        // A camera's note saying "held on its side".
        let p = pattern(64, 32, true);
        let f = p.to_jpeg(95);
        let mut e = vec![0xFF, 0xE1, 0, 34];
        e.extend(b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
        let mut g = f[..2].to_vec();
        g.extend(&e);
        g.extend(&f[2..]);
        let q = Picture::open(&g).unwrap();
        assert_eq!((q.width, q.height), (32, 64));
        assert_eq!(q.pixels, Picture::open(&f).unwrap().turned(1).pixels);
    }
}
