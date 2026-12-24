//! Tesseract, the text reader of most Linux systems, if it is installed. It runs as a program of its own:
//! the picture goes in, a table of words comes out.

#![cfg_attr(target_os = "macos", allow(dead_code))]

use super::{Area, Line, Word, right_to_left};
use crate::{Cancel, Picture, Trouble};
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Our two letters and the program's three.
const NAMES: [(&str, &str); 14] = [
    ("en", "eng"),
    ("ar", "ara"),
    ("fr", "fra"),
    ("de", "deu"),
    ("es", "spa"),
    ("it", "ita"),
    ("pt", "por"),
    ("nl", "nld"),
    ("ru", "rus"),
    ("tr", "tur"),
    ("fa", "fas"),
    ("ur", "urd"),
    ("hi", "hin"),
    ("pl", "pol"),
];

fn program() -> Command {
    // For tests: another program in its place.
    Command::new(std::env::var_os("PLATEN_TESSERACT").unwrap_or_else(|| "tesseract".into()))
}

fn missing() -> Trouble {
    Trouble::CannotRead("the program tesseract is not installed".into())
}

fn names() -> Result<Vec<String>, Trouble> {
    let out = program().arg("--list-langs").stdin(Stdio::null()).output().map_err(|_| missing())?;
    // Older versions print the list where errors go.
    let text = [out.stdout, out.stderr].concat();
    Ok(String::from_utf8_lossy(&text).lines().map(|l| l.trim().to_string()).collect())
}

pub(super) fn languages() -> Result<Vec<String>, Trouble> {
    let have = names()?;
    Ok(NAMES.iter().filter(|n| have.iter().any(|h| h == n.1)).map(|n| n.0.to_string()).collect())
}

/// Ends the program when we stop waiting for it.
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) fn read(p: &Picture, codes: &[String], cancel: &Cancel) -> Result<Vec<Line>, Trouble> {
    let have = names()?;
    let mine: Vec<&str> = codes.iter().filter_map(|c| NAMES.iter().find(|n| n.0 == c)).map(|n| n.1).filter(|n| have.iter().any(|h| h == n)).collect();
    if mine.is_empty() {
        return Err(Trouble::CannotRead("tesseract has no data for these languages".into()));
    }
    let grey = p.grey();
    // The simplest picture file there is: a short head and the pixels.
    let mut file = format!("P5\n{} {}\n255\n", grey.width, grey.height).into_bytes();
    file.extend_from_slice(&grey.pixels);
    let dpi = (p.dpi.round() as u32).clamp(70, 2400).to_string();
    let child = program()
        .args(["stdin", "stdout", "-l", &mine.join("+"), "--dpi", &dpi, "--psm", "3", "tsv"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| missing())?;
    let mut run = Running(child);
    let (input, output) = (run.0.stdin.take(), run.0.stdout.take());
    let writer = std::thread::spawn(move || {
        if let Some(mut i) = input {
            let _ = i.write_all(&file);
        }
    });
    let reader = std::thread::spawn(move || {
        let mut v = vec![];
        if let Some(mut o) = output {
            let _ = o.read_to_end(&mut v);
        }
        v
    });
    while !reader.is_finished() {
        cancel.sleep(Duration::from_millis(25))?;
    }
    let _ = writer.join();
    let text = reader.join().unwrap_or_default();
    match run.0.wait() {
        Ok(s) if s.success() => Ok(table(&String::from_utf8_lossy(&text))),
        _ => Err(Trouble::CannotRead("tesseract stopped with an error".into())),
    }
}

/// Read the table: level, page, block, paragraph, line, word, left, top, width, height, certainty, text.
fn table(t: &str) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![];
    let mut now = "";
    for row in t.lines() {
        let c: Vec<&str> = row.splitn(12, '\t').collect();
        if c.len() < 12 || c[0] != "5" || c[11].trim().is_empty() {
            continue;
        }
        let n = |i: usize| c[i].parse::<f32>().unwrap_or(0.);
        let area = Area { left: n(6), top: n(7), right: n(6) + n(8), bottom: n(7) + n(9) };
        let word = Word { text: c[11].trim().to_string(), area, certainty: (n(10) / 100.).clamp(0., 1.) };
        // The first five columns name the line.
        let end: usize = c[1..5].iter().map(|s| s.len() + 1).sum::<usize>() + c[0].len();
        let key = &row[..end];
        match lines.last_mut() {
            Some(l) if key == now => l.words.push(word),
            _ => {
                now = key;
                lines.push(Line { words: vec![word], ..Default::default() });
            }
        }
    }
    for l in &mut lines {
        l.area = l.words.iter().skip(1).fold(l.words[0].area, |a, w| a.with(&w.area));
        l.certainty = l.words.iter().map(|w| w.certainty).sum::<f32>() / l.words.len() as f32;
        l.right_to_left = right_to_left(&l.text());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_table() {
        let t = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
            4\t1\t1\t1\t1\t0\t10\t10\t200\t20\t-1\t\n\
            5\t1\t1\t1\t1\t1\t10\t10\t80\t20\t96.5\tDear\n\
            5\t1\t1\t1\t1\t2\t100\t12\t110\t20\t91.5\tMrs\n\
            5\t1\t1\t1\t2\t1\t10\t40\t80\t20\t50\tEaston\n\
            5\t1\t1\t1\t2\t2\t10\t40\t80\t20\t0\t \n";
        let l = table(t);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].text(), "Dear Mrs");
        assert_eq!(l[0].area, Area { left: 10., top: 10., right: 210., bottom: 32. });
        assert!((l[0].certainty - 0.94).abs() < 1e-4);
        assert_eq!(l[1].text(), "Easton");
    }
}
