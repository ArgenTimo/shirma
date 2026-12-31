//! Comb fields: one letter to a box on the sheet, one word in the document.

use crate::blocks::Block;
use crate::layout::Row;
use crate::pdf::Glyph;
use crate::regions::{Job, Region};
use crate::scene;

pub(crate) fn build(job: &Job) -> Option<Vec<Block>> {
    let largest = job.region.glyphs.iter().map(|i| job.page.glyphs[*i].size).fold(0.0, f32::max);
    // The numbers in the corners of a crossword are no letters of its words.
    let number = |i: &&usize| {
        let g = &job.page.glyphs[**i];
        g.ch.is_ascii_digit() && g.size < 0.7 * largest
    };
    let (numbers, letters): (Vec<&usize>, Vec<&usize>) = job.region.glyphs.iter().partition(number);
    let mut glyphs: Vec<Glyph> = letters.into_iter().map(|i| job.page.glyphs[*i].clone()).collect();
    glyphs.sort_by(|a, b| a.left.total_cmp(&b.left));
    // Everything in the field is one line, however many boxes are empty between its words.
    let rows = crate::layout::rows(&glyphs);
    let first = rows.first()?;
    if rows.iter().any(|r| (r.base - first.base).abs() > 0.4 * r.size) {
        return None;
    }
    let row = Row {
        rect: rows.iter().map(|r| r.rect).reduce(|a, b| a.union(&b))?,
        letters: (0..glyphs.len()).collect(),
        ..first.clone()
    };
    let text = scene::spaced(row, &glyphs)?;
    let mut out = scene::build(&Job {
        region: &Region { glyphs: numbers.into_iter().copied().collect(), ..job.region.clone() },
        ..*job
    })?;
    out.push(Block::Frame(text));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::Rect;
    use crate::regions::Kind;
    use crate::regions::tests::{put, sheet};

    #[test]
    fn a_name_in_boxes_is_one_paragraph() {
        let mut p = sheet();
        for (n, ch) in "ЛИСИЦЫН  ОЛЕГ".chars().enumerate().filter(|(_, c)| *c != ' ') {
            put(&mut p, 104.0 + 14.0 * n as f32, 111.0, &ch.to_string());
        }
        let region = Region {
            kind: Kind::Comb,
            rect: Rect { left: 100.0, top: 100.0, right: 380.0, bottom: 114.0 },
            glyphs: (0..p.glyphs.len()).collect(),
            loose: Vec::new(),
            art: Vec::new(),
            lines: Vec::new(),
            fills: Vec::new(),
        };
        let blocks = build(&Job { page: &p, region: &region, words: &std::rc::Rc::default() }).unwrap();
        let [Block::Frame(f)] = blocks.as_slice() else { panic!() };
        let [Block::Para(para)] = f.blocks.as_slice() else { panic!() };
        assert_eq!(para.runs.iter().map(|r| r.text.as_str()).collect::<String>(), "ЛИСИЦЫН ОЛЕГ");
        assert!((para.runs[0].style.spacing - 9.0).abs() < 0.1);
    }

    #[test]
    fn wide_letters_that_nearly_touch_are_one_word_too() {
        let mut p = sheet();
        for (n, ch) in "САРДИНСКИЙ  ОЛЕГ".chars().enumerate().filter(|(_, c)| *c != ' ') {
            put(&mut p, 104.0 + 11.3 * n as f32, 111.0, &ch.to_string());
        }
        p.glyphs.iter_mut().for_each(|g| g.right = g.left + 10.5);
        let mut region = Region::new(Kind::Comb, Rect { left: 100.0, top: 100.0, right: 380.0, bottom: 114.0 });
        region.glyphs = (0..p.glyphs.len()).collect();
        let blocks = build(&Job { page: &p, region: &region, words: &std::rc::Rc::default() }).unwrap();
        let [Block::Frame(f)] = blocks.as_slice() else { panic!() };
        let [Block::Para(para)] = f.blocks.as_slice() else { panic!() };
        assert_eq!(para.runs.iter().map(|r| r.text.as_str()).collect::<String>(), "САРДИНСКИЙ ОЛЕГ");
    }
}
