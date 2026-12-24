//! Pictures: reading files, and storing pixels in a document.

use crate::doc::Doc;
use crate::obj::*;
use kurbo::Affine;

/// A picture that was stored in a document.
#[derive(Clone, Copy, Debug)]
pub struct Pic {
    pub id: Id,
    /// Size in pixels as it should be seen.
    pub w: u32,
    pub h: u32,
    /// Dots per inch, if the file says so.
    pub dpi: Option<f64>,
    /// Places the picture in the square from (0, 0) to (1, 1), the right way up.
    pub m: Affine,
}

impl Pic {
    /// Size in points: as the file says, or as large as looks right.
    pub fn points(&self) -> (f64, f64) {
        let k = 72. / self.dpi.filter(|d| (40. ..=2400.).contains(d)).unwrap_or(150.);
        (self.w as f64 * k, self.h as f64 * k)
    }
}

/// Pixels in memory: 1 (gray), 3 (colour) or 4 (with opacity, not multiplied) values each.
#[derive(Clone, Debug)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub n: usize,
    pub data: Vec<u8>,
}

/// Pack 8-bit samples the way PNG files do, which suits photos and drawings alike.
pub fn pack(data: &[u8], w: usize, n: usize) -> (Vec<u8>, Dict) {
    let row = w * n;
    let mut out = Vec::with_capacity(data.len() + data.len() / row.max(1) + 16);
    let zero = vec![0u8; row];
    let mut best = vec![0u8; row];
    let mut cur = vec![0u8; row];
    for (y, l) in data.chunks_exact(row).enumerate() {
        let up = if y == 0 { &zero[..] } else { &data[(y - 1) * row..y * row] };
        let mut low = u64::MAX;
        let mut kind = 0;
        for f in 0..5u8 {
            let mut sum = 0u64;
            for i in 0..row {
                let a = if i >= n { l[i - n] } else { 0 };
                let b = up[i];
                let c = if i >= n { up[i - n] } else { 0 };
                let p = match f {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((a as u16 + b as u16) / 2) as u8,
                    _ => {
                        let (pa, pb, pc) = (
                            (b as i32 - c as i32).abs(),
                            (a as i32 - c as i32).abs(),
                            (a as i32 + b as i32 - 2 * c as i32).abs(),
                        );
                        if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        }
                    }
                };
                let v = l[i].wrapping_sub(p);
                cur[i] = v;
                sum += (v as i8).unsigned_abs() as u64;
            }
            if sum < low {
                low = sum;
                kind = f;
                std::mem::swap(&mut best, &mut cur);
            }
            if low == 0 {
                break;
            }
        }
        out.push(kind);
        out.extend(&best);
    }
    let parms = dict! {"Predictor" => 15, "Colors" => n as i64, "BitsPerComponent" => 8, "Columns" => w as i64};
    (deflate(&out), parms)
}

/// Rows of black and white in the fax format "Group 4".
pub fn fax_lines(p: &Pixels) -> Vec<u8> {
    use fax::Color::{Black, White};
    let mut e = fax::encoder::Encoder::new(fax::VecWriter::new());
    for r in p.data.chunks_exact(p.w.max(1) as usize).take(p.h as usize) {
        let _ = e.encode_line(r.iter().map(|v| if *v < 128 { Black } else { White }), p.w as u16);
    }
    e.finish().map(|w| w.finish()).unwrap_or_default()
}

impl Doc {
    /// Store pixels as a picture object.
    pub fn add_pixels(&mut self, p: &Pixels) -> Id {
        let (w, h) = (p.w as usize, p.h as usize);
        let count = w * h;
        let mut n = p.n;
        let mut data: std::borrow::Cow<[u8]> = std::borrow::Cow::Borrowed(&p.data);
        let mut mask = None;
        if n == 4 {
            let mut rgb = Vec::with_capacity(count * 3);
            let mut a = Vec::with_capacity(count);
            for q in p.data.chunks_exact(4).take(count) {
                rgb.extend(&q[..3]);
                a.push(q[3]);
            }
            if a.iter().any(|a| *a != 255) {
                let (d, parms) = pack(&a, w, 1);
                mask = Some(self.add(Stream::raw(image_dict(w, h, "DeviceGray").with("Filter", name("FlateDecode")).with("DecodeParms", parms), d)));
            }
            data = rgb.into();
            n = 3;
        }
        // A picture in shades of gray is a third of the size when stored as such.
        if n == 3 && data.chunks_exact(3).all(|q| q[0] == q[1] && q[1] == q[2]) {
            data = data.chunks_exact(3).map(|q| q[0]).collect::<Vec<u8>>().into();
            n = 1;
        }
        let (d, parms) = pack(&data, w, n);
        let mut dict = image_dict(w, h, if n == 1 { "DeviceGray" } else { "DeviceRGB" }).with("Filter", name("FlateDecode")).with("DecodeParms", parms);
        if let Some(m) = mask {
            dict.set("SMask", m);
        }
        self.add(Stream::raw(dict, d))
    }

    /// Store pure black and white the way fax machines do, which is by far the smallest. Gray above the middle is white.
    pub fn add_two_tones(&mut self, p: &Pixels) -> Id {
        if p.w >= 65_000 || p.n != 1 {
            return self.add_pixels(p);
        }
        self.add_fax(p.w, p.h, fax_lines(p))
    }
    /// Store what `fax_lines` made.
    pub fn add_fax(&mut self, w: u32, h: u32, lines: Vec<u8>) -> Id {
        let d = image_dict(w as usize, h as usize, "DeviceGray")
            .with("BitsPerComponent", 1)
            .with("Filter", name("CCITTFaxDecode"))
            .with("DecodeParms", dict! {"K" => -1, "Columns" => w as i64, "Rows" => h as i64});
        self.add(Stream::raw(d, lines))
    }

    /// Store a picture file. Photos keep their bytes, so nothing is lost.
    pub fn add_picture(&mut self, b: &[u8]) -> Result<Pic, String> {
        if b.starts_with(&[0xff, 0xd8])
            && let Some(j) = jpeg_head(b)
        {
            let mut d = image_dict(j.w as usize, j.h as usize, match j.n {
                1 => "DeviceGray",
                4 => "DeviceCMYK",
                _ => "DeviceRGB",
            })
            .with("Filter", name("DCTDecode"));
            if j.n == 4 && j.adobe {
                d.set("Decode", [1, 0, 1, 0, 1, 0, 1, 0].iter().map(|v| Obj::from(*v)).collect::<Vec<_>>());
            }
            // The colour profile of the camera, so that colours stay true.
            if let Some(p) = j.profile.filter(|_| j.n != 4) {
                let icc = self.add(Stream::new(dict! {"N" => j.n as i64}, &p));
                d.set("ColorSpace", vec![name("ICCBased"), icc.into()]);
            }
            let id = self.add(Stream::raw(d, b.to_vec()));
            let (m, turned) = turn(j.turn);
            let (w, h) = if turned { (j.h, j.w) } else { (j.w, j.h) };
            return Ok(Pic { id, w, h, dpi: j.dpi, m });
        }
        if let Some(p) = self.add_png(b) {
            return Ok(p);
        }
        let p = decode(b)?;
        let id = self.add_pixels(&p);
        Ok(Pic { id, w: p.w, h: p.h, dpi: None, m: Affine::IDENTITY })
    }

    /// PNG files without see-through parts are stored in PDF the same way as in the file.
    fn add_png(&mut self, b: &[u8]) -> Option<Pic> {
        if !b.starts_with(b"\x89PNG\r\n\x1a\n") {
            return None;
        }
        let mut at = 8;
        let (mut w, mut h, mut bits, mut kind, mut lace) = (0u32, 0u32, 0u8, 0u8, 0u8);
        let mut data = vec![];
        let mut colors = None;
        let mut dpi = None;
        while at + 12 <= b.len() {
            let n = u32::from_be_bytes(b[at..at + 4].try_into().ok()?) as usize;
            let t = &b[at + 4..at + 8];
            let c = b.get(at + 8..at + 8 + n)?;
            match t {
                b"IHDR" if n >= 13 => {
                    w = u32::from_be_bytes(c[..4].try_into().ok()?);
                    h = u32::from_be_bytes(c[4..8].try_into().ok()?);
                    (bits, kind, lace) = (c[8], c[9], c[12]);
                }
                b"PLTE" => colors = Some(c.to_vec()),
                b"tRNS" => return self.png_pixels(b, dpi),
                b"pHYs" if n == 9 && c[8] == 1 => dpi = Some(u32::from_be_bytes(c[..4].try_into().ok()?) as f64 * 0.0254),
                b"IDAT" => data.extend(c),
                b"IEND" => break,
                _ => {}
            }
            at += 12 + n;
        }
        if w == 0 || h == 0 || lace != 0 || bits > 8 || !matches!(kind, 0 | 2 | 3) {
            return self.png_pixels(b, dpi);
        }
        let n = if kind == 2 { 3 } else { 1 };
        let mut d = image_dict(w as usize, h as usize, if n == 3 { "DeviceRGB" } else { "DeviceGray" });
        if kind == 3 {
            let c = colors?;
            let top = c.len() as i64 / 3 - 1;
            d.set("ColorSpace", vec![name("Indexed"), name("DeviceRGB"), top.into(), Obj::Str(c.into())]);
        }
        d.set("BitsPerComponent", bits as i64);
        d.set("Filter", name("FlateDecode"));
        d.set("DecodeParms", dict! {"Predictor" => 15, "Colors" => n, "BitsPerComponent" => bits as i64, "Columns" => w as i64});
        let id = self.add(Stream::raw(d, data));
        Some(Pic { id, w, h, dpi, m: Affine::IDENTITY })
    }
    fn png_pixels(&mut self, b: &[u8], dpi: Option<f64>) -> Option<Pic> {
        let p = decode(b).ok()?;
        let id = self.add_pixels(&p);
        Some(Pic { id, w: p.w, h: p.h, dpi, m: Affine::IDENTITY })
    }

    /// Store every page of a TIFF file, as scanners write them.
    pub fn add_tiff(&mut self, b: &[u8]) -> Result<Vec<Pic>, String> {
        use tiff::decoder::{Decoder, DecodingResult, Limits};
        use tiff::tags::Tag;
        let bad = |e: tiff::TiffError| format!("The picture could not be read: {e}.");
        let mut d = Decoder::new(std::io::Cursor::new(b)).map_err(bad)?.with_limits(Limits::unlimited());
        let mut out = vec![];
        loop {
            let (w, h) = d.dimensions().map_err(bad)?;
            let kind = d.colortype().map_err(bad)?;
            let inch = d.find_tag_unsigned::<u32>(Tag::ResolutionUnit).ok().flatten().unwrap_or(2) != 3;
            let res = d.find_tag(Tag::XResolution).ok().flatten().and_then(|v| match v {
                tiff::decoder::ifd::Value::Rational(a, b) if b > 0 => Some(a as f64 / b as f64),
                _ => None,
            });
            let dpi = res.map(|r| if inch { r } else { r * 2.54 });
            let data = d.read_image().map_err(bad)?;
            let bytes: Vec<u8> = match data {
                DecodingResult::U8(v) => v,
                DecodingResult::U16(v) => v.iter().map(|x| (x >> 8) as u8).collect(),
                _ => return Err("This kind of TIFF picture cannot be read.".into()),
            };
            use tiff::ColorType::*;
            let px = match kind {
                Gray(1) => {
                    // Black and white scans: one bit for each point.
                    let row = (w as usize).div_ceil(8);
                    let id = if bytes.len() >= row * h as usize && bytes.len() < w as usize * h as usize {
                        let mut dict = image_dict(w as usize, h as usize, "DeviceGray");
                        dict.set("BitsPerComponent", 1);
                        self.add(Stream::new(dict, &bytes))
                    } else {
                        self.add_pixels(&Pixels { w, h, n: 1, data: bytes.iter().map(|v| if *v > 0 { 255 } else { 0 }).collect() })
                    };
                    out.push(Pic { id, w, h, dpi, m: Affine::IDENTITY });
                    None
                }
                Gray(_) => Some((1, bytes)),
                GrayA(_) => Some((1, bytes.chunks_exact(2).map(|p| p[0]).collect())),
                RGB(_) => Some((3, bytes)),
                RGBA(_) => Some((4, bytes)),
                CMYK(_) => Some((3, bytes.chunks_exact(4).flat_map(|p| {
                    let k = 255 - p[3] as u32;
                    [0, 1, 2].map(|i| ((255 - p[i] as u32) * k / 255) as u8)
                }).collect())),
                _ => return Err("This kind of TIFF picture cannot be read.".into()),
            };
            if let Some((n, data)) = px {
                let id = self.add_pixels(&Pixels { w, h, n, data });
                out.push(Pic { id, w, h, dpi, m: Affine::IDENTITY });
            }
            if !d.more_images() || d.next_image().is_err() {
                return Ok(out);
            }
        }
    }
}

pub fn image_dict(w: usize, h: usize, space: &str) -> Dict {
    dict! {
        "Type" => name("XObject"), "Subtype" => name("Image"), "Width" => w as i64, "Height" => h as i64,
        "ColorSpace" => name(space), "BitsPerComponent" => 8,
    }
}

/// Decode any known picture file into pixels.
pub fn decode(b: &[u8]) -> Result<Pixels, String> {
    let i = image::load_from_memory(b).map_err(|_| "This kind of picture cannot be read.".to_string())?;
    let (w, h) = (i.width(), i.height());
    Ok(if i.color().has_alpha() {
        Pixels { w, h, n: 4, data: i.into_rgba8().into_raw() }
    } else if i.color().channel_count() == 1 {
        Pixels { w, h, n: 1, data: i.into_luma8().into_raw() }
    } else {
        Pixels { w, h, n: 3, data: i.into_rgb8().into_raw() }
    })
}

/// Write pixels as a JPEG file.
pub fn to_jpeg(p: &Pixels, quality: u8) -> Vec<u8> {
    use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
    let mut out = vec![];
    let rgb;
    let (data, c) = match p.n {
        1 => (&p.data, ColorType::Luma),
        3 => (&p.data, ColorType::Rgb),
        _ => {
            // On white, since JPEG knows no opacity.
            rgb = p.data.chunks_exact(4).flat_map(|q| [0, 1, 2].map(|i| (q[i] as u32 * q[3] as u32 / 255 + 255 - q[3] as u32) as u8)).collect();
            (&rgb, ColorType::Rgb)
        }
    };
    let mut e = Encoder::new(&mut out, quality.clamp(1, 100));
    // The eye sees colors less sharply than light, which halves the size; not for the best quality.
    e.set_sampling_factor(if quality >= 88 { SamplingFactor::F_1_1 } else { SamplingFactor::F_2_2 });
    e.set_optimized_huffman_tables(true);
    let _ = e.encode(data, p.w as u16, p.h as u16, c);
    out
}
/// Write pixels as a PNG file.
pub fn to_png(p: &Pixels) -> Vec<u8> {
    use image::{ExtendedColorType as C, ImageEncoder};
    let mut out = vec![];
    let c = match p.n {
        1 => C::L8,
        3 => C::Rgb8,
        _ => C::Rgba8,
    };
    let _ = image::codecs::png::PngEncoder::new(&mut out).write_image(&p.data, p.w, p.h, c);
    out
}

/// Note in a JPEG or PNG file how many dots make an inch.
pub fn set_dpi(b: &mut Vec<u8>, dpi: f64) {
    if b.starts_with(&[0xff, 0xd8, 0xff, 0xe0]) && b.get(6..10) == Some(b"JFIF") {
        let d = (dpi.round().clamp(1., 65535.) as u16).to_be_bytes();
        b[13] = 1;
        b[14..18].copy_from_slice(&[d[0], d[1], d[0], d[1]]);
    } else if b.starts_with(b"\x89PNG") && b.len() > 33 {
        let m = ((dpi / 0.0254).round() as u32).to_be_bytes();
        let mut c = b"pHYs".to_vec();
        c.extend(m);
        c.extend(m);
        c.push(1);
        let mut crc = flate2::Crc::new();
        crc.update(&c);
        let mut part = 9u32.to_be_bytes().to_vec();
        part.append(&mut c);
        part.extend(crc.sum().to_be_bytes());
        b.splice(33..33, part);
    }
}

/// Pages as one TIFF file.
pub fn to_tiff(pages: &[Pixels], dpi: f64) -> Vec<u8> {
    use tiff::encoder::{Compression, Rational, TiffEncoder, colortype};
    use tiff::tags::ResolutionUnit;
    let mut out = std::io::Cursor::new(vec![]);
    let _ = (|| -> tiff::TiffResult<()> {
        let mut e = TiffEncoder::new(&mut out)?.with_compression(Compression::Lzw);
        let r = Rational { n: (dpi * 100.).round() as u32, d: 100 };
        for p in pages {
            if p.n == 1 {
                let mut i = e.new_image::<colortype::Gray8>(p.w, p.h)?;
                i.resolution(ResolutionUnit::Inch, r.clone());
                i.write_data(&p.data)?;
            } else {
                let rgb: Vec<u8> = if p.n == 3 { p.data.clone() } else { p.data.chunks_exact(p.n as usize).flat_map(|c| [c[0], c[1], c[2]]).collect() };
                let mut i = e.new_image::<colortype::RGB8>(p.w, p.h)?;
                i.resolution(ResolutionUnit::Inch, r.clone());
                i.write_data(&rgb)?;
            }
        }
        Ok(())
    })();
    out.into_inner()
}

/// Only black and white: the threshold is where dark and light part best.
pub fn two_tone(p: &Pixels) -> Pixels {
    let g = gray(p);
    let mut h = [0u64; 256];
    g.data.iter().for_each(|v| h[*v as usize] += 1);
    let n: u64 = h.iter().sum();
    let all: f64 = h.iter().enumerate().map(|(i, c)| i as f64 * *c as f64).sum();
    let (mut below, mut sum, mut best, mut at) = (0u64, 0., -1., 128);
    for (i, c) in h.iter().enumerate() {
        below += c;
        sum += i as f64 * *c as f64;
        if below == 0 || below == n {
            continue;
        }
        let (a, b) = (below as f64, (n - below) as f64);
        let d = sum / a - (all - sum) / b;
        if a * b * d * d > best {
            best = a * b * d * d;
            at = i;
        }
    }
    // Pages with next to no ink keep their paper white.
    let at = at.clamp(60, 200) as u8;
    Pixels { w: g.w, h: g.h, n: 1, data: g.data.iter().map(|v| if *v > at { 255 } else { 0 }).collect() }
}
pub fn gray(p: &Pixels) -> Pixels {
    if p.n == 1 {
        return p.clone();
    }
    let data = p.data.chunks_exact(p.n as usize).map(|c| ((c[0] as u32 * 77 + c[1] as u32 * 150 + c[2] as u32 * 29) >> 8) as u8).collect();
    Pixels { w: p.w, h: p.h, n: 1, data }
}

/// Make pixels smaller by averaging, which keeps small print readable.
pub fn shrink(p: &Pixels, w: u32, h: u32) -> Pixels {
    let (w, h) = (w.max(1).min(p.w), h.max(1).min(p.h));
    if (w, h) == (p.w, p.h) {
        return Pixels { w, h, n: p.n, data: p.data.clone() };
    }
    let n = p.n;
    // Across first, then down.
    let lay = |from: u32, to: u32| -> Vec<(usize, Vec<f32>)> {
        let k = from as f64 / to as f64;
        (0..to)
            .map(|i| {
                let (a, b) = (i as f64 * k, (i + 1) as f64 * k);
                let first = a.floor() as usize;
                let last = (b.ceil() as usize).min(from as usize);
                let v = (first..last).map(|j| ((b.min(j as f64 + 1.) - a.max(j as f64)) / k) as f32).collect();
                (first, v)
            })
            .collect()
    };
    let cols = lay(p.w, w);
    let mut mid = vec![0f32; (w * p.h) as usize * n];
    for y in 0..p.h as usize {
        let src = &p.data[y * p.w as usize * n..];
        let dst = &mut mid[y * w as usize * n..][..w as usize * n];
        for (x, (s, v)) in cols.iter().enumerate() {
            for (j, k) in v.iter().enumerate() {
                for c in 0..n {
                    dst[x * n + c] += src[(s + j) * n + c] as f32 * k;
                }
            }
        }
    }
    let row = w as usize * n;
    let mut out = vec![0u8; row * h as usize];
    let mut line = vec![0f32; row];
    for (y, (s, v)) in lay(p.h, h).iter().enumerate() {
        line.fill(0.);
        for (j, k) in v.iter().enumerate() {
            for (l, m) in line.iter_mut().zip(&mid[(s + j) * row..][..row]) {
                *l += m * k;
            }
        }
        for (o, l) in out[y * row..][..row].iter_mut().zip(&line) {
            *o = (l + 0.5) as u8;
        }
    }
    Pixels { w, h, n, data: out }
}

/// How a picture with an orientation mark is turned; true if width and height change places.
fn turn(o: u8) -> (Affine, bool) {
    // Each maps the unit square of the stored picture onto that of the picture as seen (y up).
    let m = match o {
        2 => Affine::new([-1., 0., 0., 1., 1., 0.]),
        3 => Affine::new([-1., 0., 0., -1., 1., 1.]),
        4 => Affine::new([1., 0., 0., -1., 0., 1.]),
        5 => Affine::new([0., -1., -1., 0., 1., 1.]),
        6 => Affine::new([0., -1., 1., 0., 0., 1.]),
        7 => Affine::new([0., 1., 1., 0., 0., 0.]),
        8 => Affine::new([0., 1., -1., 0., 1., 0.]),
        _ => Affine::IDENTITY,
    };
    (m, (5..=8).contains(&o))
}

struct Jpeg {
    w: u32,
    h: u32,
    n: u8,
    adobe: bool,
    turn: u8,
    dpi: Option<f64>,
    profile: Option<Vec<u8>>,
}
/// What the head of a JPEG file says.
fn jpeg_head(b: &[u8]) -> Option<Jpeg> {
    let mut j = Jpeg { w: 0, h: 0, n: 0, adobe: false, turn: 1, dpi: None, profile: None };
    let mut icc: Vec<(u8, &[u8])> = vec![];
    let mut at = 2;
    while at + 4 <= b.len() {
        if b[at] != 0xff {
            at += 1;
            continue;
        }
        let k = b[at + 1];
        if k == 0xff || k == 0 || (0xd0..=0xd9).contains(&k) || k == 1 {
            at += if k == 0xff { 1 } else { 2 };
            continue;
        }
        let n = u16::from_be_bytes([b[at + 2], b[at + 3]]) as usize;
        let c = b.get(at + 4..at + 2 + n)?;
        match k {
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf if c.len() >= 6 => {
                // Kinds that readers of PDF files do not know are decoded instead.
                if !matches!(k, 0xc0..=0xc2) || c[0] != 8 {
                    return None;
                }
                j.h = u16::from_be_bytes([c[1], c[2]]) as u32;
                j.w = u16::from_be_bytes([c[3], c[4]]) as u32;
                j.n = c[5];
            }
            0xda => break,
            0xe0 if c.starts_with(b"JFIF\0") && c.len() >= 12 => {
                let x = u16::from_be_bytes([c[8], c[9]]) as f64;
                j.dpi = match c[7] {
                    1 if x > 1. => Some(x),
                    2 if x > 1. => Some(x * 2.54),
                    _ => j.dpi,
                };
            }
            0xe1 if c.starts_with(b"Exif\0\0") => exif(&c[6..], &mut j),
            0xe2 if c.starts_with(b"ICC_PROFILE\0") && c.len() > 14 => icc.push((c[12], &c[14..])),
            0xee if c.starts_with(b"Adobe") => j.adobe = true,
            _ => {}
        }
        at += 2 + n;
    }
    if !icc.is_empty() {
        icc.sort_by_key(|p| p.0);
        j.profile = Some(icc.iter().flat_map(|p| p.1.iter().copied()).collect());
    }
    (j.w > 0 && j.h > 0 && matches!(j.n, 1 | 3 | 4)).then_some(j)
}
fn exif(b: &[u8], j: &mut Jpeg) {
    let le = b.starts_with(b"II");
    let u16_at = |i: usize| b.get(i..i + 2).map(|x| if le { u16::from_le_bytes([x[0], x[1]]) } else { u16::from_be_bytes([x[0], x[1]]) });
    let u32_at = |i: usize| b.get(i..i + 4).map(|x| {
        let x = [x[0], x[1], x[2], x[3]];
        if le { u32::from_le_bytes(x) } else { u32::from_be_bytes(x) }
    });
    let Some(at) = u32_at(4).map(|a| a as usize) else { return };
    let Some(n) = u16_at(at) else { return };
    let mut res = None;
    let mut cm = false;
    for i in 0..n as usize {
        let e = at + 2 + i * 12;
        match u16_at(e) {
            Some(0x112) => {
                if let Some(v) = u16_at(e + 8).filter(|v| (1..=8).contains(v)) {
                    j.turn = v as u8;
                }
            }
            Some(0x11a) => {
                res = u32_at(e + 8).and_then(|o| Some((u32_at(o as usize)?, u32_at(o as usize + 4)?))).filter(|r| r.1 > 0).map(|r| r.0 as f64 / r.1 as f64);
            }
            Some(0x128) => cm = u16_at(e + 8) == Some(3),
            _ => {}
        }
    }
    if let Some(r) = res.filter(|r| *r > 1.) {
        j.dpi = Some(if cm { r * 2.54 } else { r });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Painter;

    fn page_of(d: &mut Doc, p: &Pic) -> Id {
        let id = d.insert_blank(0, p.w as f64, p.h as f64);
        d.add_resource(id, "XObject", &Name::from("P"), p.id);
        let m = Affine::scale_non_uniform(p.w as f64, p.h as f64) * p.m;
        let mut o = vec![];
        crate::fonts::ins(&mut o, &m.as_coeffs(), "cm");
        o.extend(b"/P Do");
        d.set_page_content(id, &o);
        id
    }
    fn dot(d: &Doc, page: Id, x: usize, y: usize) -> [u8; 3] {
        let t = Painter::new().whole(d, page, 1., &Default::default());
        let i = (y * t.w + x) * 4;
        [t.rgba[i], t.rgba[i + 1], t.rgba[i + 2]]
    }

    /// Pictures are unpacked once for all threads; a changed picture is unpacked again, and a
    /// closed file leaves nothing behind.
    #[test]
    fn remembered() {
        let (w, h) = (400u32, 300u32);
        let data: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x / 2) as u8, (y / 2) as u8, 90])).collect();
        let mut d = Doc::blank();
        let pic = d.add_pixels(&Pixels { w, h, n: 3, data });
        let page = page_of(&mut d, &Pic { id: pic, w, h, dpi: None, m: Affine::IDENTITY });
        let nr = d.base.nr;
        let held = || crate::render::PICTURES.held(nr);
        assert_eq!(held(), 0);
        let a = Painter::new().whole(&d, page, 0.5, &Default::default());
        let one = held();
        assert!(one >= 200 * 150 * 4, "{one}");
        // Another thread, a part of the page: the same pixels, and nothing new to remember.
        let e = d.clone();
        let part = std::thread::spawn(move || Painter::new().tile(&e, page, 0.5, 50., 40., 60, 30, &Default::default())).join().unwrap();
        assert_eq!(held(), one);
        for y in 0..30 {
            let (i, j) = ((y + 40) * a.w * 4 + 200, y * part.w * 4);
            assert_eq!(a.rgba[i..i + 240], part.rgba[j..j + 240], "row {y}");
        }
        // The same picture number with other pixels.
        let other = d.add_pixels(&Pixels { w, h, n: 3, data: vec![10; (w * h * 3) as usize] });
        let o = (*d.get(other)).clone();
        d.set(pic, o);
        let b = Painter::new().whole(&d, page, 0.5, &Default::default());
        assert_ne!(a.rgba, b.rgba);
        assert!(b.rgba[0] < 20 && b.rgba[1] < 20);
        assert!(held() > one);
        drop(d);
        assert_eq!(held(), 0);
    }

    /// For dark pages photos are drawn with light and dark swapped, so that swapping the whole page
    /// gives them back. Pictures that are mostly paper, or as large as the page, are left alone.
    #[test]
    fn photos_for_dark_pages() {
        let mut d = Doc::blank();
        let paint = crate::render::Paint { keep_photos: true, ..Default::default() };
        for (color, wide, want) in [([200u8, 60, 20], 200., [235, 95, 55]), ([205, 222, 232], 200., [23, 40, 50]), ([250; 3], 200., [250; 3]), ([200, 60, 20], 60., [200, 60, 20])] {
            let pic = d.add_pixels(&Pixels { w: 60, h: 40, n: 3, data: color.repeat(2400) });
            let page = page_of(&mut d, &Pic { id: pic, w: 60, h: 40, dpi: None, m: Affine::IDENTITY });
            d.edit(page, |x| {
                x.set("MediaBox", kurbo::Rect::new(0., 0., wide, wide));
            });
            let t = Painter::new().whole(&d, page, 1., &paint);
            let i = ((wide as usize - 20) * t.w + 30) * 4;
            assert_eq!(t.rgba[i..i + 3], want, "{color:?} on a page of {wide}");
        }
    }

    #[test]
    fn two_tones() {
        // A black ring on white, and a page full of small letters' worth of dots.
        let (w, h) = (199u32, 120u32);
        let on = |x: u32, y: u32| {
            let r = ((x as f32 - 99.).powi(2) + (y as f32 - 60.).powi(2)).sqrt();
            (40. ..50.).contains(&r) || (x * 7 + y * 13) % 31 == 0
        };
        let data: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| if on(x, y) { 0 } else { 255 })).collect();
        let p = Pixels { w, h, n: 1, data };
        let mut d = Doc::blank();
        let id = d.add_two_tones(&p);
        assert!(d.get(id).as_stream().unwrap().data.len() < 3000);
        assert_eq!(gray(&Painter::new().image(&d, id).unwrap()).data, p.data);
    }

    #[test]
    fn png_and_pixels() {
        // Red left, blue right, with a see-through corner in the second.
        for n in [3usize, 4] {
            let (w, h) = (40u32, 30u32);
            let mut data = vec![];
            for y in 0..h {
                for x in 0..w {
                    data.extend(if x < 20 { [255, 0, 0] } else { [0, 0, 255] });
                    if n == 4 {
                        data.push(if y < 10 { 0 } else { 255 });
                    }
                }
            }
            let png = to_png(&Pixels { w, h, n, data });
            let mut d = Doc::blank();
            let p = d.add_picture(&png).unwrap();
            assert_eq!((p.w, p.h), (w, h));
            let id = page_of(&mut d, &p);
            assert_eq!(dot(&d, id, 5, 20), [255, 0, 0]);
            assert_eq!(dot(&d, id, 35, 20), [0, 0, 255]);
            assert_eq!(dot(&d, id, 5, 4), if n == 4 { [255; 3] } else { [255, 0, 0] });
        }
    }

    #[test]
    fn turned_photo() {
        // Dark at the top of the stored picture; the mark says it was taken on its side.
        let (w, h) = (64u32, 32u32);
        let data: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |_| if y < 16 { 20 } else { 230 })).collect();
        let j = to_jpeg(&Pixels { w, h, n: 1, data }, 95);
        for (o, dark_at) in [(1u8, (32, 4)), (3, (32, 28)), (6, (28, 32)), (8, (4, 32))] {
            let mut e = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
            e.extend([o, 0, 0, 0, 0, 0, 0, 0]);
            let mut f = vec![0xff, 0xd8, 0xff, 0xe1];
            f.extend(((e.len() + 2) as u16).to_be_bytes());
            f.extend(&e);
            f.extend(&j[2..]);
            let mut d = Doc::blank();
            let p = d.add_picture(&f).unwrap();
            assert_eq!((p.w, p.h), if o > 4 { (32, 64) } else { (64, 32) });
            let id = page_of(&mut d, &p);
            assert!(dot(&d, id, dark_at.0, dark_at.1)[0] < 60, "orientation {o}");
        }
    }

    #[test]
    fn smaller() {
        let p = Pixels { w: 4, h: 2, n: 1, data: vec![0, 100, 200, 100, 0, 100, 200, 100] };
        assert_eq!(shrink(&p, 2, 1).data, vec![50, 150]);
    }
}
