//! Listings of a program on a hard page: a grid of lines with numbers, code and remarks beside each other.
//!
//! Every column is one box with a paragraph for every line of the grid, empty ones too, so that all columns keep step.

use crate::blocks::{Align, Block, Frame, Para, Pitch};
use crate::fonts;
use crate::layout;
use crate::pdf::{Glyph, Rect};

/// Fonts in which all letters are equally wide.
const EVEN: [&str; 3] = ["Lucida Console", "Consolas", "Courier New"];
/// Fewer lines are a caption.
const LEAST: usize = 4;

/// Whether the text stands still when another font takes the place of this one.
pub(crate) fn is_even(font: &str) -> bool {
    EVEN.contains(&font)
}

/// The columns of all listings, and the letters that are left. Without a clear grid all letters are left.
pub(crate) fn take(glyphs: Vec<Glyph>) -> (Vec<Frame>, Vec<Glyph>) {
    let (own, mut rest): (Vec<Glyph>, Vec<Glyph>) = glyphs.into_iter().partition(|g| is_even(g.font));
    let mut frames = Vec::new();
    // A table beside the listing or a line far above it is not a part of its grid.
    let beside = apart(own, |g| (g.left, g.right), 10.0);
    for part in beside.into_iter().flat_map(|p| apart(p, |g| (g.base - g.size, g.base), 1.5)) {
        match columns(&part) {
            Some(found) => frames.extend(found),
            None => rest.extend(part),
        }
    }
    // As they were: the order says what was written one after another.
    rest.sort_by_key(|g| g.order);
    (frames, rest)
}

/// Cuts where nothing stands over a stretch of so many letter sizes.
fn apart(mut own: Vec<Glyph>, along: impl Fn(&Glyph) -> (f32, f32), room: f32) -> Vec<Vec<Glyph>> {
    own.sort_by(|a, b| along(a).0.total_cmp(&along(b).0));
    let mut out: Vec<Vec<Glyph>> = Vec::new();
    let mut end = f32::MIN;
    for g in own {
        let (from, to) = along(&g);
        match out.last_mut().filter(|_| from - end < room * g.size) {
            Some(part) => part.push(g),
            None => out.push(vec![g]),
        }
        end = end.max(to);
    }
    out
}

fn columns(own: &[Glyph]) -> Option<Vec<Frame>> {
    // Numbers, code and remarks differ in colour.
    let mut groups: Vec<Vec<Glyph>> = Vec::new();
    for g in own {
        match groups.iter_mut().find(|o| o[0].color == g.color) {
            Some(o) => o.push(g.clone()),
            None => groups.push(vec![g.clone()]),
        }
    }
    let lines = lines(own);
    let pitch = pitch(&lines)?;
    // Signs of one colour far from each other are cells of a table.
    let cells = |w: &[&Glyph]| w[0].color == w[1].color && w[1].left - w[0].right > 2.5 * w[1].size;
    if lines.iter().any(|l| l.windows(2).any(cells)) {
        return None;
    }
    // A coloured word inside a line belongs to that line: then the colours are no columns.
    for line in &lines {
        for w in line.windows(2).filter(|w| w[0].color != w[1].color) {
            let numbers = line.iter().filter(|g| g.color == w[0].color).all(|g| g.ch.is_ascii_digit());
            let room = w[1].left - w[0].right;
            let again = line.iter().filter(|g| g.left > w[1].left).any(|g| g.color == w[0].color);
            if again || room < if numbers { 0.5 } else { 1.5 } * w[1].size {
                return None;
            }
        }
    }
    groups.iter().map(|g| column(g, pitch)).collect()
}

/// Letters from left to right, line by line.
fn lines(glyphs: &[Glyph]) -> Vec<Vec<&Glyph>> {
    let mut all: Vec<&Glyph> = glyphs.iter().collect();
    all.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut out: Vec<Vec<&Glyph>> = Vec::new();
    for g in all {
        match out.last_mut().filter(|l| g.base - l[0].base < 0.4 * g.size) {
            Some(l) => l.push(g),
            None => out.push(vec![g]),
        }
    }
    out.iter_mut().for_each(|l| l.sort_by(|a, b| a.left.total_cmp(&b.left)));
    out
}

/// The distance of the lines, if it is the same everywhere.
fn pitch(lines: &[Vec<&Glyph>]) -> Option<f32> {
    let (first, last) = (lines.first()?[0], lines.last()?[0]);
    let steps: Vec<f32> = lines.windows(2).map(|w| w[1][0].base - w[0][0].base).collect();
    let least = steps.iter().copied().fold(f32::MAX, f32::min);
    if lines.len() < LEAST || least < 0.9 * first.size || least > 2.5 * first.size {
        return None;
    }
    let count = ((last.base - first.base) / least).round();
    let pitch = (last.base - first.base) / count.max(1.0);
    let even = lines.iter().all(|l| {
        let at = (l[0].base - first.base) / pitch;
        (at - at.round()).abs() < 0.1
    });
    // A listing has hardly any empty lines.
    (even && count < 2.0 * lines.len() as f32).then_some(pitch)
}

fn column(own: &[Glyph], pitch: f32) -> Option<Frame> {
    let lines = lines(own);
    let left = own.iter().map(|g| g.left).fold(f32::MAX, f32::min);
    let right = own.iter().map(|g| g.right).fold(f32::MIN, f32::max);
    let first = *lines.first()?.first()?;
    let mut blocks: Vec<Block> = Vec::new();
    for line in &lines {
        let at = ((line[0].base - first.base) / pitch).round().max(0.0) as usize;
        while blocks.len() < at {
            blocks.push(Block::Para(Para { pitch: Pitch::Exact(pitch), ..Para::default() }));
        }
        let letters: Vec<Glyph> = line.iter().map(|g| (*g).clone()).collect();
        let mut runs = Vec::new();
        // Wide room inside a line stays inside the line.
        for row in layout::rows(&letters) {
            if !runs.is_empty() {
                let mut last: crate::blocks::Run = runs.last().cloned()?;
                last.text = " ".into();
                runs.push(last);
            }
            runs.extend(row.runs);
        }
        let indent = line[0].left - left;
        blocks.push(Block::Para(Para {
            runs,
            align: Align::Left,
            left: indent,
            pitch: Pitch::Exact(pitch),
            ..Para::default()
        }));
    }
    let below = fonts::line(first.font).1 * first.size;
    let top = first.base - (pitch - below);
    let rect = Rect {
        left,
        right: right + 0.1 * (right - left) + 2.0,
        top,
        bottom: top + pitch * blocks.len() as f32 + 0.3 * first.size,
    };
    Some(Frame { rect, blocks, ..Frame::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(out: &mut Vec<Glyph>, left: f32, base: f32, color: u8, text: &str) {
        let mut gap = false;
        for (n, ch) in text.chars().enumerate() {
            if ch == ' ' {
                gap = true;
                continue;
            }
            let left = left + 4.0 * n as f32;
            let color = Some([color, 0, 0]);
            let order = out.len() as u32 + 1;
            let font = "Lucida Console";
            out.push(Glyph {
                ch,
                left,
                right: left + 4.0,
                base,
                size: 6.5,
                font,
                gap,
                color,
                order,
                stretch: 1.0,
                ..Glyph::default()
            });
            gap = false;
        }
    }

    fn text(f: &Frame) -> Vec<(String, f32)> {
        let one = |b: &Block| match b {
            Block::Para(p) => (p.runs.iter().map(|r| r.text.as_str()).collect(), p.left),
            _ => (String::new(), -1.0),
        };
        f.blocks.iter().map(one).collect()
    }

    fn sample() -> Vec<Glyph> {
        let mut all = Vec::new();
        for (n, (at, code)) in [(0, "BEGIN"), (2, "IF a THEN"), (4, "WAIT 3s;"), (0, "END.")].iter().enumerate() {
            let base = 100.0 + 9.6 * n as f32;
            write(&mut all, 40.0, base - 0.2, 150, &format!("{}", 10 * (n + 1)));
            write(&mut all, 60.0 + 4.0 * *at as f32, base, 20, code);
        }
        write(&mut all, 160.0, 119.2, 90, "(* slow *)");
        write(&mut all, 160.0, 100.0, 90, "// go");
        all
    }

    #[test]
    fn the_columns_of_a_listing_keep_step() {
        let (frames, rest) = take(sample());
        assert!(rest.is_empty());
        assert_eq!(frames.len(), 3);
        let of = |n: usize| text(&frames[n]);
        assert_eq!(of(0).iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["10", "20", "30", "40"]);
        assert_eq!(of(1)[1..3], [("IF a THEN".to_string(), 8.0), ("WAIT 3s;".to_string(), 16.0)]);
        assert_eq!(of(2).iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["// go", "", "(* slow *)"]);
    }

    #[test]
    fn a_table_beside_a_listing_stays_a_table() {
        let mut all = sample();
        let listing = all.len();
        for n in 0..5 {
            write(&mut all, 300.0, 98.0 + 14.0 * n as f32, 20, "0");
            write(&mut all, 330.0, 98.0 + 14.0 * n as f32, 20, "1");
        }
        let table = all.len() - listing;
        let (frames, rest) = take(all);
        assert_eq!((frames.len(), rest.len()), (3, table));
    }

    #[test]
    fn a_coloured_word_is_not_torn_out_of_its_line() {
        let mut all = Vec::new();
        for n in 0..5 {
            write(&mut all, 40.0, 100.0 + 9.6 * n as f32, 20, "let a");
            write(&mut all, 64.0, 100.0 + 9.6 * n as f32, 90, "= 5");
        }
        let count = all.len();
        let (frames, rest) = take(all);
        assert!(frames.is_empty() && rest.len() == count);
    }
}
