//! Drawings, charts and stamps: a picture without letters and its words in frames over it.
//!
//! A phrase is one paragraph whatever its shape, because the search for confidential data reads paragraphs.

use crate::blocks::{
    self, Align, Block, Content, Format, Frame, Para, Picture, Pitch, Place, Run, Sort, Style, Turn, exchanged,
    word_shows,
};
use crate::layout::{self, Row};
use crate::listing;
use crate::pdf::{Glyph, Loose, Page, Rect};
use crate::regions::{self, Job, Region, quarter, spot};
use crate::{curve, fonts};

/// Another font may be a little wider than that of the file: a caption gets so much more room.
const ROOM: f32 = 1.1;

pub(crate) fn build(job: &Job) -> Option<Vec<Block>> {
    let (page, region) = (job.page, job.region);
    // Many strokes and not a single letter: `regions::codes` finds nothing else.
    let code = region.glyphs.is_empty() && region.loose.is_empty() && region.art.is_empty();
    let code = code && region.lines.len() + region.fills.len() >= regions::CODE;
    let sort = if code { Sort::Barcode } else { Sort::Drawing };
    let mut out: Vec<Block> = strokes(job).map(|p| Block::Picture(Picture { sort, ..p })).into_iter().collect();
    let things = things(job);
    let stamps: Vec<Rect> = things.iter().filter(|t| t.0 == Sort::Stamp).map(|t| t.1).collect();
    let (stamped, others): (Vec<_>, Vec<_>) = things.into_iter().partition(|t| t.0 == Sort::Stamp);
    out.extend(others.into_iter().flat_map(|t| t.2).map(Block::Picture));
    out.extend(outlines(page, &region.loose).into_iter().map(Block::Picture));
    let upright = regions::unsqueezed(region.glyphs.iter().map(|i| page.glyphs[*i].clone()).collect());
    let (listing, upright) = listing::take(upright);
    out.extend(listing.into_iter().map(Block::Frame));
    let walls: Vec<Rect> = region.lines.iter().map(|i| page.lines[*i]).collect();
    out.extend(captions(&upright, &walls).into_iter().map(|c| Block::Frame(c.frame(0.0, 0.0))));
    let mut turned = turned_words(page, &region.loose);
    // Every stamp with its own words after it: the names of both have the same number.
    for ((_, _, own), rect) in stamped.into_iter().zip(&stamps) {
        out.extend(joined(own).into_iter().map(Block::Picture));
        let inside = |f: &Frame| rect.has(f.rect.left.midpoint(f.rect.right), f.rect.top.midpoint(f.rect.bottom));
        let (words, rest): (Vec<Frame>, Vec<Frame>) = turned.into_iter().partition(inside);
        turned = rest;
        out.extend(words.into_iter().map(|f| Block::Frame(Frame { sort: Sort::Stamp, ..f })));
    }
    out.extend(turned.into_iter().map(Block::Frame));
    Some(out)
}

/// The pictures of a region with what they are: all rings of a stamp are one thing, a signature is one of its own.
fn things(job: &Job) -> Vec<(Sort, Rect, Vec<Picture>)> {
    let (page, region) = (job.page, job.region);
    let mut out: Vec<(Sort, Rect, Vec<Picture>)> = Vec::new();
    for a in region.art.iter().map(|i| &page.art[*i]) {
        let sort = if is_stamp(page, region, &a.rect) {
            Sort::Stamp
        } else if is_signature(page, &a.rect) {
            Sort::Signature
        } else {
            Sort::Drawing
        };
        let own = Picture {
            bytes: a.bytes.clone(),
            format: a.format,
            width: a.rect.width(),
            height: a.rect.height(),
            place: Place::OnPage { left: a.rect.left, top: a.rect.top, behind: true },
            sort,
            what: Content::default(),
        };
        let middle = |r: &Rect| (r.left.midpoint(r.right), r.top.midpoint(r.bottom));
        let same = |r: &Rect| {
            let (a, b) = (middle(r), middle(&a.rect));
            (a.0 - b.0).abs() < 2.5 && (a.1 - b.1).abs() < 2.5
        };
        match out.iter_mut().find(|t| sort == Sort::Stamp && t.0 == sort && same(&t.1)) {
            Some(t) => {
                t.1 = t.1.union(&a.rect);
                t.2.push(own);
            }
            None => out.push((sort, a.rect, vec![own])),
        }
    }
    out
}

/// A small frame with slanted words in it.
fn is_stamp(page: &Page, region: &Region, r: &Rect) -> bool {
    const LONGEST: f32 = 180.0;
    const LEAST: usize = 5;
    let inside = |l: &&Loose| regions::quarter(l.angle).is_none() && r.has(l.at[0], l.at[1]);
    let size = r.width().max(r.height());
    size < LONGEST
        && r.width().min(r.height()) > 15.0
        && region.loose.iter().map(|i| &page.loose[*i]).filter(inside).count() >= LEAST
}

/// Strokes without words of their own over the line on which one signs.
pub(crate) fn is_signature(page: &Page, r: &Rect) -> bool {
    let (w, h) = (r.width(), r.height());
    let line = |l: &Rect| is_signature_line(r, l);
    (25.0..200.0).contains(&w) && (10.0..80.0).contains(&h) && w > 1.2 * h && page.lines.iter().any(line)
}

pub(crate) fn is_signature_line(r: &Rect, l: &Rect) -> bool {
    let shared = l.right.min(r.right) - l.left.max(r.left);
    let near = l.top > r.top + 0.4 * r.height() && l.top < r.bottom + 6.0;
    l.height() < 1.0 && l.width() < 250.0 && shared > 0.6 * r.width() && near
}

/// Letters far apart from each other, as in the boxes of a comb or in a spaced heading, are written as one word with
/// room between its letters: with spaces between them no search would find it. A box left empty is a space.
/// `boxed`: the letters are known to stand in boxes, so they may be wide and nearly touch.
fn one_word(row: &Row, glyphs: &[Glyph], boxed: bool) -> Option<Vec<Run>> {
    let own: Vec<&Glyph> = row.letters.iter().map(|i| &glyphs[*i]).collect();
    let middle = |g: &Glyph| g.left.midpoint(g.right);
    let steps: Vec<f32> = own.windows(2).map(|w| middle(w[1]) - middle(w[0])).collect();
    let step = steps.iter().copied().fold(f32::MAX, f32::min);
    let alone = own.windows(2).all(|w| w[1].left - w[0].right > 0.12 * row.size);
    // Whole numbers of boxes from letter to letter.
    let even = steps.iter().all(|s| (s / step - (s / step).round()).abs() < 0.2);
    if own.len() < 3 || !(alone || boxed) || !even || step > 40.0 {
        return None;
    }
    let mut out: Vec<Run> = Vec::new();
    let mut from = 0;
    for to in 1..=own.len() {
        if to < own.len() && steps[to - 1] < 1.5 * step {
            continue;
        }
        let word = &own[from..to];
        let style = row.runs.first().map(|r| r.style.clone()).unwrap_or_default();
        let wide = word.iter().map(|g| g.right - g.left).sum::<f32>() / word.len() as f32;
        let spaced = Style { spacing: step - wide, ..style.clone() };
        out.push(Run { text: word.iter().map(|g| g.ch).collect(), style: spaced });
        if let Some(gap) = steps.get(to - 1) {
            let room = gap - step - 0.25 * row.size;
            out.push(Run { text: " ".into(), style: Style { spacing: room.max(0.0), ..style } });
        }
        from = to;
    }
    Some(out)
}

/// The frame of letters far apart. `None`: they are not evenly spaced.
pub(crate) fn spaced(mut row: Row, glyphs: &[Glyph]) -> Option<Frame> {
    row.runs = one_word(&row, glyphs, true)?;
    let left = row.rect.left;
    let mut frame = Caption { rows: vec![row] }.frame(0.0, 0.0);
    // The first letter stands in the first box, whatever is written after it.
    frame.rect = Rect { left, right: frame.rect.right + frame.rect.width(), ..frame.rect };
    if let Some(Block::Para(p)) = frame.blocks.first_mut() {
        p.align = Align::Left;
    }
    Some(frame)
}

/// The straight lines and the grounds of the region as one picture.
pub(crate) fn strokes(job: &Job) -> Option<Picture> {
    /// Dots to a point.
    const FINE: f32 = 3.0;
    const MOST: f32 = 3600.0;
    const LEAST: f32 = 1.5;
    let page = job.page;
    let fills = job.region.fills.iter().map(|i| page.fills[*i]);
    let line = |i: &usize| {
        let pen = page.pens.get(*i).copied().unwrap_or_default();
        let (r, half) = (page.lines[*i], pen.width.max(0.3) / 2.0);
        let whole = Rect { left: r.left - half, right: r.right + half, top: r.top - half, bottom: r.bottom + half };
        let [on, off] = pen.dash;
        let level = r.width() > r.height();
        let long = if level { r.width() } else { r.height() };
        let strokes = if on > 0.0 && off > 0.0 { (long / (on + off)).ceil().clamp(1.0, 2000.0) as usize } else { 1 };
        let part = move |n: usize| {
            let from = n as f32 * (on + off);
            let to = if strokes > 1 { (from + on).min(long) } else { long };
            let own = if level {
                Rect { left: r.left + from, right: r.left + to, ..whole }
            } else {
                Rect { top: r.top + from, bottom: r.top + to, ..whole }
            };
            (if strokes > 1 { own } else { whole }, pen.color)
        };
        (0..strokes).map(part)
    };
    let all: Vec<(Rect, [u8; 3])> = fills.chain(job.region.lines.iter().flat_map(line)).collect();
    let mut whole = all.iter().map(|a| a.0).reduce(|a, b| a.union(&b))?;
    // No picture is thinner than a point, so a single line gets clear paper around it: it would become thicker.
    if whole.height() < LEAST {
        (whole.top, whole.bottom) = (whole.top - LEAST / 2.0, whole.bottom + LEAST / 2.0);
    }
    if whole.width() < LEAST {
        (whole.left, whole.right) = (whole.left - LEAST / 2.0, whole.right + LEAST / 2.0);
    }
    let fine = FINE.min(MOST / whole.width().max(whole.height()).max(1.0));
    let side = |v: f32| (v * fine).ceil().max(1.0) as usize;
    let (w, h) = (side(whole.width()), side(whole.height()));
    let mut dots = vec![0u8; w * h * 4];
    for (r, [red, green, blue]) in all {
        // At least one dot, or a hair line disappears.
        let span = |a: f32, b: f32, from: f32, most: usize| {
            let first = (((a - from) * fine).round().max(0.0) as usize).min(most - 1);
            first..(((b - from) * fine).round() as usize).clamp(first + 1, most)
        };
        for y in span(r.top, r.bottom, whole.top, h) {
            for x in span(r.left, r.right, whole.left, w) {
                dots[(y * w + x) * 4..][..4].copy_from_slice(&[red, green, blue, 255]);
            }
        }
    }
    Some(Picture {
        bytes: blocks::png(w, h, &dots)?,
        format: Format::Png,
        width: w as f32 / fine,
        height: h as f32 / fine,
        place: Place::OnPage { left: whole.left, top: whole.top, behind: true },
        sort: Sort::Drawing,
        what: Content::default(),
    })
}

/// Pictures of one part of the sheet as one: Word and LibreOffice need long for a page of many floating objects.
/// Photographs stay as they are, and so do stamps, signatures and codes: a person may want to take away one of them.
pub(crate) fn as_one(blocks: Vec<Block>) -> Vec<Block> {
    let depth = |b: &Block| match b {
        Block::Picture(Picture { sort: Sort::Stamp | Sort::Signature | Sort::Barcode, .. }) => None,
        Block::Picture(Picture { place: Place::OnPage { behind, .. }, format: Format::Png, .. }) => Some(*behind),
        _ => None,
    };
    let mut out: Vec<Block> = Vec::new();
    let mut run: Vec<Picture> = Vec::new();
    let mut last = None;
    for b in blocks {
        let own = depth(&b);
        if own != last {
            out.extend(joined(std::mem::take(&mut run)).into_iter().map(Block::Picture));
        }
        last = own;
        match b {
            Block::Picture(p) if own.is_some() => run.push(p),
            b => out.push(b),
        }
    }
    out.extend(joined(run).into_iter().map(Block::Picture));
    out
}

fn joined(run: Vec<Picture>) -> Vec<Picture> {
    match compose(&run).filter(|_| run.len() > 1) {
        Some(one) => vec![one],
        None => run,
    }
}

fn compose(run: &[Picture]) -> Option<Picture> {
    use image::imageops::{FilterType, overlay, resize};
    /// Dots to a point, and the longest side.
    const FINE: f32 = 300.0 / 72.0;
    const MOST: f32 = 5000.0;
    let rect = |p: &Picture| match p.place {
        Place::OnPage { left, top, .. } => Some(Rect { left, top, right: left + p.width, bottom: top + p.height }),
        Place::Inline { .. } => None,
    };
    let whole = run.iter().filter_map(rect).reduce(|a, b| a.union(&b))?;
    let fine = FINE.min(MOST / whole.width().max(whole.height()).max(1.0));
    let side = |v: f32| (v * fine).ceil().max(1.0) as u32;
    let (w, h) = (side(whole.width()), side(whole.height()));
    let mut sheet = image::RgbaImage::new(w, h);
    for p in run {
        let r = rect(p)?;
        let own = image::load_from_memory(&p.bytes).ok()?.to_rgba8();
        let own = resize(&own, side(p.width), side(p.height), FilterType::Triangle);
        overlay(&mut sheet, &own, ((r.left - whole.left) * fine) as i64, ((r.top - whole.top) * fine) as i64);
    }
    Some(Picture {
        bytes: blocks::png(w as usize, h as usize, &sheet)?,
        format: Format::Png,
        width: w as f32 / fine,
        height: h as f32 / fine,
        place: Place::OnPage { left: whole.left, top: whole.top, behind: run.iter().all(is_behind) },
        sort: run.iter().map(|p| p.sort).find(|s| *s != Sort::Plain).unwrap_or(Sort::Drawing),
        what: Content::default(),
    })
}

fn is_behind(p: &Picture) -> bool {
    matches!(p.place, Place::OnPage { behind: true, .. })
}

/// Words that belong together: one paragraph with the lines it had.
struct Caption {
    rows: Vec<Row>,
}

/// Lines under one another become one caption, unless a line is drawn between them.
fn captions(glyphs: &[Glyph], walls: &[Rect]) -> Vec<Caption> {
    let mut out: Vec<Caption> = Vec::new();
    // Words in two boxes beside each other are two captions.
    let side = |g: &Glyph| {
        let level = g.base - 0.3 * g.size;
        let left =
            |w: &&Rect| w.width() < 1.0 && w.top < level && w.bottom > level && w.left < g.left.midpoint(g.right);
        walls.iter().filter(left).count()
    };
    let boxed = |r: Row| {
        let parts = regions::split(r.clone(), &side, glyphs);
        // A word with a box for each letter must stay a word, or no search finds a name in it.
        let single = parts.iter().filter(|p| p.letters.len() == 1).count();
        if single * 2 > parts.len() { vec![r] } else { parts }
    };
    // The small number in the corner of a square is not in one word with the letter written there.
    let numbered = |r: Row| {
        let large = r.letters.iter().map(|i| glyphs[*i].size).fold(0.0, f32::max);
        let small = |g: &Glyph| usize::from(g.ch.is_ascii_digit() && g.size < 0.7 * large);
        // The squares may be drawn in another way than with lines: then the letters say it, all equally far apart.
        let spread = || {
            let letters = r.letters.iter().copied().filter(|i| small(&glyphs[*i]) == 0).collect();
            one_word(&Row { letters, ..r.clone() }, glyphs, false).is_some()
        };
        if regions::split(r.clone(), &side, glyphs).len() < 2 && !spread() {
            return vec![r];
        }
        // Letters again in one row, every number for itself.
        let (numbers, letters): (Vec<usize>, Vec<usize>) = r.letters.iter().partition(|i| small(&glyphs[**i]) > 0);
        if numbers.is_empty() || letters.is_empty() {
            return vec![r];
        }
        let own: Vec<Glyph> = letters.iter().map(|i| glyphs[*i].clone()).collect();
        let mut out = layout::rows(&own);
        out.iter_mut().for_each(|r| r.letters.iter_mut().for_each(|i| *i = letters[*i]));
        for n in numbers {
            let mut row = layout::rows(std::slice::from_ref(&glyphs[n]));
            row.iter_mut().for_each(|r| r.letters = vec![n]);
            out.extend(row);
        }
        out
    };
    // «R = [cos a  0], a = b»: beside large signs the room between small ones looks like a space.
    let sized = |r: Row| {
        let mut parts: Vec<Vec<usize>> = Vec::new();
        for i in r.letters.iter().copied() {
            let (g, last) = (&glyphs[i], parts.last().and_then(|p| p.last()).map(|n| &glyphs[*n]));
            let apart = |o: &Glyph| {
                let large = o.size.max(g.size);
                g.left - o.right > 0.6 * large && o.size.min(g.size) < 0.9 * large
            };
            match parts.last_mut().filter(|_| !last.is_some_and(apart)) {
                Some(p) => p.push(i),
                None => parts.push(vec![i]),
            }
        }
        // The large sign may be cut off already, but the row was measured with it.
        let own = r.letters.iter().map(|i| glyphs[*i].size).fold(0.0, f32::max);
        if parts.len() < 2 && own >= 0.9 * r.size {
            return vec![r];
        }
        let again = |letters: Vec<usize>| {
            let own: Vec<Glyph> = letters.iter().map(|i| glyphs[*i].clone()).collect();
            let mut out = layout::rows(&own);
            out.iter_mut().for_each(|r| r.letters.iter_mut().for_each(|i| *i = letters[*i]));
            out
        };
        parts.into_iter().flat_map(again).collect()
    };
    // A larger sign that stood in the same line and went to another caption leaves its height behind.
    let lowered = |mut r: Row| {
        let own = r.letters.iter().map(|i| glyphs[*i].size).fold(0.0, f32::max);
        if own > 0.0 && own < 0.9 * r.size {
            let font = r.runs.first().map_or("Arial", |r| r.style.font);
            let (line, below) = fonts::line(font);
            (r.size, r.below) = (own, below * own);
            (r.rect.top, r.rect.bottom) = (r.base - (line - below) * own, r.base + below * own);
        }
        r
    };
    for mut row in layout::rows(glyphs).into_iter().flat_map(numbered).flat_map(sized).flat_map(boxed).map(lowered) {
        if let Some(runs) = one_word(&row, glyphs, false) {
            row.runs = runs;
        }
        let same = |c: &Caption| {
            let Some(last) = c.rows.last() else { return false };
            let (a, b) = (&last.rect, &row.rect);
            let pitch = row.base - last.base;
            let aligned = (a.left - b.left).abs() < 2.0
                || (a.right - b.right).abs() < 2.0
                || (a.left + a.right - b.left - b.right).abs() < 6.0
                // A numbered line and the one below it that begins a little to the side.
                || a.width().min(b.width()) > 12.0 * row.size && (a.left - b.left).abs() < 2.0 * row.size;
            let wall = |w: &Rect| {
                w.height() < 1.0 && w.top > last.base && w.top < row.base && w.left < b.right && w.right > b.left
            };
            let color = |r: &Row| r.runs.first().and_then(|r| r.style.color);
            aligned
                && pitch > 0.7 * row.size
                && pitch < 1.5 * row.size
                && (last.size - row.size).abs() < 0.15 * row.size
                && color(last) == color(&row)
                && !walls.iter().any(wall)
        };
        match out.iter_mut().rev().find(|c| same(c)) {
            Some(c) => c.rows.push(row),
            None => out.push(Caption { rows: vec![row] }),
        }
    }
    out
}

impl Caption {
    /// `angle`: the rows were laid out as if the sheet was turned by it, around its left top corner,
    /// and then moved right and down by `shift`.
    fn frame(self, angle: f32, shift: f32) -> Frame {
        let first = &self.rows[0];
        let all = self.rows.iter().map(|r| r.rect).reduce(|a, b| a.union(&b)).unwrap_or(first.rect);
        let spread = |at: fn(&Rect) -> f32| {
            let v = self.rows.iter().map(|r| at(&r.rect));
            v.clone().fold(f32::MIN, f32::max) - v.fold(f32::MAX, f32::min)
        };
        let (left, middle, right) = (spread(|r| r.left), spread(|r| r.left.midpoint(r.right)), spread(|r| r.right));
        // A single line may stand in a round or a narrow place: in the middle it is safe on both sides.
        let align = if self.rows.len() == 1 || middle < left.min(right) {
            Align::Center
        } else if right < left {
            Align::Right
        } else {
            Align::Left
        };
        let more = all.width() * (ROOM - 1.0) + 2.0;
        let (before, after) = match align {
            Align::Center => (more / 2.0, more / 2.0),
            Align::Right => (more, 0.0),
            _ => (0.0, more),
        };
        let size = self.rows.iter().map(|r| r.size).fold(1.0, f32::max);
        let count = self.rows.len();
        let usual = first.rect.height();
        let pitch = (self.rows[count - 1].base - first.base) / (count.max(2) - 1) as f32;
        // Rows of different heights, or a font that not every computer has: only the distance itself keeps the last row in.
        let uneven = self.rows.iter().any(|r| (r.rect.height() - usual).abs() > 0.02 * usual)
            || self.rows.iter().flat_map(|r| &r.runs).any(|r| listing::is_even(r.style.font));
        let (line, pitch) = match count {
            1 => (usual, Pitch::Font),
            _ if uneven && angle == 0.0 => (pitch, Pitch::Exact(pitch)),
            _ => (pitch, Pitch::Times(pitch / usual)),
        };
        let top = first.base - (line - first.below);
        // Letters over the edge are cut off, so there is room for one line that came out higher.
        let rect = Rect {
            left: all.left - before,
            right: all.right + after,
            top,
            bottom: top + line * count as f32 + 0.3 * size,
        };
        let ink = (first.base - above(first) * size, self.rows[count - 1].base + below(&self.rows[count - 1]) * size);
        // Lines far from each other would make tall letters of the text that fills the box.
        let more = ((line - 1.15 * size) * (count - 1) as f32 / 2.0).max(0.0);
        let ink = if count > 1 { (ink.0 + more, ink.1 - more) } else { ink };
        let mut runs: Vec<Run> = Vec::new();
        for (i, row) in self.rows.into_iter().enumerate() {
            for (n, mut r) in row.runs.into_iter().enumerate() {
                if i > 0 && n == 0 {
                    r.text.insert(0, '\n');
                    // PDFium gives a soft hyphen at the end of a line, and nobody sees it before a line break.
                    if let Some(last) = runs.last_mut().filter(|l| l.text.ends_with('\u{AD}')) {
                        last.text.pop();
                        last.text.push('-');
                    }
                }
                runs.push(r);
            }
        }
        let para = Para { runs, align, pitch, ..Para::default() };
        let mut para = para;
        if angle != 0.0 && !exchanged(near(angle)) && word_shows::SLANTED {
            // The box says how wide the letters are.
            para.runs.iter_mut().for_each(|r| (r.style.stretch, r.style.spacing) = (1.0, 0.0));
        }
        // Slanted, or on its head: the letters fill a box of their own size.
        let slanted = angle != 0.0 && !exchanged(near(angle)) && word_shows::SLANTED;
        let rect = if slanted { Rect { left: all.left, right: all.right, top: ink.0, bottom: ink.1 } } else { rect };
        let mut frame = Frame { rect, blocks: vec![Block::Para(para)], filled: slanted, ..Frame::default() };
        put_back(&mut frame, angle, shift);
        frame
    }
}

/// At exactly 45 degrees programs do not agree what is the width of a box: a little less, and they do.
fn near(angle: f32) -> f32 {
    let over = angle.rem_euclid(90.0) - 45.0;
    if over.abs() >= 0.2 {
        return angle;
    }
    // Before 45 and after 135 nothing is exchanged.
    if angle.rem_euclid(180.0) < 90.0 { angle - over - 0.2 } else { angle - over + 0.2 }
}

/// How far the letters of a row reach above the line, for size 1.
fn above(row: &Row) -> f32 {
    let high = |c: char| c.is_uppercase() || c.is_ascii_digit() || "bdfhkltбёйф()/!?«»№%°\"'".contains(c);
    if row.runs.iter().flat_map(|r| r.text.chars()).any(high) { 0.73 } else { 0.53 }
}

/// And how far below it.
fn below(row: &Row) -> f32 {
    let deep = |c: char| "gjpqyQруф(),;".contains(c);
    let little = |c: char| "цщдЦЩД".contains(c);
    let has = |of: &dyn Fn(char) -> bool| row.runs.iter().flat_map(|r| r.text.chars()).any(of);
    if has(&deep) {
        0.21
    } else if has(&little) {
        0.16
    } else {
        0.0
    }
}

/// From the place on the turned sheet to the place on the real one.
fn put_back(f: &mut Frame, angle: f32, shift: f32) {
    if angle == 0.0 {
        return;
    }
    let (s, c) = angle.to_radians().sin_cos();
    let (x, y) = (f.rect.left.midpoint(f.rect.right), f.rect.top.midpoint(f.rect.bottom));
    let (x, y) = (x - shift, y - shift);
    let (x, y) = (x * c - y * s, x * s + y * c);
    let (mut w, mut h) = (f.rect.width(), f.rect.height());
    match quarter(angle) {
        Some(90) => (f.turn, w, h) = (Turn::Down, h, w),
        Some(270) => (f.turn, w, h) = (Turn::Up, h, w),
        _ if word_shows::SLANTED => f.angle = near(angle),
        _ => {}
    }
    f.rect = Rect { left: x - w / 2.0, right: x + w / 2.0, top: y - h / 2.0, bottom: y + h / 2.0 };
}

/// The text of a chain with the look of its letters.
fn runs(text: &str, letters: &[usize], own: &[Loose]) -> Vec<Run> {
    let mut at = letters.iter().map(|i| &own[*i]);
    let mut style = letters.first().map(|i| own[*i].style.clone()).unwrap_or_default();
    let mut out: Vec<Run> = Vec::new();
    for ch in text.chars() {
        if ch != ' ' {
            style = at.next().map_or(style, |l| l.style.clone());
        }
        match out.last_mut() {
            Some(r) if r.style == style => r.text.push(ch),
            _ => out.push(Run { text: ch.into(), style: style.clone() }),
        }
    }
    out
}

/// Room for a text of this length in the middle of a circle; as wide as the circle if it does not fit.
fn inside(around: &Rect, long: f32, pitch: f32) -> Rect {
    let (x, y) = (around.left.midpoint(around.right), around.top.midpoint(around.bottom));
    let wide = 0.72 * around.width();
    let high = ((long / wide.max(1.0)).ceil() + 1.0) * pitch;
    if high > 0.72 * around.height() {
        return *around;
    }
    Rect { left: x - wide / 2.0, right: x + wide / 2.0, top: y - high / 2.0, bottom: around.bottom }
}

/// The outer turn of every spiral, as a thin line.
fn outlines(page: &Page, letters: &[usize]) -> Vec<Picture> {
    const FINE: f32 = 3.0;
    let own: Vec<Loose> = letters.iter().map(|i| page.loose[*i].clone()).collect();
    let mut out = Vec::new();
    for chain in curve::chains(&own).into_iter().filter(|c| c.circle.is_none()) {
        let line: Vec<[f32; 2]> = chain.letters.iter().map(|i| own[*i].at).collect();
        let turns =
            chain.letters.windows(2).map(|w| (own[w[1]].angle - own[w[0]].angle + 540.0).rem_euclid(360.0) - 180.0);
        let sums = turns.scan(0.0f32, |all, t| {
            *all += t;
            Some(*all)
        });
        // It may begin outside or in the middle.
        let last = |sums: &mut dyn Iterator<Item = f32>| sums.take_while(|a| a.abs() < 350.0).count() + 1;
        let span = |l: &[[f32; 2]]| {
            l.iter().map(|p| p[0]).fold(f32::MIN, f32::max) - l.iter().map(|p| p[0]).fold(f32::MAX, f32::min)
        };
        let all: Vec<f32> = sums.collect();
        let whole = all.last().copied().unwrap_or(0.0);
        let first = &line[..last(&mut all.iter().copied()).min(line.len())];
        let end = &line[line.len() - last(&mut all.iter().rev().map(|a| whole - a)).min(line.len())..];
        let turn = if span(first) > span(end) { first } else { end };
        let bounds = turn.iter().map(|p| Rect { left: p[0], right: p[0], top: p[1], bottom: p[1] });
        let Some(r) = bounds.reduce(|a, b| a.union(&b)) else { continue };
        let side = |v: f32| (v * FINE).ceil() as usize + 2;
        let (w, h) = (side(r.width()), side(r.height()));
        let mut dots = vec![0u8; w * h * 4];
        for p in turn.windows(2) {
            let steps = ((p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]) * FINE).ceil().max(1.0) as usize;
            for n in 0..steps {
                let k = n as f32 / steps as f32;
                let at = |i: usize, from: f32| ((p[0][i] + (p[1][i] - p[0][i]) * k - from) * FINE).max(0.0) as usize;
                let dot = (at(1, r.top) * w + at(0, r.left)) * 4;
                if let Some(d) = dots.get_mut(dot..dot + 4) {
                    d.copy_from_slice(&[128, 128, 128, 255]);
                }
            }
        }
        let Some(bytes) = blocks::png(w, h, &dots) else { continue };
        let place = Place::OnPage { left: r.left, top: r.top, behind: true };
        out.push(Picture {
            bytes,
            format: Format::Png,
            width: w as f32 / FINE,
            height: h as f32 / FINE,
            place,
            sort: Sort::Drawing,
            what: Content::default(),
        });
    }
    out
}

fn turned_words(page: &Page, letters: &[usize]) -> Vec<Frame> {
    let own: Vec<Loose> = letters.iter().map(|i| page.loose[*i].clone()).collect();
    let mut left = vec![true; own.len()];
    let mut out = Vec::new();
    for chain in curve::chains(&own) {
        chain.letters.iter().for_each(|i| left[*i] = false);
        let para = Para { runs: runs(&chain.text, &chain.letters, &own), ..Para::default() };
        let around = chain.letters.iter().map(|i| spot(page, letters[*i])).reduce(|a, b| a.union(&b));
        out.push(match chain.circle.filter(|_| word_shows::PATHS) {
            Some((rect, path)) => Frame { rect, path, blocks: vec![Block::Para(para)], ..Frame::default() },
            // A spiral. In short pieces it would look the same, but a name cut in two is not found and not hidden: one
            // paragraph inside its outline.
            None => {
                let line: f32 = chain.letters.iter().map(|i| 1.15 * own[*i].width).sum();
                let size = chain.letters.iter().map(|i| own[*i].style.size).fold(1.0, f32::max);
                let rect = inside(&around.unwrap_or_default(), line, 1.2 * size);
                Frame { rect, wrap: true, blocks: vec![Block::Para(para)], ..Frame::default() }
            }
        });
    }
    // Straight words, all of one angle together, on a sheet turned so that they are upright.
    while let Some(first) = left.iter().position(|l| *l) {
        let angle = own[first].angle;
        let same: Vec<usize> = (first..own.len()).filter(|i| left[*i] && (own[*i].angle - angle).abs() < 1.0).collect();
        same.iter().for_each(|i| left[*i] = false);
        let (s, c) = angle.to_radians().sin_cos();
        let turned = |l: &Loose| (l.at[0] * c + l.at[1] * s, l.at[1] * c - l.at[0] * s);
        // The turned sheet reaches above and to the left of 0, where the usual code expects nothing.
        let least = |v: f32, i: &usize| v.min(turned(&own[*i]).0).min(turned(&own[*i]).1);
        let shift = 100.0 - same.iter().fold(0.0, least);
        let glyph = |i: &usize| {
            let l = &own[*i];
            let (x, y) = turned(l);
            let (x, y) = (x + shift, y + shift);
            Glyph {
                ch: l.ch,
                left: x,
                right: x + l.width,
                base: y,
                size: l.style.size,
                bold: l.style.bold,
                italic: l.style.italic,
                font: l.style.font,
                gap: l.gap,
                color: l.style.color,
                order: l.order,
                stretch: l.style.stretch,
                track: l.style.spacing,
                ..Glyph::default()
            }
        };
        let glyphs: Vec<Glyph> = same.iter().map(glyph).collect();
        out.extend(captions(&glyphs, &[]).into_iter().map(|c| c.frame(angle, shift)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::tests::{line, put, sheet, slant};
    use crate::regions::{Kind, Region};

    fn frames(page: &Page) -> Vec<Frame> {
        let rect = Rect { left: 0.0, top: 0.0, right: page.width, bottom: page.height };
        let all = |n: usize| (0..n).collect::<Vec<_>>();
        let region = Region {
            kind: Kind::Scene,
            rect,
            glyphs: all(page.glyphs.len()),
            loose: all(page.loose.len()),
            art: Vec::new(),
            lines: all(page.lines.len()),
            fills: Vec::new(),
        };
        let blocks = build(&Job { page, region: &region, words: &std::rc::Rc::default() }).unwrap();
        blocks.into_iter().filter_map(|b| if let Block::Frame(f) = b { Some(f) } else { None }).collect()
    }

    fn text(f: &Frame) -> String {
        let runs = |b: &Block| if let Block::Para(p) = b { p.runs.clone() } else { Vec::new() };
        f.blocks.iter().flat_map(runs).map(|r| r.text).collect()
    }

    #[test]
    fn a_caption_is_one_paragraph_with_its_lines() {
        let mut p = sheet();
        put(&mut p, 100.0, 100.0, "Сделать вид");
        put(&mut p, 105.0, 112.0, "что готово");
        put(&mut p, 300.0, 100.0, "да");
        let f = frames(&p);
        assert_eq!(f.iter().map(text).collect::<Vec<_>>(), ["Сделать вид\nчто готово", "да"]);
        assert!(f[0].rect.left < 100.0 && f[0].rect.right >= 155.0 && f[0].rect.top < 93.0);
    }

    #[test]
    fn rows_of_different_heights_keep_their_distance() {
        let mut p = sheet();
        put(&mut p, 100.0, 100.0, "small");
        let small = p.glyphs.len();
        put(&mut p, 100.0, 113.0, "larger");
        p.glyphs[..small].iter_mut().for_each(|g| g.size *= 0.9);
        let f = frames(&p);
        assert_eq!(f.len(), 1);
        assert!(
            matches!(&f[0].blocks[0], Block::Para(p) if matches!(p.pitch, Pitch::Exact(v) if (v - 13.0).abs() < 0.1))
        );
    }

    #[test]
    fn small_signs_beside_large_ones_keep_their_columns() {
        let mut p = sheet();
        put(&mut p, 100.0, 100.0, "R=");
        p.glyphs.iter_mut().for_each(|g| (g.size, g.right) = (16.0, g.right + 1.0));
        put(&mut p, 140.0, 100.0, "sin a");
        put(&mut p, 188.0, 100.0, "cos a");
        let mut all: Vec<String> = frames(&p).iter().map(text).collect();
        all.sort();
        assert_eq!(all, ["R=", "cos a", "sin a"]);
    }

    #[test]
    fn a_word_cut_in_a_caption_shows_its_hyphens() {
        let mut p = sheet();
        put(&mut p, 100.0, 100.0, "agree\u{AD}");
        put(&mut p, 100.0, 112.0, "ment\u{AD}");
        put(&mut p, 100.0, 124.0, "s");
        assert_eq!(frames(&p).iter().map(text).collect::<Vec<_>>(), ["agree-\nment-\ns"]);
    }

    #[test]
    fn the_number_of_a_square_is_not_a_part_of_its_letter() {
        let mut page = sheet();
        for (n, ch) in "ШПРО".chars().enumerate() {
            let left = 100.0 + 15.0 * n as f32;
            line(&mut page, left, 100.0, left, 115.0);
            put(&mut page, left + 5.0, 112.0, &ch.to_string());
            put(&mut page, left + 1.0, 109.0, &(n + 1).to_string());
            page.glyphs.last_mut().unwrap().size = 5.0;
        }
        let found = captions(&page.glyphs, &page.lines);
        let rows = found.iter().flat_map(|c| &c.rows);
        let mixed = |r: &&Row| r.letters.iter().any(|i| page.glyphs[*i].size != page.glyphs[r.letters[0]].size);
        assert_eq!(rows.clone().filter(mixed).count(), 0);
        assert_eq!(rows.map(|r| r.letters.len()).sum::<usize>(), 8);
    }

    #[test]
    fn slanted_words_stay_whole_and_fill_their_box() {
        let mut p = sheet();
        slant(&mut p, [200.0, 300.0], -12.0, "8 янв. — лов! я предупреждал");
        slant(&mut p, [200.0, 500.0], 180.0, "СКЛАД");
        slant(&mut p, [400.0, 500.0], -60.0, "ящик");
        let f = frames(&p);
        assert_eq!(f.iter().map(text).collect::<Vec<_>>(), ["8 янв. — лов! я предупреждал", "СКЛАД", "ящик"]);
        assert_eq!(f.iter().map(|f| f.filled).collect::<Vec<_>>(), [true, true, false]);
        // No line break may come from the program that shows it: the box has room for all in one line.
        let wide: f32 = p.loose.iter().filter(|l| l.angle == -12.0).map(|l| l.width).sum();
        assert!(f[0].rect.width() > 0.98 * wide && f[0].rect.height() < 1.1 * p.loose[0].style.size);
        assert!(f[2].rect.width() > 1.05 * p.loose.iter().rev().take(4).map(|l| l.width).sum::<f32>());
    }

    #[test]
    fn no_program_exchanges_the_sides_of_a_word_at_45_degrees() {
        for (angle, to) in [(45.0, 44.8), (135.0, 135.2), (225.0, 224.8), (315.0, 315.2), (30.0, 30.0)] {
            assert!((near(angle) - to).abs() < 0.01 && !exchanged(near(angle)), "{angle}");
        }
    }

    #[test]
    fn a_stamp_and_a_signature_over_each_other_are_two_things() {
        let mut p = sheet();
        slant(&mut p, [120.0, 130.0], -12.0, "ПОЛУЧЕНО");
        line(&mut p, 60.0, 140.0, 160.0, 140.0);
        let art = |l: f32, t: f32, r: f32, b: f32| crate::pdf::Art {
            rect: Rect { left: l, top: t, right: r, bottom: b },
            bytes: blocks::png(2, 2, &[90; 16]).unwrap(),
            format: Format::Png,
            text: Vec::new(),
            sure: None,
        };
        p.art = vec![art(65.0, 120.0, 135.0, 145.0), art(110.0, 90.0, 210.0, 150.0), art(114.0, 94.0, 206.0, 146.0)];
        let rect = Rect { left: 60.0, top: 90.0, right: 210.0, bottom: 150.0 };
        let mut region = Region::new(Kind::Scene, rect);
        (region.loose, region.art) = ((0..p.loose.len()).collect(), vec![0, 1, 2]);
        let built = build(&Job { page: &p, region: &region, words: &std::rc::Rc::default() }).unwrap();
        let sorts: Vec<Sort> = as_one(built)
            .iter()
            .map(|b| match b {
                Block::Picture(p) => p.sort,
                Block::Frame(f) => f.sort,
                _ => Sort::Plain,
            })
            .collect();
        assert_eq!(sorts, [Sort::Signature, Sort::Stamp, Sort::Stamp]);
    }

    #[test]
    fn walls_part_words_but_not_letters_in_boxes() {
        let mut page = sheet();
        put(&mut page, 100.0, 100.0, "Checked Smith");
        let wall = |x: f32| Rect { left: x, right: x, top: 85.0, bottom: 110.0 };
        let text = |c: Vec<Caption>| c.into_iter().map(|c| text(&c.frame(0.0, 0.0))).collect::<Vec<_>>();
        assert_eq!(text(captions(&page.glyphs, &[wall(137.0)])), ["Checked", "Smith"]);
        let mut page = sheet();
        for (n, ch) in ["S", "M", "I", "T", "H"].iter().enumerate() {
            put(&mut page, 100.0 + 15.0 * n as f32, 100.0, ch);
        }
        let walls: Vec<Rect> = (0..6).map(|n| wall(95.0 + 15.0 * n as f32)).collect();
        assert_eq!(text(captions(&page.glyphs, &walls)), ["SMITH"]);
    }

    #[test]
    fn slanted_and_turned_words_keep_their_place_and_angle() {
        let mut p = sheet();
        slant(&mut p, [200.0, 300.0], -30.0, "ждём ответа");
        slant(&mut p, [500.0, 700.0], -90.0, "вдоль края");
        let f = frames(&p);
        assert_eq!(f.iter().map(text).collect::<Vec<_>>(), ["ждём ответа", "вдоль края"]);
        assert!((f[0].angle + 30.0).abs() < 0.1 && f[0].turn == Turn::None);
        let middle = (f[0].rect.left.midpoint(f[0].rect.right), f[0].rect.top.midpoint(f[0].rect.bottom));
        assert!((middle.0 - 222.0).abs() < 6.0 && (middle.1 - 283.0).abs() < 6.0, "{middle:?}");
        assert!(f[1].angle == 0.0 && f[1].turn == Turn::Up && f[1].rect.height() > 45.0 && f[1].rect.width() < 20.0);
    }

    #[test]
    fn letters_in_boxes_are_a_word() {
        let mut p = sheet();
        for (n, ch) in "ЛИСИЦЫН".chars().enumerate() {
            put(&mut p, 100.0 + 14.0 * n as f32, 100.0, &ch.to_string());
        }
        assert_eq!(frames(&p).iter().map(text).collect::<Vec<_>>(), ["ЛИСИЦЫН"]);
    }
}
