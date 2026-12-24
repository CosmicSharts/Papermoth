//! Putting lines into the order in which people read them. The system's readers give them roughly from
//! top to bottom, which mixes up columns.

use super::{Area, Line};

/// Sort the lines. The page is cut along its widest gaps, again and again.
pub(super) fn sorted(lines: Vec<Line>) -> Vec<Line> {
    let mut heights: Vec<f32> = lines.iter().map(|l| l.area.bottom - l.area.top).collect();
    heights.sort_by(f32::total_cmp);
    let Some(tall) = heights.get(heights.len() / 2).copied() else { return lines };
    let letters = |rtl: bool| lines.iter().filter(|l| l.right_to_left == rtl).map(|l| l.area.right - l.area.left).sum::<f32>();
    let rtl = letters(true) > letters(false);
    let areas: Vec<(Area, usize)> = lines.iter().map(|l| (l.area, l.words.len())).collect();
    let mut order = vec![];
    cut((0..lines.len()).collect(), &areas, tall, rtl, &mut order);
    let mut lines: Vec<Option<Line>> = lines.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| lines[i].take()).collect()
}

/// The middle of the widest gap between these spans, if there is one of this width.
fn gap(v: &[usize], least: f32, span: impl Fn(usize) -> (f32, f32)) -> Option<f32> {
    let mut s: Vec<(f32, f32)> = v.iter().map(|i| span(*i)).collect();
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = s.first()?.1;
    let mut best: Option<(f32, f32)> = None;
    for (a, b) in s {
        if a - end > least && best.is_none_or(|o| a - end > o.0) {
            best = Some((a - end, (a + end) / 2.));
        }
        end = end.max(b);
    }
    best.map(|b| b.1)
}

fn cut(v: Vec<usize>, l: &[(Area, usize)], tall: f32, rtl: bool, out: &mut Vec<usize>) {
    if v.len() < 2 {
        out.extend(v);
        return;
    }
    if let Some(x) = gap(&v, tall * 1.2, |i| (l[i].0.left, l[i].0.right)) {
        let (a, b): (Vec<usize>, Vec<usize>) = v.iter().partition(|i| l[**i].0.left < x);
        if table(&a, &b, l) {
            rows(v, l, rtl, out);
        } else {
            let (a, b) = if rtl { (b, a) } else { (a, b) };
            cut(a, l, tall, rtl, out);
            cut(b, l, tall, rtl, out);
        }
        return;
    }
    if let Some(y) = gap(&v, tall * 0.05, |i| (l[i].0.top, l[i].0.bottom)) {
        let (a, b): (Vec<usize>, Vec<usize>) = v.iter().partition(|i| l[**i].0.top < y);
        cut(a, l, tall, rtl, out);
        cut(b, l, tall, rtl, out);
        return;
    }
    rows(v, l, rtl, out);
}

/// Whether two halves belong together row by row, and are not two columns of running text.
fn table(a: &[usize], b: &[usize], l: &[(Area, usize)]) -> bool {
    let words = |v: &[usize]| v.iter().map(|i| l[*i].1).sum::<usize>() as f32 / v.len().max(1) as f32;
    if a.len() > 2 && b.len() > 2 && words(a) > 3.4 && words(b) > 3.4 {
        return false;
    }
    let (few, many) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let level = |i: usize, j: usize| {
        let (p, q) = (&l[i].0, &l[j].0);
        p.bottom.min(q.bottom) - p.top.max(q.top) > 0.5 * (p.bottom - p.top).min(q.bottom - q.top)
    };
    few.iter().filter(|i| many.iter().any(|j| level(**i, *j))).count() * 10 >= few.len() * 7
}

/// One row after the other.
fn rows(mut v: Vec<usize>, l: &[(Area, usize)], rtl: bool, out: &mut Vec<usize>) {
    let middle = |i: usize| (l[i].0.top + l[i].0.bottom) / 2.;
    v.sort_by(|a, b| middle(*a).total_cmp(&middle(*b)));
    let mut from = 0;
    while from < v.len() {
        let first = &l[v[from]].0;
        let limit = first.top + (first.bottom - first.top) * 0.85;
        let to = from + 1 + v[from + 1..].iter().take_while(|i| middle(**i) < limit).count();
        v[from..to].sort_by(|a, b| if rtl { l[*b].0.right.total_cmp(&l[*a].0.right) } else { l[*a].0.left.total_cmp(&l[*b].0.left) });
        from = to;
    }
    out.extend(v);
}

#[cfg(test)]
mod tests {
    use super::super::Word;
    use super::*;

    fn line(text: &str, left: f32, top: f32, wide: f32, rtl: bool) -> Line {
        let area = Area { left, top, right: left + wide, bottom: top + 10. };
        let words = text.split(' ').map(|t| Word { text: t.into(), area, certainty: 1. }).collect();
        Line { words, area, certainty: 1., right_to_left: rtl }
    }
    fn texts(l: Vec<Line>) -> Vec<String> {
        sorted(l).iter().map(|l| l.text()).collect()
    }

    #[test]
    fn columns_one_after_the_other() {
        let long = "words that run on and on";
        let mut v = vec![line("Headline", 0., 0., 300., false)];
        for i in 0..5 {
            v.push(line(&format!("b{i} {long}"), 160., 30. + i as f32 * 12., 140., false));
            v.push(line(&format!("a{i} {long}"), 0., 30. + i as f32 * 12., 140., false));
        }
        let t: Vec<String> = texts(v).iter().map(|t| t.split(' ').next().unwrap_or("").to_string()).collect();
        assert_eq!(t, ["Headline", "a0", "a1", "a2", "a3", "a4", "b0", "b1", "b2", "b3", "b4"]);
    }

    #[test]
    fn tables_row_by_row() {
        let mut v = vec![];
        for (i, (a, b)) in [("Desk lamp", "57.60"), ("Stapler", "11.55"), ("Paper clips", "98.70")].into_iter().enumerate() {
            v.push(line(b, 250., i as f32 * 20. + 1., 30., false));
            v.push(line(a, 0., i as f32 * 20., 80., false));
        }
        assert_eq!(texts(v), ["Desk lamp", "57.60", "Stapler", "11.55", "Paper clips", "98.70"]);
    }

    #[test]
    fn arabic_columns_start_on_the_right() {
        let long = "كلمات كثيرة تجري على السطر حتى آخره";
        let mut v = vec![];
        for i in 0..4 {
            v.push(line(&format!("{i} {long}"), 0., i as f32 * 12., 140., true));
            v.push(line(&format!("{} {long}", i + 10), 160., i as f32 * 12., 140., true));
        }
        let t: Vec<String> = texts(v).iter().map(|t| t.split(' ').next().unwrap_or("").to_string()).collect();
        assert_eq!(t, ["10", "11", "12", "13", "0", "1", "2", "3"]);
    }
}
