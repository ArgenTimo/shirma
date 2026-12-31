//! Does what was built hold every letter of its source? A letter lost between two modules would be lost silently.

use crate::blocks::{Block, Place};
use crate::pdf::Page;
use crate::regions::{Job, Region};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// Letters were lost or doubled.
    Letters,
}

/// Does everything stand at a place of its own? Then the sheet stays one sheet, whatever font Word takes.
pub(crate) fn is_anchored(blocks: &[Block]) -> bool {
    blocks.iter().all(|b| match b {
        Block::Frame(_) => true,
        Block::Table(t) => t.on_page.is_some(),
        Block::Picture(p) => matches!(p.place, Place::OnPage { .. }),
        Block::Para(_) => false,
    })
}

/// So many of each letter.
type Count = BTreeMap<char, i32>;

/// One region against its blocks.
pub(crate) fn check(job: &Job, blocks: &[Block]) -> Result<(), Fault> {
    let mut count = Count::new();
    source(job.page, job.region, &mut count);
    written(blocks, &mut count);
    even(&count)
}

/// A whole page against its blocks.
pub(crate) fn whole(page: &Page, plan: &[Region], blocks: &[Block]) -> Result<(), Fault> {
    let mut count = Count::new();
    plan.iter().for_each(|r| source(page, r, &mut count));
    written(blocks, &mut count);
    // A cross or a tick in a box becomes the sign of a ticked box.
    "xXхХvV".chars().for_each(|c| {
        count.remove(&c);
    });
    even(&count)
}

fn even(count: &Count) -> Result<(), Fault> {
    if count.values().all(|n| *n == 0) { Ok(()) } else { Err(Fault::Letters) }
}

/// Only letters and digits: hyphens go when a word is joined, and signs may be drawn.
fn source(page: &Page, r: &Region, count: &mut Count) {
    let upright = r.glyphs.iter().map(|i| page.glyphs[*i].ch);
    let all = upright.chain(r.loose.iter().map(|i| page.loose[*i].ch));
    all.filter(|c| c.is_alphanumeric()).for_each(|c| *count.entry(c).or_default() += 1);
}

fn written(blocks: &[Block], count: &mut Count) {
    for b in blocks {
        match b {
            Block::Para(p) => {
                let letters = p.runs.iter().flat_map(|r| r.text.chars()).filter(|c| c.is_alphanumeric());
                letters.for_each(|c| *count.entry(c).or_default() -= 1);
            }
            Block::Table(t) => t.rows.iter().flatten().for_each(|c| written(&c.blocks, count)),
            Block::Frame(f) => written(&f.blocks, count),
            Block::Picture(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{Para, Run};
    use crate::pdf::Rect;
    use crate::regions::Kind;
    use crate::regions::tests::{put, sheet, slant};

    #[test]
    fn a_lost_and_a_doubled_letter_are_noticed() {
        let mut page = sheet();
        put(&mut page, 50.0, 50.0, "Акт от");
        slant(&mut page, [50.0, 90.0], 90.0, "12 мая");
        let mut region = Region::new(Kind::Scene, Rect::default());
        region.glyphs = (0..page.glyphs.len()).collect();
        region.loose = (0..page.loose.len()).collect();
        let job = Job { page: &page, region: &region, words: &std::rc::Rc::default() };
        let of = |text: &str| {
            let runs = vec![Run { text: text.into(), ..Run::default() }];
            check(&job, &[Block::Para(Para { runs, ..Para::default() })])
        };
        assert_eq!(of("12 мая — Акт от"), Ok(()));
        assert_eq!(of("12 мая Акт о"), Err(Fault::Letters));
        assert_eq!(of("12 мая Акт отт"), Err(Fault::Letters));
    }
}
