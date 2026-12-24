//! The text reader that comes with Windows 10 and 11. Which languages it knows depends on the languages
//! that are set up on the computer.

use super::{Area, Line, Word, right_to_left};
use crate::{Cancel, Picture, Trouble, parallel};
use std::time::Duration;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::HSTRING;
use windows_future::AsyncStatus;

fn cannot(e: windows::core::Error) -> Trouble {
    Trouble::CannotRead(e.message())
}

/// The names Windows has for its languages, such as "en-GB".
fn names() -> Result<Vec<String>, Trouble> {
    let list = OcrEngine::AvailableRecognizerLanguages().map_err(cannot)?;
    let n = list.Size().map_err(cannot)?;
    Ok((0..n).filter_map(|i| list.GetAt(i).ok()?.LanguageTag().ok()).map(|t| t.to_string()).collect())
}

fn short(name: &str) -> &str {
    name.split('-').next().unwrap_or(name)
}

pub(super) fn languages() -> Result<Vec<String>, Trouble> {
    let mut v: Vec<String> = names()?.iter().map(|n| short(n).to_string()).collect();
    v.sort();
    v.dedup();
    Ok(v)
}

pub(super) fn read(p: &Picture, codes: &[String], cancel: &Cancel) -> Result<Vec<Line>, Trouble> {
    let have = names()?;
    let mine: Vec<&String> = codes.iter().filter_map(|c| have.iter().find(|h| short(h) == c)).collect();
    if mine.is_empty() {
        return Err(Trouble::CannotRead("Windows has no text reader for these languages. Add the language in the Windows settings, under Time and language".into()));
    }
    // It takes pictures up to a certain size only.
    let most = OcrEngine::MaxImageDimension().unwrap_or(2600).max(100);
    let step = p.width.max(p.height).div_ceil(most).max(1);
    let small = crate::clean::map::shrink(p, step as usize);
    let writer = DataWriter::new().map_err(cannot)?;
    writer.WriteBytes(&small.pixels).map_err(cannot)?;
    let buffer = writer.DetachBuffer().map_err(cannot)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Gray8, small.width as i32, small.height as i32).map_err(cannot)?;
    // Each language has its own reader. They all read the page, then the best line wins at each place.
    let all = parallel::map(mine.len(), |i| one(&bitmap, mine[i], step as f32, cancel));
    let mut lists = vec![];
    for a in all {
        lists.push(a?);
    }
    Ok(super::best(lists))
}

fn one(bitmap: &SoftwareBitmap, language: &str, scale: f32, cancel: &Cancel) -> Result<Vec<Line>, Trouble> {
    let language = Language::CreateLanguage(&HSTRING::from(language)).map_err(cannot)?;
    let engine = OcrEngine::TryCreateFromLanguage(&language).map_err(cannot)?;
    let work = engine.RecognizeAsync(bitmap).map_err(cannot)?;
    while work.Status().map_err(cannot)? == AsyncStatus::Started {
        if cancel.sleep(Duration::from_millis(10)).is_err() {
            let _ = work.Cancel();
            return Err(Trouble::Cancelled);
        }
    }
    let result = work.GetResults().map_err(cannot)?;
    let lines = result.Lines().map_err(cannot)?;
    let mut out = vec![];
    for i in 0..lines.Size().map_err(cannot)? {
        let words = lines.GetAt(i).and_then(|l| l.Words()).map_err(cannot)?;
        let mut line = Line { certainty: 1., ..Default::default() };
        for k in 0..words.Size().map_err(cannot)? {
            let w = words.GetAt(k).map_err(cannot)?;
            let (text, r) = (w.Text().map_err(cannot)?.to_string(), w.BoundingRect().map_err(cannot)?);
            let area = Area { left: r.X * scale, top: r.Y * scale, right: (r.X + r.Width) * scale, bottom: (r.Y + r.Height) * scale };
            // Windows does not say how certain it is.
            line.words.push(Word { text, area, certainty: 1. });
        }
        let Some(first) = line.words.first() else { continue };
        line.area = line.words.iter().fold(first.area, |a, w| a.with(&w.area));
        line.right_to_left = right_to_left(&line.text());
        out.push(line);
    }
    Ok(out)
}
