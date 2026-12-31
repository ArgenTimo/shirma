//! Blocks of text and tables on their side or on their head: laid out upright and turned back.

use crate::blocks::{Block, Cell, Content, Format, Frame, Picture, Place, Sort, Table, Turn, png, word_shows};
use crate::layout;
use crate::pdf::{Art, Glyph, Page, Pen, Rect};
use crate::regions::{self, Job, Kind, Region};
use crate::{pieces, scene};

/// A strip along the edge of the block. A line there is its border and not a part of a table.
const EDGE: f32 = 2.0;

pub(crate) fn build(job: &Job) -> Option<Vec<Block>> {
    let (page, region) = (job.page, job.region);
    let Kind::Turned(q) = region.kind else { return None };
    let around = Around { rect: region.rect, quarter: q };
    let r = region.rect;
    let border = |l: &Rect| {
        let side = |a: f32, b: f32, at: f32| (a - at).abs() < EDGE && (b - at).abs() < EDGE;
        side(l.left, l.right, r.left)
            || side(l.left, l.right, r.right)
            || side(l.top, l.bottom, r.top)
            || side(l.top, l.bottom, r.bottom)
    };
    let ground = |f: &Rect| f.width() * f.height() > 0.9 * r.width() * r.height();
    let (edges, lines): (Vec<usize>, Vec<usize>) = region.lines.iter().partition(|i| border(&page.lines[**i]));
    let (grounds, fills): (Vec<usize>, Vec<usize>) = region.fills.iter().partition(|i| ground(&page.fills[**i].0));
    let letter = |r: &Rect| region.loose.iter().any(|i| r.has(page.loose[*i].at[0], page.loose[*i].at[1]));
    let codes = regions::codes(page, &lines, &fills, &letter);
    let mut edges = edges;
    let mut grounds = grounds;
    let mut coded = (Vec::new(), Vec::new());
    codes.iter().for_each(|c| coded.0.extend(&c.lines));
    codes.iter().for_each(|c| coded.1.extend(&c.fills));
    // On its head all goes into the box, or a program that does not turn letters mixes the two directions.
    let boxed = q == 180;
    if !boxed {
        edges.extend(&coded.0);
        grounds.extend(&coded.1);
    }
    let lines: Vec<usize> = lines.into_iter().filter(|i| !edges.contains(i) && !coded.0.contains(i)).collect();
    let fills: Vec<usize> = fills.into_iter().filter(|i| !grounds.contains(i) && !coded.1.contains(i)).collect();
    // The border, the pictures and the few letters that stand upright are where they were.
    let still = Region {
        kind: Kind::Scene,
        glyphs: region.glyphs.clone(),
        art: if boxed { Vec::new() } else { region.art.clone() },
        lines: edges,
        fills: grounds,
        loose: Vec::new(),
        rect: r,
    };
    let mut out = scene::build(&Job { region: &still, ..*job })?;

    let (width, height) = around.size();
    let mut upright = Page { width, height, quality: page.quality, ..Page::default() };
    for l in region.loose.iter().map(|i| &page.loose[*i]) {
        let (x, base) = around.upright(l.at[0], l.at[1]);
        let s = &l.style;
        upright.glyphs.push(Glyph {
            ch: l.ch,
            left: x,
            right: x + l.width,
            base,
            size: s.size,
            bold: s.bold,
            italic: s.italic,
            font: s.font,
            gap: l.gap,
            color: s.color,
            order: l.order,
            stretch: s.stretch,
            track: s.spacing,
            ..Glyph::default()
        });
    }
    upright.lines = lines.iter().map(|i| around.rect(&page.lines[*i])).collect();
    let pen = |i: &usize| page.pens.get(*i).copied().unwrap_or_default();
    upright.pens = lines.iter().map(pen).collect();
    upright.fills = fills.iter().map(|i| (around.rect(&page.fills[*i].0), page.fills[*i].1)).collect();
    if q == 180 {
        let area = Rect { left: 0.0, top: 0.0, right: width, bottom: height };
        let drawn = region.art.iter().map(|i| (page.art[*i].rect, page.art[*i].bytes.clone()));
        let codes = codes.iter().filter_map(|c| {
            let p = scene::strokes(&Job { region: c, ..*job })?;
            let Place::OnPage { left, top, .. } = p.place else { return None };
            Some((Rect { left, top, right: left + p.width, bottom: top + p.height }, p.bytes))
        });
        for (rect, bytes) in drawn.chain(codes) {
            let art = around.art(&rect, &bytes)?;
            around_label(&mut upright, &art.rect);
            upright.art.push(art);
        }
        let mut blocks = Vec::new();
        for mut b in layout::part(&upright, area, job.words) {
            unseen(&mut b);
            match b {
                // Single strokes: a frame cannot hold them, so they go back to the sheet.
                Block::Picture(p) if matches!(p.place, Place::OnPage { .. }) => out.extend(around.back(&p)),
                b => blocks.push(b),
            }
        }
        let table = blocks.iter().any(|b| matches!(b, Block::Table(_)));
        if !word_shows::SLANTED || table && !word_shows::TABLE_UPSIDE_DOWN {
            return None;
        }
        out.push(Block::Frame(Frame { rect: r, angle: 180.0, wrap: true, blocks, ..Frame::default() }));
        return Some(out);
    }
    let (floats, pieces) = pieces::pieces(&upright, job.words);
    for b in floats {
        if let Block::Picture(p) = b {
            out.extend(around.back(&p));
        }
    }
    let turn = if q == 90 { Turn::Down } else { Turn::Up };
    for p in pieces {
        let rect = around.back_rect(&p.rect);
        if p.is_table {
            for b in p.blocks {
                let Block::Table(t) = b else { return None };
                out.push(Block::Table(on_its_side(&t, turn, [rect.left, rect.top])?));
            }
        } else {
            // LibreOffice never finishes a table in a frame with turned text.
            if p.blocks.iter().any(|b| matches!(b, Block::Table(_))) {
                return None;
            }
            out.push(Block::Frame(Frame { rect, turn, wrap: true, blocks: p.blocks, ..Frame::default() }));
        }
    }
    Some(out)
}

/// The lines that keep a code beside its label: they are taken away when the table is made.
const UNSEEN: [u8; 3] = [255, 255, 254];

/// Words beside a picture become a row of two cells with it, because nothing floats inside a box.
fn around_label(page: &mut Page, art: &Rect) {
    const ROOM: f32 = 3.0;
    let beside = |g: &&Glyph| g.base > art.top && g.base - 0.3 * g.size < art.bottom;
    // In a cell of a table it stands beside its words already.
    let level = |l: &&Rect| l.height() < 1.0 && l.left < art.left && l.right > art.right;
    let upright = |l: &&Rect| l.width() < 1.0 && l.top < art.top && l.bottom > art.bottom;
    let (levels, uprights) = (page.lines.iter().filter(level), page.lines.iter().filter(upright));
    let walled = levels.clone().any(|l| l.top < art.top)
        && levels.clone().any(|l| l.top > art.bottom)
        && uprights.clone().any(|l| l.left < art.left)
        && uprights.clone().any(|l| l.left > art.right);
    let ends: Vec<(f32, f32)> = page.glyphs.iter().filter(beside).map(|g| (g.left, g.right)).collect();
    let before = ends.iter().all(|e| e.1 <= art.left);
    if ends.is_empty() || walled || !before {
        return;
    }
    let left = ends.iter().map(|e| e.0).fold(f32::MAX, f32::min) - ROOM;
    let middle = ends.iter().map(|e| e.1).fold(f32::MIN, f32::max).midpoint(art.left);
    let (top, bottom, right) = (art.top - ROOM, art.bottom + ROOM, art.right + 2.0 * ROOM);
    for y in [top, bottom] {
        page.lines.push(Rect { left, right, top: y, bottom: y });
    }
    for x in [left, middle, right] {
        page.lines.push(Rect { left: x, right: x, top, bottom });
    }
    page.pens.resize(page.lines.len(), Pen { width: 0.5, color: UNSEEN, dash: [0.0; 2] });
}

fn unseen(b: &mut Block) {
    let Block::Table(t) = b else { return };
    for edge in t.rows.iter_mut().flatten().flat_map(|c| &mut c.borders) {
        *edge = edge.filter(|e| e.color != UNSEEN);
    }
}

/// The same table with rows for columns, so that an ordinary table with turned text shows what the sheet shows.
/// `None`: there is something in it that does not turn, like another table.
fn on_its_side(t: &Table, turn: Turn, at: [f32; 2]) -> Option<Table> {
    let (rows, cols) = (t.rows.len(), t.widths.len());
    // The cell of every square: its number in `cells`.
    let mut squares = vec![usize::MAX; rows * cols];
    let mut cells: Vec<&Cell> = Vec::new();
    for (y, row) in t.rows.iter().enumerate() {
        let mut x = 0;
        for c in row {
            let above = y.checked_sub(1).and_then(|y| squares.get(y * cols + x)).copied();
            let n = match above.filter(|_| c.merge == Some(false)) {
                Some(n) => n,
                None => {
                    cells.push(c);
                    cells.len() - 1
                }
            };
            squares.get_mut(y * cols + x..y * cols + x + c.span)?.fill(n);
            x += c.span;
        }
    }
    let plain = |b: &Block| matches!(b, Block::Para(_));
    if squares.contains(&usize::MAX) || !cells.iter().all(|c| c.turn == Turn::None && c.blocks.iter().all(plain)) {
        return None;
    }
    let down = turn == Turn::Down;
    // The square of the upright table that comes to this place.
    let from = |y: usize, x: usize| {
        let (row, col) = if down { (rows - 1 - x, y) } else { (x, cols - 1 - y) };
        squares[row * cols + col]
    };
    let mut out: Vec<Vec<Cell>> = Vec::new();
    for y in 0..cols {
        let mut row = Vec::new();
        let mut x = 0;
        while x < rows {
            let n = from(y, x);
            let span = (x..rows).take_while(|x| from(y, *x) == n).count();
            let above = y > 0 && from(y - 1, x) == n;
            let below = y + 1 < cols && from(y + 1, x) == n;
            let c = cells[n];
            let [top, right, bottom, left] = c.borders;
            row.push(Cell {
                span,
                merge: (above || below).then_some(!above),
                blocks: if above { Vec::new() } else { c.blocks.clone() },
                borders: if down { [left, top, right, bottom] } else { [right, bottom, left, top] },
                shade: c.shade,
                stand: c.stand,
                turn,
                across: [c.across[1], c.across[0]],
            });
            x += span;
        }
        out.push(row);
    }
    let height = |n: usize| t.heights.get(n).copied().unwrap_or(0.0);
    let mut widths: Vec<f32> = (0..rows).map(height).collect();
    let mut heights = t.widths.clone();
    if down {
        widths.reverse();
    } else {
        heights.reverse();
    }
    Some(Table { widths, rows: out, heights, on_page: Some(at), ..Table::default() })
}

/// The way between the sheet and the upright block, whose left top corner is 0, 0.
struct Around {
    rect: Rect,
    /// Degrees clockwise by which the block is turned on the sheet: 90, 180 or 270.
    quarter: u16,
}

impl Around {
    fn size(&self) -> (f32, f32) {
        let (w, h) = (self.rect.width(), self.rect.height());
        if self.quarter == 180 { (w, h) } else { (h, w) }
    }

    fn upright(&self, x: f32, y: f32) -> (f32, f32) {
        let r = &self.rect;
        match self.quarter {
            90 => (y - r.top, r.right - x),
            270 => (r.bottom - y, x - r.left),
            _ => (r.right - x, r.bottom - y),
        }
    }

    fn sheet(&self, x: f32, y: f32) -> (f32, f32) {
        let r = &self.rect;
        match self.quarter {
            90 => (r.right - y, r.top + x),
            270 => (r.left + y, r.bottom - x),
            _ => (r.right - x, r.bottom - y),
        }
    }

    fn rect(&self, r: &Rect) -> Rect {
        corners(self.upright(r.left, r.top), self.upright(r.right, r.bottom))
    }

    fn back_rect(&self, r: &Rect) -> Rect {
        corners(self.sheet(r.left, r.top), self.sheet(r.right, r.bottom))
    }

    /// A picture of the sheet as it stands in the upright block.
    fn art(&self, rect: &Rect, bytes: &[u8]) -> Option<Art> {
        let back = Self { rect: self.rect, quarter: 360 - self.quarter };
        let (bytes, format) = (back.turned(bytes)?, Format::Png);
        Some(Art { rect: self.rect(rect), bytes, format, text: Vec::new(), sure: None })
    }

    fn turned(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let image = image::load_from_memory(bytes).ok()?;
        let turned = match self.quarter {
            90 => image.rotate90(),
            270 => image.rotate270(),
            _ => image.rotate180(),
        };
        png(turned.width() as usize, turned.height() as usize, &turned.to_rgba8())
    }

    /// A picture of the upright block as it stands on the sheet.
    fn back(&self, p: &Picture) -> Option<Block> {
        let Place::OnPage { left, top, behind } = p.place else { return None };
        let r = corners(self.sheet(left, top), self.sheet(left + p.width, top + p.height));
        let bytes = self.turned(&p.bytes)?;
        let place = Place::OnPage { left: r.left, top: r.top, behind };
        let (width, height, sort) = (r.width(), r.height(), Sort::Drawing);
        Some(Block::Picture(Picture {
            bytes,
            format: Format::Png,
            width,
            height,
            place,
            sort,
            what: Content::default(),
        }))
    }
}

fn corners(a: (f32, f32), b: (f32, f32)) -> Rect {
    Rect { left: a.0.min(b.0), right: a.0.max(b.0), top: a.1.min(b.1), bottom: a.1.max(b.1) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::tests::{line, sheet, slant};

    fn text(blocks: &[Block], out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Para(p) => out.push(p.runs.iter().map(|r| r.text.as_str()).collect()),
                Block::Table(t) => t.rows.iter().flatten().for_each(|c| text(&c.blocks, out)),
                Block::Frame(f) => text(&f.blocks, out),
                Block::Picture(_) => {}
            }
        }
    }

    /// A table of two columns and two rows whose upright left top corner is at `at`.
    fn block(q: u16) -> (Page, Region) {
        let rect = Rect { left: 100.0, top: 200.0, right: 300.0, bottom: 320.0 };
        let around = Around { rect, quarter: q };
        let mut p = sheet();
        for (a, b) in [
            ((10.0, 40.0), (110.0, 40.0)),
            ((10.0, 60.0), (110.0, 60.0)),
            ((10.0, 80.0), (110.0, 80.0)),
            ((10.0, 40.0), (10.0, 80.0)),
            ((60.0, 40.0), (60.0, 80.0)),
            ((110.0, 40.0), (110.0, 80.0)),
        ] {
            let r = corners(around.sheet(a.0, a.1), around.sheet(b.0, b.1));
            line(&mut p, r.left, r.top, r.right, r.bottom);
        }
        let angle = if q == 270 { -90.0 } else { f32::from(q) };
        for (x, y, t) in [
            (10.0, 20.0, "Талон"),
            (14.0, 54.0, "Винт"),
            (64.0, 54.0, "два"),
            (14.0, 74.0, "Гайка"),
            (64.0, 74.0, "три"),
        ] {
            let at = around.sheet(x, y);
            slant(&mut p, [at.0, at.1], angle, t);
        }
        let all = |n: usize| (0..n).collect::<Vec<_>>();
        let region = Region {
            kind: Kind::Turned(q),
            rect,
            glyphs: Vec::new(),
            loose: all(p.loose.len()),
            art: Vec::new(),
            lines: all(p.lines.len()),
            fills: Vec::new(),
        };
        (p, region)
    }

    #[test]
    fn all_of_a_block_on_its_head_is_in_its_box() {
        let (mut page, mut region) = block(180);
        let around = Around { rect: region.rect, quarter: 180 };
        let at = around.back_rect(&Rect { left: 64.0, top: 90.0, right: 100.0, bottom: 110.0 });
        let sheet = around.sheet(14.0, 104.0);
        slant(&mut page, [sheet.0, sheet.1], 180.0, "Код");
        region.loose = (0..page.loose.len()).collect();
        let bytes = png(2, 1, &[0, 0, 0, 255, 255, 255, 255, 255]).unwrap();
        page.art = vec![Art { rect: at, bytes, format: Format::Png, text: Vec::new(), sure: None }];
        region.art = vec![0];
        let blocks = build(&Job { page: &page, region: &region, words: &std::rc::Rc::default() }).unwrap();
        let [Block::Frame(f)] = blocks.as_slice() else { panic!("something is left on the sheet") };
        let Some(Block::Table(t)) = f.blocks.last() else { panic!() };
        let [label, code] = t.rows[0].as_slice() else { panic!() };
        assert!(label.borders.iter().chain(&code.borders).all(Option::is_none));
        let Some(Block::Picture(p)) = code.blocks.iter().find(|b| matches!(b, Block::Picture(_))) else { panic!() };
        // Upright inside: the box turns it.
        let first = image::load_from_memory(&p.bytes).unwrap().to_rgba8().get_pixel(0, 0).0;
        assert!(matches!(p.place, Place::Inline { .. }) && first == [255; 4]);
    }

    #[test]
    fn a_turned_table_is_the_same_table() {
        for (q, turn) in [(90, Turn::Down), (180, Turn::None), (270, Turn::Up)] {
            let (page, region) = block(q);
            let blocks = build(&Job { page: &page, region: &region, words: &std::rc::Rc::default() }).unwrap();
            let mut inner = blocks.clone();
            if let Some(Block::Frame(f)) = blocks.last().filter(|_| q == 180) {
                assert!(f.angle == 180.0 && f.rect == region.rect);
                inner.clone_from(&f.blocks);
            }
            let table = inner.iter().find_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).unwrap();
            assert_eq!((table.rows.len(), table.widths.len()), (2, 2), "{q}");
            let own = |y: usize, x: usize| {
                let mut all = Vec::new();
                text(&table.rows[y][x].blocks, &mut all);
                (all.concat(), table.rows[y][x].turn)
            };
            // What stands at the left top corner of the sheet.
            match q {
                90 => assert_eq!((own(0, 0), own(1, 1)), (("Гайка".into(), turn), ("два".into(), turn))),
                270 => assert_eq!((own(0, 0), own(1, 1)), (("два".into(), turn), ("Гайка".into(), turn))),
                _ => assert_eq!(own(0, 0), ("Винт".into(), turn)),
            }
            let mut all = Vec::new();
            text(&blocks, &mut all);
            all.retain(|t| !t.is_empty());
            all.sort_unstable();
            assert_eq!(all, ["Винт", "Гайка", "Талон", "два", "три"], "{q}");
        }
    }
}
