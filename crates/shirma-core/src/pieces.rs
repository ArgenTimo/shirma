//! The text and the tables of a hard page, cut into pieces that stand at their places on the sheet.

use crate::blocks::{Block, Frame, Place};
use crate::layout::{self, Words};
use crate::pdf::{Art, Glyph, Page, Rect};
use crate::regions::{Job, Kind, Region, cut, grown};
use crate::scene;
use std::rc::Rc;

/// More room than this between two lines, and a new piece begins.
const GAP: f32 = 14.0;

/// Text or a table at its place.
pub(crate) struct Piece {
    /// For a text: down to the end of the sheet, so that a longer translation is seen.
    pub rect: Rect,
    /// A single table, if `is_table`.
    pub blocks: Vec<Block>,
    pub is_table: bool,
}

/// Everything on the page that no other region has.
pub(crate) fn flow(job: &Job) -> Vec<Block> {
    let mut page = cut(job.page, job.region);
    trim(&mut page);
    let mut out = ground(job, &mut page);
    let (floats, pieces) = pieces(&page, job.words);
    out.extend(floats);
    for p in pieces {
        if p.is_table {
            out.extend(p.blocks);
        } else {
            out.push(Block::Frame(Frame { rect: p.rect, wrap: true, blocks: p.blocks, ..Frame::default() }));
        }
    }
    out
}

/// The coloured cells of one row may be of slightly different heights, and the table ends where most of them do. The
/// higher ones end there too: a ground that reaches out of its table is the ground of no cell.
fn trim(page: &mut Page) {
    const LITTLE: f32 = 4.0;
    let tables = layout::lattices(page);
    for t in tables.iter().filter(|l| l.cells.len() > 1).map(|l| l.rect) {
        let out = |bottom: f32| bottom > t.bottom + 0.1 && bottom < t.bottom + LITTLE;
        let own = |r: &Rect| r.left > t.left - 1.5 && r.right < t.right + 1.5 && r.top < t.bottom - LITTLE;
        let high: Vec<Rect> = page.fills.iter().map(|f| f.0).filter(|f| own(f) && out(f.bottom)).collect();
        let edge = |l: &Rect| {
            let on = |f: &&Rect| (l.bottom - f.bottom).abs() < 0.3 && l.left > f.left - 1.0 && l.right < f.right + 1.0;
            high.iter().any(|f| on(&f))
        };
        for l in page.lines.iter_mut().filter(|l| edge(l)) {
            (l.top, l.bottom) = (l.top.min(t.bottom), t.bottom);
        }
        for f in page.fills.iter_mut().filter(|f| high.contains(&f.0)) {
            f.0.bottom = t.bottom;
        }
    }
}

fn meet(a: &Rect, b: &Rect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// Takes out of the page what lies under its text or beside it: borders, watermarks, lines between columns.
fn ground(job: &Job, page: &mut Page) -> Vec<Block> {
    let tables: Vec<Rect> = layout::lattices(page).iter().map(|l| l.rect).collect();
    let rows: Vec<(Rect, f32)> = layout::rows(&page.glyphs).iter().map(|r| (r.rect, r.size)).collect();
    let in_table = |r: &Rect| tables.iter().any(|t| t.holds(r, 1.5));
    // Everything has its place on the sheet; in the text a picture would push the lines after it.
    let art = |a: &Art| !in_table(&a.rect);
    // An underline or a line to write on belongs to its words.
    let near = |l: &Rect| {
        rows.iter().any(|(r, size)| {
            r.left < l.right && l.left < r.right && l.top > r.top - 0.3 * size && l.top < r.bottom + 0.6 * size
        })
    };
    // A paragraph has no dashed border of its own, so a dashed line is drawn where it was.
    let dashed = |i: usize| page.pens.get(i).is_some_and(|p| p.dash[0] > 0.0);
    let meets = |l: &Rect| page.lines.iter().any(|v| v.height() > v.width() && meet(v, &grown(l, 1.0)));
    let line = |i: usize| {
        let l = &page.lines[i];
        // Dotted lines to write on, one under another, pass for the rules of a table.
        dashed(i) && !meets(l) || !in_table(l) && (l.height() > l.width() || dashed(i) || !near(l))
    };
    // The next box of a row of coloured boxes keeps them together.
    let full: Vec<Rect> = page.fills.iter().map(|f| f.0).filter(|f| rows.iter().any(|(r, _)| meet(r, f))).collect();
    let beside = |f: &Rect| {
        let near = Rect { left: f.left - 1.5, right: f.right + 1.5, ..*f };
        full.iter().any(|o| meet(o, &near) && (o.bottom - f.bottom).abs() < 1.5)
    };
    let fill = |f: &Rect| !in_table(f) && !rows.iter().any(|(r, _)| meet(r, f)) && !beside(f);
    let numbers = |n: usize| 0..n;
    let mut region = Region::new(Kind::Scene, job.region.rect);
    region.art = numbers(page.art.len()).filter(|i| art(&page.art[*i])).collect();
    region.lines = numbers(page.lines.len()).filter(|i| line(*i)).collect();
    region.fills = numbers(page.fills.len()).filter(|i| fill(&page.fills[*i].0)).collect();
    let out = scene::build(&Job { page, region: &region, words: job.words }).unwrap_or_default();
    without(&mut page.art, &region.art);
    without(&mut page.lines, &region.lines);
    without(&mut page.pens, &region.lines);
    without(&mut page.fills, &region.fills);
    out
}

fn without<T>(list: &mut Vec<T>, these: &[usize]) {
    let mut n = 0;
    list.retain(|_| {
        n += 1;
        !these.contains(&(n - 1))
    });
}

/// Pictures that lie at their places, and the pieces from the top to the bottom.
pub(crate) fn pieces(page: &Page, words: &Rc<Words>) -> (Vec<Block>, Vec<Piece>) {
    // A single box is a border around a text.
    let tables: Vec<Rect> = layout::lattices(page).iter().filter(|l| l.cells.len() > 1).map(|l| l.rect).collect();
    let mut things: Vec<(Rect, bool)> = tables.iter().map(|t| (*t, true)).collect();
    let rows = layout::rows(&page.glyphs);
    let others = rows.iter().map(|r| r.rect).chain(page.lines.iter().copied()).chain(page.fills.iter().map(|f| f.0));
    let others = others.chain(page.art.iter().map(|a| a.rect)).chain(page.aside.iter().map(|a| a.rect));
    things.extend(others.filter(|r| !tables.iter().any(|t| t.holds(r, 2.0))).map(|r| (r, false)));
    things.sort_by(|a, b| a.0.top.total_cmp(&b.0.top));
    let Some(whole) = things.iter().map(|t| t.0).reduce(|a, b| a.union(&b)) else { return Default::default() };
    // The rectangle and what is in it: tables, other things.
    let mut bands: Vec<(Rect, [usize; 2])> = Vec::new();
    for (r, table) in things {
        let kind = usize::from(!table);
        let next = |b: &(Rect, [usize; 2])| {
            let room = if table || b.1[1] == 0 { -0.5 } else { GAP };
            r.top > b.0.bottom + room
        };
        match bands.last_mut().filter(|b| !next(b)) {
            Some(b) => {
                b.0 = b.0.union(&r);
                b.1[kind] += 1;
            }
            None => bands.push((r, [usize::from(table), kind])),
        }
    }
    let mut floats = Vec::new();
    let mut out = Vec::new();
    for (n, (rect, count)) in bands.iter().enumerate() {
        let after = bands.get(n + 1).map_or(page.height, |b| b.0.top);
        // Something lower than the rest of its band may reach over the beginning of the next one.
        let own = between(page, if n == 0 { f32::MIN } else { rect.top - 0.25 }, after - 0.25);
        // Texts beside each other are read one after another, and one of them must not push the other.
        if *count != [1, 0]
            && let Some((top, bottom, x)) = columns(&own, &tables)
        {
            let both = between(&own, top, bottom);
            let (above, below) = (between(&own, f32::MIN, top), between(&own, bottom, f32::MAX));
            for part in [above, beside(&both, f32::MIN, x), beside(&both, x, f32::MAX), below] {
                let (more, pieces) = pieces(&part, words);
                floats.extend(more);
                out.extend(pieces);
            }
            continue;
        }
        let blocks = if *count == [1, 0] { table(&own, *rect, words) } else { None };
        let is_table = blocks.is_some();
        // The edges of the whole text tell what stands in its middle.
        let area = Rect { left: whole.left, right: whole.right, ..*rect };
        let blocks = blocks.unwrap_or_else(|| layout::part(&own, area, words));
        let (pictures, blocks): (Vec<Block>, Vec<Block>) = blocks.into_iter().partition(is_float);
        floats.extend(pictures);
        if !blocks.is_empty() {
            // A frame cuts off what does not fit, and there is nothing to be seen of the rest of it.
            let rect = if is_table { *rect } else { Rect { right: area.right + 3.0, bottom: page.height, ..area } };
            out.push(Piece { rect, blocks, is_table });
        }
    }
    (floats, out)
}

/// The highest part of the page with texts beside each other: from where to where, and the place between them.
fn columns(page: &Page, tables: &[Rect]) -> Option<(f32, f32, f32)> {
    let mut rows: Vec<(f32, f32)> =
        page.glyphs.iter().map(|g| (g.base - 0.7 * g.size, g.base + 0.2 * g.size)).collect();
    // A cut never goes through a table.
    let inside = |t: &&Rect| page.lines.iter().any(|l| t.holds(l, 2.0));
    rows.extend(tables.iter().filter(inside).map(|t| (t.top - 1.0, t.bottom + 1.0)));
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Heights with a line of text on some side; a cut goes only between them.
    let mut strips: Vec<(f32, f32)> = Vec::new();
    for r in rows {
        match strips.last_mut().filter(|s| r.0 < s.1) {
            Some(s) => s.1 = s.1.max(r.1),
            None => strips.push(r),
        }
    }
    let n = strips.len().min(60);
    let cut = |i: usize| if i == 0 { f32::MIN } else { strips[i - 1].1.midpoint(strips[i].0) };
    for long in (1..=n).rev() {
        for from in 0..=n - long {
            let (top, bottom) = (cut(from), if from + long == strips.len() { f32::MAX } else { cut(from + long) });
            if let Some(x) = gutter(&between(page, top, bottom)) {
                return Some((top, bottom, x));
            }
        }
    }
    None
}

/// The middle of the empty strip between two texts that stand beside each other. `None`: it is one text, or a table
/// without lines, whose rows must stay together.
fn gutter(page: &Page) -> Option<f32> {
    const COLUMNS: f32 = 9.0;
    const NOTE: f32 = 14.0;
    let boxes = page.lines.iter().copied().chain(page.fills.iter().map(|f| f.0));
    let boxes = boxes.chain(page.art.iter().map(|a| a.rect)).chain(page.aside.iter().map(|a| a.rect));
    let letters = page.glyphs.iter().map(|g| (g.left, g.right));
    let mut spans: Vec<(f32, f32)> = boxes.map(|r| (r.left, r.right)).chain(letters).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut gaps: Vec<(f32, f32)> = Vec::new();
    let mut end = spans.first()?.1;
    for (from, to) in spans {
        if from - end >= COLUMNS {
            gaps.push((end, from));
        }
        end = end.max(to);
    }
    // The lines of one side: where each stands and how many letters it has.
    let side = |own: &dyn Fn(&Glyph) -> bool| {
        let mut all: Vec<f32> = page.glyphs.iter().filter(|g| own(g)).map(|g| g.base).collect();
        all.sort_by(f32::total_cmp);
        all.chunk_by(|a, b| b - a < 1.0).map(|l| (l[0], l.len())).collect::<Vec<_>>()
    };
    let good = |(from, to): &(f32, f32)| {
        let (a, b) = (side(&|g| g.left < *from), side(&|g| g.left >= *to));
        let text = |s: &[(f32, usize)]| s.len() > 3 && s.iter().filter(|l| l.1 >= 25).count() * 2 > s.len();
        let (few, many) = if a.len() < b.len() { (&a, &b) } else { (&b, &a) };
        let level = few.iter().filter(|l| many.iter().any(|m| (m.0 - l.0).abs() < 1.0)).count();
        text(&a) && text(&b) || to - from >= NOTE && !few.is_empty() && level * 2 < few.len()
    };
    gaps.retain(good);
    gaps.into_iter().max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0))).map(|(a, b)| a.midpoint(b))
}

/// A strip of the page from the left to the right.
fn beside(page: &Page, left: f32, right: f32) -> Page {
    let mut own = page.clone();
    let has = |r: &Rect| (left..right).contains(&r.left.midpoint(r.right));
    let mut lines = page.lines.iter();
    own.glyphs.retain(|g| (left..right).contains(&g.left.midpoint(g.right)));
    own.pens.retain(|_| lines.next().is_none_or(has));
    own.lines.retain(has);
    own.fills.retain(|f| has(&f.0));
    own.art.retain(|a| has(&a.rect));
    own.aside.retain(|a| has(&a.rect));
    own
}

fn is_float(b: &Block) -> bool {
    matches!(b, Block::Picture(p) if matches!(p.place, Place::OnPage { .. }))
}

/// A strip of the page from the top to the bottom.
fn between(page: &Page, top: f32, bottom: f32) -> Page {
    let mut own = page.clone();
    let has = |y: f32| y >= top && y < bottom;
    let middle = |r: &Rect| has(r.top.midpoint(r.bottom));
    own.glyphs.retain(|g| has(g.base - 0.3 * g.size));
    let mut lines = page.lines.iter();
    own.pens.retain(|_| lines.next().is_none_or(middle));
    own.lines.retain(middle);
    own.fills.retain(|f| middle(&f.0));
    own.art.retain(|a| middle(&a.rect));
    own.aside.retain(|a| middle(&a.rect));
    own
}

/// A table at its place on the sheet; `page` holds nothing else.
pub(crate) fn table(page: &Page, r: Rect, words: &Rc<Words>) -> Option<Vec<Block>> {
    let mut blocks = layout::part(page, r, words);
    // Only a single table can be put somewhere as a whole.
    let tables = blocks.iter().filter(|b| matches!(b, Block::Table(_))).count();
    if tables != 1 || !blocks.iter().all(|b| matches!(b, Block::Table(_)) || is_float(b)) {
        return None;
    }
    for b in &mut blocks {
        if let Block::Table(t) = b {
            t.on_page = Some([r.left + t.left, r.top]);
            t.left = 0.0;
        }
    }
    Some(blocks)
}
