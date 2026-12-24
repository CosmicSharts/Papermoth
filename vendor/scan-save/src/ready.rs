//! A page picture, packed once and for all: what is shown is what goes into the file.

use fax::{Color, VecWriter, decoder, encoder::Encoder};
use scan_engine::{Picture, Trouble};

#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub width: u32,
    pub height: u32,
    pub dpi: f32,
    pub colour: bool,
    pub(crate) pack: Pack,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Pack {
    Jpeg(Vec<u8>),
    /// Pure black and white, packed the way fax machines do it (Group 4). Nothing is lost.
    Fax(Vec<u8>),
}

impl Ready {
    /// Pictures that hold only pure black and white keep every pixel. Others become a JPEG of this
    /// quality, 1 to 100; 75 is good for pages.
    pub fn new(p: &Picture, quality: u8) -> Self {
        let two = !p.colour && p.width < 65_000 && p.height < 65_000 && p.pixels.iter().all(|v| matches!(v, 0 | 255));
        let pack = if two { Pack::Fax(fax(p)) } else { Pack::Jpeg(p.to_jpeg(quality)) };
        Self { width: p.width, height: p.height, dpi: p.dpi, colour: p.colour, pack }
    }

    /// Unpacked, for showing and reading.
    pub fn picture(&self) -> Result<Picture, Trouble> {
        match &self.pack {
            Pack::Jpeg(f) => {
                let mut p = Picture::open(f)?;
                p.dpi = self.dpi;
                Ok(p)
            }
            Pack::Fax(f) => {
                let mut p = Picture::filled(self.width, self.height, false, self.dpi, 255);
                let (w, mut y) = (self.width as usize, 0);
                let done = decoder::decode_g4(f.iter().copied(), self.width as u16, Some(self.height as u16), |line| {
                    if let Some(row) = p.pixels.get_mut(y * w..(y + 1) * w) {
                        row.iter_mut().zip(decoder::pels(line, w as u16)).for_each(|(o, c)| *o = if c == Color::Black { 0 } else { 255 });
                    }
                    y += 1;
                });
                done.map(|_| p).ok_or(Trouble::NotAPicture(String::new()))
            }
        }
    }

    /// As a picture file of its own, and the ending of its name.
    pub fn file(&self) -> Result<(Vec<u8>, &'static str), Trouble> {
        match &self.pack {
            Pack::Jpeg(f) => Ok((f.clone(), "jpg")),
            Pack::Fax(_) => Ok((self.picture()?.to_png(), "png")),
        }
    }

    /// Bytes it takes.
    pub fn size(&self) -> usize {
        match &self.pack {
            Pack::Jpeg(f) | Pack::Fax(f) => f.len(),
        }
    }
}

fn fax(p: &Picture) -> Vec<u8> {
    let mut e = Encoder::new(VecWriter::new());
    for y in 0..p.height {
        let _ = e.encode_line(p.row(y).iter().map(|v| if *v == 0 { Color::Black } else { Color::White }), p.width as u16);
    }
    match e.finish() {
        Ok(w) => w.finish(),
        Err(e) => match e {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_and_white_comes_back_the_same() {
        let mut p = Picture::filled(803, 611, false, 300., 255);
        for (i, v) in p.pixels.iter_mut().enumerate() {
            let (x, y) = (i % 803, i / 803);
            if (x / 7 + y / 11) % 5 == 0 || (x * y) % 97 == 0 {
                *v = 0;
            }
        }
        let r = Ready::new(&p, 75);
        assert!(matches!(r.pack, Pack::Fax(_)));
        assert!(r.picture().unwrap() == p);
        let (f, ending) = r.file().unwrap();
        let q = Picture::open(&f).unwrap();
        assert!(ending == "png" && q.pixels == p.pixels && (q.dpi - 300.).abs() < 0.01);
    }

    #[test]
    fn pictures_are_packed_once() {
        let mut p = Picture::filled(200, 100, true, 240., 180);
        p.pixels[3000..3300].fill(20);
        let r = Ready::new(&p, 75);
        let q = r.picture().unwrap();
        assert_eq!((q.width, q.height, q.dpi, q.colour, r.file().unwrap().1), (200, 100, 240., true, "jpg"));
        assert_eq!(r.size(), r.file().unwrap().0.len());
    }
}
