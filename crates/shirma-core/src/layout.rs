//! From letters on a page to a Word document: lines, paragraphs, columns, tables.
//!
//! The goal is easy editing in Word and a look close to the original. No floating frames: translations overflow them.

use crate::docx::Package;
use crate::ocr::superscript;
use crate::pdf::{Glyph, Page, Quality, Rect};
use crate::xml::escape;
use std::fmt::Write;

#[derive(Debug, Clone, PartialEq)]
struct Style {
    size: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    font: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
struct Run {
    text: String,
    style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Align {
    #[default]
    Left,
    Center,
    Right,
    Both,
}

#[derive(Debug, Clone, Default)]
struct Para {
    runs: Vec<Run>,
    align: Align,
    first: f32,
    left: f32,
    before: f32,
    /// Where the right part of the line starts: «г. Минск        14 марта».
    tab: Option<f32>,
    new_page: bool,
    /// The last line reached the edge: the paragraph may continue on the next page.
    open: bool,
}

#[derive(Debug, Clone, Default)]
struct Cell {
    span: usize,
    /// `Some(true)` starts a vertical merge, `Some(false)` continues it.
    merge: Option<bool>,
    blocks: Vec<Block>,
}

#[derive(Debug, Clone)]
enum Block {
    Para(Para),
    Table { widths: Vec<f32>, rows: Vec<Vec<Cell>>, borders: bool },
}

pub use crate::texts::PICTURE;

#[derive(Debug, Clone)]
struct Line {
    glyphs: Vec<Glyph>,
    base: f32,
    size: f32,
}

impl Line {
    fn left(&self) -> f32 {
        self.glyphs.first().map_or(0.0, |g| g.left)
    }
    fn right(&self) -> f32 {
        self.glyphs.iter().map(|g| g.right).fold(0.0, f32::max)
    }
    fn text(&self) -> String {
        let mut out = String::new();
        for g in &self.glyphs {
            if g.gap && !out.is_empty() {
                out.push(' ');
            }
            out.push(g.ch);
        }
        out
    }
    fn first_word(&self) -> f32 {
        let end = self.glyphs.iter().skip(1).position(|g| g.gap).map_or(self.glyphs.len(), |i| i + 1);
        self.glyphs[..end].last().map_or(0.0, |g| g.right) - self.left()
    }
}

/// A Word document from PDF pages.
pub fn document(pages: &[Page]) -> Package {
    let mut pages: Vec<Page> = pages.to_vec();
    // In a scan `ocr` has looked at the image itself, and a doubt about a number is reported there.
    let printed = pages.iter_mut().filter(|p| p.quality != Quality::Seen);
    printed.for_each(|p| footnote_marks(&mut p.glyphs));
    let numbered = take_page_numbers(&mut pages);
    let header = take_repeated(&mut pages);
    let mut out: Vec<Sheet> = Vec::new();
    let mut rest = 0.0;
    for page in &pages {
        let (mut blocks, margins, tail) = page_blocks(page);
        // A page may have gone entirely into a table on the previous one: find the last non-empty page.
        if let Some((last, ..)) = out.iter_mut().rev().find(|p| !p.0.is_empty()) {
            stitch(last, &mut blocks);
            match blocks.first_mut() {
                Some(Block::Para(next)) if continues(last.last(), next) => {
                    if let Some(Block::Para(p)) = last.last_mut() {
                        let next = std::mem::take(next);
                        join(&mut p.runs, next.runs);
                        p.open = next.open;
                    }
                    blocks.remove(0);
                }
                Some(Block::Para(next)) => next.new_page = rest > page.height * 0.3,
                _ => {}
            }
        }
        rest = tail;
        out.push((blocks, (page.width, page.height), margins));
    }
    write(&out, &header, numbered)
}

fn cell_text(cell: &Cell) -> String {
    let mut out = String::new();
    for b in &cell.blocks {
        if let Block::Para(p) = b {
            p.runs.iter().for_each(|r| out.push_str(&r.text));
        }
    }
    out
}

/// A table cut by the end of a page becomes one again.
fn stitch(before: &mut [Block], after: &mut Vec<Block>) {
    let Some(Block::Table { widths, rows, borders: true }) = before.last_mut() else { return };
    let Some(Block::Table { widths: next, rows: more, borders: true }) = after.first_mut() else { return };
    if widths.len() != next.len() || widths.iter().zip(next.iter()).any(|(a, b)| (a - b).abs() > 3.0) {
        return;
    }
    let texts = |row: &[Cell]| row.iter().map(cell_text).collect::<Vec<_>>();
    // The header row is repeated on every page: keep one.
    if rows.len() > 1 && more.len() > 1 && texts(&rows[0]) == texts(&more[0]) {
        more.remove(0);
    }
    if let (Some(last), Some(first)) = (rows.last_mut(), more.first()) {
        let same = last.len() == first.len()
            && last.iter().zip(first).all(|(a, b)| a.span == b.span && a.merge.is_none() && b.merge.is_none());
        let (a, b) = (texts(last), texts(first));
        // A row was cut in the middle: the first cell is empty and the text in another does not look like a beginning.
        let cut = b[0].is_empty() && !a[0].is_empty();
        let goes_on = |(a, b): (&String, &String)| {
            let digits = b.starts_with(|c: char| c.is_ascii_digit()) && b.chars().any(char::is_lowercase);
            !a.is_empty() && !a.ends_with('.') && (b.starts_with(char::is_lowercase) || digits)
        };
        if same && cut && a.iter().zip(&b).any(goes_on) {
            for (to, from) in last.iter_mut().zip(more.remove(0)) {
                let mut from = from.blocks.into_iter();
                if let (Some(Block::Para(p)), Some(Block::Para(_))) = (to.blocks.last_mut(), from.as_slice().first())
                    && let Some(Block::Para(n)) = from.next()
                {
                    join(&mut p.runs, n.runs);
                }
                to.blocks.extend(from);
            }
        }
    }
    rows.append(more);
    after.remove(0);
}

fn continues(last: Option<&Block>, next: &Para) -> bool {
    let Some(Block::Para(p)) = last else { return false };
    let starts_low = next.runs.first().and_then(|r| r.text.chars().next()).is_some_and(char::is_lowercase);
    p.open && starts_low && p.align != Align::Center
}

/// Joins pieces of one paragraph; the hyphenation is removed.
fn join(to: &mut Vec<Run>, from: Vec<Run>) {
    let next = from.first().and_then(|r| r.text.chars().next());
    // A hyphen may be set in another font; then the letter before it is in the previous piece.
    let before = to.iter().rev().flat_map(|r| r.text.chars().rev()).nth(1);
    if let Some(last) = to.last_mut() {
        let hyphen = last.text.ends_with('-');
        if last.text.ends_with('\u{AD}') {
            last.text.pop();
            // PDFium marks every hyphen at the end of a line this way: «Римская-/Корсакова», «63-19-/85».
            if !(before.is_some_and(char::is_lowercase) && next.is_some_and(char::is_lowercase)) {
                last.text.push('-');
            }
        } else if hyphen && before.is_some_and(|c| c.is_ascii_digit()) && next.is_some_and(|c| c.is_ascii_digit()) {
            // A phone number goes on: no space inside.
        } else if hyphen
            && before.is_some_and(char::is_alphabetic)
            && next.is_some_and(|c| c.is_alphabetic() || c.is_ascii_digit())
        {
            // «дого-/вор» is hyphenation; «Сож-/Банк» is part of a name.
            if before.is_some_and(char::is_lowercase) && next.is_some_and(char::is_lowercase) {
                last.text.pop();
            }
        } else {
            last.text.push(' ');
        }
    }
    for run in from {
        match to.last_mut() {
            Some(last) if last.style == run.style => last.text.push_str(&run.text),
            _ => to.push(run),
        }
    }
}

// ---------------------------------------------------------------- headers and footers

/// Page numbers are removed from the text: Word will add them itself.
fn take_page_numbers(pages: &mut [Page]) -> bool {
    if pages.len() < 2 {
        return false;
    }
    let found: Vec<Option<f32>> = pages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let ls = lines(&p.glyphs);
            [ls.first(), ls.last()].into_iter().flatten().find_map(|l| {
                let at_edge = l.base < p.height * 0.1 || l.base > p.height * 0.88;
                let digits: String =
                    l.text().chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '–' | '—')).collect();
                // The number must run in step with the pages: otherwise it may be the document's number.
                let own = digits.parse::<usize>().is_ok_and(|n| n == i + 1 || n == i);
                (at_edge && own).then_some(l.base)
            })
        })
        .collect();
    // The first page often has no number.
    if found.iter().flatten().count() + 1 < pages.len() || found.iter().flatten().count() < 2 {
        return false;
    }
    for (page, base) in pages.iter_mut().zip(found) {
        if let Some(base) = base {
            page.glyphs.retain(|g| (g.base - base).abs() > 2.0);
        }
    }
    true
}

/// The same top line on every page is a header.
fn take_repeated(pages: &mut [Page]) -> Vec<Run> {
    if pages.len() < 3 {
        return Vec::new();
    }
    let tops: Vec<Option<Line>> = pages.iter().map(|p| lines(&p.glyphs).into_iter().next()).collect();
    let Some(Some(top)) = tops.first().cloned() else { return Vec::new() };
    let same = |l: &Option<Line>| l.as_ref().is_some_and(|l| l.text() == top.text() && (l.base - top.base).abs() < 3.0);
    if top.base > pages[0].height * 0.12 || !tops.iter().all(same) {
        return Vec::new();
    }
    for page in pages.iter_mut() {
        page.glyphs.retain(|g| (g.base - top.base).abs() > top.size * 0.35);
    }
    runs(&top, &[])
}

// -------------------------------------------------------------------- page

fn page_blocks(page: &Page) -> (Vec<Block>, [f32; 4], f32) {
    let mut glyphs = page.glyphs.clone();
    let (tables, loose) = grids(&page.lines);
    fill_blanks(&mut glyphs, &loose);
    // Place of a picture: translators mark stamps and signatures this way.
    for r in &page.images {
        if r.right - r.left > 14.0 && r.bottom - r.top > 14.0 {
            for (i, ch) in PICTURE.chars().enumerate() {
                let left = r.left + i as f32 * 5.0;
                let base = r.top.midpoint(r.bottom);
                glyphs.push(Glyph {
                    ch,
                    left,
                    right: left + 5.0,
                    base,
                    size: 10.0,
                    bold: false,
                    italic: false,
                    font: "Arial",
                    gap: i == 0,
                });
            }
        }
    }
    let side = |f: fn(f32, f32) -> f32, from: f32, get: fn(&Glyph) -> f32| glyphs.iter().map(get).fold(from, f);
    let mut left = side(f32::min, page.width, |g| g.left);
    let mut right = side(f32::max, 0.0, |g| g.right);
    let mut top = side(f32::min, page.height, |g| g.base - g.size);
    let mut bottom = side(f32::max, 0.0, |g| g.base);
    for t in &tables {
        left = left.min(t.xs[0]);
        right = right.max(t.xs[t.xs.len() - 1]);
        top = top.min(t.ys[0]);
        bottom = bottom.max(t.ys[t.ys.len() - 1]);
    }
    if right <= left {
        (left, right, top, bottom) = (56.0, page.width - 56.0, 56.0, page.height - 56.0);
    }
    let mut blocks = Vec::new();
    let mut from = f32::MIN;
    for t in &tables {
        let (inside, outside): (Vec<Glyph>, Vec<Glyph>) = glyphs.into_iter().partition(|g| t.holds(g));
        let (above, below): (Vec<Glyph>, Vec<Glyph>) = outside.into_iter().partition(|g| g.base <= t.ys[0] + 2.0);
        blocks.extend(flow(&above, left, right, &loose, from));
        blocks.push(t.block(&inside, &loose));
        from = t.ys[t.ys.len() - 1];
        glyphs = below;
    }
    blocks.extend(flow(&glyphs, left, right, &loose, from));
    for t in &page.turned {
        let style = Style { size: 10.0, bold: false, italic: false, underline: false, font: "Arial" };
        blocks.push(Block::Para(Para { runs: vec![Run { text: t.clone(), style }], ..Para::default() }));
    }
    let margins = [left, page.width - right, top.min(90.0), 50.0].map(|m| m.clamp(20.0, 200.0));
    (blocks, margins, page.height - bottom)
}

/// An empty line meant for text becomes underscores: in a form it gets filled in.
fn fill_blanks(glyphs: &mut Vec<Glyph>, lines: &[Rect]) {
    let mut added = Vec::new();
    for l in lines.iter().filter(|l| l.top == l.bottom && l.right - l.left > 25.0) {
        let near = |g: &&Glyph| (l.top - g.base) > -3.0 && (l.top - g.base) < 5.0;
        let mut taken: Vec<(f32, f32)> = glyphs
            .iter()
            .filter(near)
            .filter(|g| g.right > l.left && g.left < l.right)
            .map(|g| (g.left, g.right))
            .collect();
        // A line under text is an underline, not a blank.
        if taken.iter().map(|(a, b)| b - a).sum::<f32>() > (l.right - l.left) * 0.4 {
            continue;
        }
        let same = glyphs.iter().find(|g| (l.top - g.base).abs() < 5.0).cloned();
        let (base, size) = same.map_or((l.top, 11.0), |g| (g.base, g.size));
        let step = size / 2.0;
        // Everything that will share a line with the underscores keeps its place, or they get between its letters.
        taken.extend(
            glyphs
                .iter()
                .filter(|g| (g.base - base).abs() < 0.4 * size.max(g.size))
                .map(|g| (g.left - 0.2 * g.size, g.right + 0.2 * g.size)),
        );
        taken.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut x = l.left;
        let mut fresh = true;
        while x + step <= l.right {
            let busy = taken.iter().any(|(a, b)| *b > x && *a < x + step);
            if !busy {
                added.push(Glyph {
                    ch: '_',
                    left: x,
                    right: x + step,
                    base,
                    size,
                    bold: false,
                    italic: false,
                    font: "Times New Roman",
                    gap: fresh,
                });
            }
            fresh = busy;
            x += step;
        }
    }
    glyphs.extend(added);
}

/// One or two small raised digits right after a word or a number, ending it, become «¹»: «27 845,60²» must not turn into
/// another sum. Everything is judged by the letters as they stand in the file. Any other raised digit stays ordinary:
/// the rules would not see a part of a document number.
fn footnote_marks(glyphs: &mut [Glyph]) {
    let mut i = 1;
    while i < glyphs.len() {
        let main = glyphs[i - 1].clone();
        let small = |g: &Glyph, before: &Glyph| {
            let rise = (main.base - g.base) / main.size;
            g.ch.is_ascii_digit()
                && g.size < 0.8 * main.size
                && (0.12..0.8).contains(&rise)
                && (g.left - before.right).abs() < 0.35 * main.size
        };
        let run = (i..glyphs.len()).take_while(|&n| small(&glyphs[n], &glyphs[n - 1])).count();
        if !main.ch.is_alphanumeric() || run == 0 {
            i += 1;
            continue;
        }
        let touches = |n: usize| {
            let (g, before) = (glyphs.get(n)?, &glyphs[n - 1]);
            let room = g.left - before.right;
            ((g.base - main.base).abs() < 0.8 * main.size && (-0.5..0.17).contains(&(room / main.size))).then_some(g.ch)
        };
        let ends = match touches(i + run) {
            Some(c) if c.is_alphanumeric() => false,
            // «27²,60», «14²-07»: the number goes on.
            Some(',' | '.' | '-' | '–' | '/' | ':') => !touches(i + run + 1).is_some_and(|c| c.is_ascii_digit()),
            _ => true,
        };
        let mark = run <= 2 && glyphs[i].ch != '0' && ends;
        for g in &mut glyphs[i..i + run] {
            let ch = superscript(g.ch).filter(|_| mark).unwrap_or(g.ch);
            *g = Glyph { ch, base: main.base, size: main.size, ..g.clone() };
        }
        i += run + 1;
    }
}

fn lines(glyphs: &[Glyph]) -> Vec<Line> {
    let mut order: Vec<&Glyph> = glyphs.iter().collect();
    order.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut out: Vec<Line> = Vec::new();
    for g in order {
        match out.last_mut() {
            // Superscripts and subscripts stay in their own line.
            Some(l) if g.base - l.base < 0.4 * l.size.max(g.size) => {
                l.glyphs.push(g.clone());
                if g.size > l.size {
                    l.size = g.size;
                }
            }
            _ => out.push(Line { glyphs: vec![g.clone()], base: g.base, size: g.size }),
        }
    }
    for l in &mut out {
        l.glyphs.sort_by(|a, b| a.left.total_cmp(&b.left));
        for i in 1..l.glyphs.len() {
            // A character in another font may have landed between letters, so distances are measured after sorting.
            let room = (l.glyphs[i].left - l.glyphs[i - 1].right) / l.size;
            l.glyphs[i].gap = room > if l.glyphs[i].gap { 0.05 } else { 0.17 };
        }
    }
    out
}

// --------------------------------------------------------------------- columns

/// Empty vertical strips inside lines.
fn gutters(lines: &[Line]) -> Vec<(f32, f32)> {
    let size = lines.iter().map(|l| l.size).fold(0.0, f32::max);
    let mut spans: Vec<(f32, f32)> = lines.iter().flat_map(|l| l.glyphs.iter().map(|g| (g.left, g.right))).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut end = spans.first().map_or(0.0, |s| s.1);
    for (a, b) in spans {
        if a - end >= (1.2 * size).max(10.0) {
            out.push((end, a));
        }
        end = end.max(b);
    }
    out
}

fn flow(glyphs: &[Glyph], left: f32, right: f32, rules: &[Rect], from: f32) -> Vec<Block> {
    let ls = lines(glyphs);
    let mut out = Vec::new();
    let mut plain = 0;
    let mut i = 0;
    while i < ls.len() {
        let mut end = i;
        while end < ls.len() && !gutters(&ls[i..=end]).is_empty() {
            end += 1;
        }
        // End of the columns: next comes a line only on the left and indented, which is already the next paragraph.
        while end > i + 1 {
            let edge = gutters(&ls[i..end])[0].0;
            let last = &ls[end - 1];
            let pitch = last.base - ls[end - 2].base;
            if last.right() <= edge + 1.0 && pitch > 1.7 * last.size { end -= 1 } else { break }
        }
        let run = &ls[i..end];
        let gaps = gutters(run);
        let both = |l: &&Line| gaps.iter().any(|g| l.left() < g.0 && l.right() > g.1);
        if !gaps.is_empty() && (run.iter().filter(both).count() >= 2 || run.len() >= 4) && both(&&run[0]) {
            let above = if plain > 0 { ls[plain - 1].base } else { from };
            out.extend(paragraphs(&ls[plain..i], left, right, rules, above));
            out.push(columns(run, &gaps, left, right, rules));
            plain = end;
            i = end;
        } else {
            i += 1;
        }
    }
    let above = if plain > 0 { ls[plain - 1].base } else { from };
    out.extend(paragraphs(&ls[plain..], left, right, rules, above));
    out
}

fn columns(run: &[Line], gaps: &[(f32, f32)], left: f32, right: f32, rules: &[Rect]) -> Block {
    let mut xs = vec![left.min(run.iter().map(Line::left).fold(f32::MAX, f32::min))];
    xs.extend(gaps.iter().map(|g| g.1 - 4.0));
    xs.push(right.max(run.iter().map(Line::right).fold(0.0, f32::max)));
    let widths: Vec<f32> = xs.windows(2).map(|w| w[1] - w[0]).collect();
    let part = |ls: &[Line], n: usize| -> Vec<Glyph> {
        let here = |g: &&Glyph| g.left >= xs[n] - 0.5 && (g.left < xs[n + 1] - 0.5 || n + 2 == xs.len());
        ls.iter().flat_map(|l| l.glyphs.iter().filter(here).cloned()).collect()
    };
    // Text that fills the column almost completely is running text. Otherwise these are rows of a table without lines.
    let dense = |n: usize| {
        let edge = if n < gaps.len() { gaps[n].0 } else { xs[n + 1] };
        let mut wide: Vec<f32> = run
            .iter()
            .filter_map(|l| {
                let g: Vec<Glyph> = part(std::slice::from_ref(l), n);
                Some((g.last()?.right - g.first()?.left) / (edge - xs[n]).max(1.0))
            })
            .collect();
        wide.sort_by(f32::total_cmp);
        wide.len() >= 3 && wide[wide.len() / 2] > 0.7
    };
    let flowing = gaps.len() == 1 && dense(0) && dense(1);
    let mut starts = vec![0];
    if !flowing {
        for (i, l) in run.iter().enumerate().skip(1) {
            let filled = (0..widths.len()).filter(|n| !part(std::slice::from_ref(l), *n).is_empty()).count();
            if filled >= 2 && !part(std::slice::from_ref(l), 0).is_empty() {
                starts.push(i);
            }
        }
    }
    starts.push(run.len());
    let rows = starts
        .windows(2)
        .map(|w| {
            (0..widths.len())
                .map(|n| {
                    let edge = if n < gaps.len() { gaps[n].0 } else { xs[n + 1] };
                    let from = if n == 0 { xs[0] } else { gaps[n - 1].1 };
                    let blocks = flow(&part(&run[w[0]..w[1]], n), from, edge, rules, f32::MIN);
                    Cell { span: 1, merge: None, blocks }
                })
                .collect()
        })
        .collect();
    Block::Table { widths, rows, borders: false }
}

// ---------------------------------------------------------------------- paragraphs

fn marker(text: &str) -> bool {
    let word = text.split(' ').next().unwrap_or_default();
    if matches!(word, "-" | "–" | "—" | "•" | "·" | "▪" | "●" | "○" | "*") {
        return true;
    }
    let body = word.trim_end_matches(['.', ')']);
    let numbers = body.split('.').all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    let letter = word.ends_with(')') && body.chars().count() == 1;
    numbers && (word.len() > body.len() || body.contains('.')) || letter
}

fn paragraphs(ls: &[Line], left: f32, right: f32, rules: &[Rect], from: f32) -> Vec<Block> {
    let width = (right - left).max(1.0);
    let mut pitches: Vec<f32> = ls.windows(2).map(|w| (w[1].base - w[0].base) / w[0].size.max(1.0)).collect();
    pitches.sort_by(f32::total_cmp);
    // The usual line spacing is the lower quartile: large gaps between paragraphs do not distort it.
    let pitch = pitches.get(pitches.len() / 4).copied().unwrap_or(1.2).clamp(0.9, 2.2);
    let mut groups: Vec<Vec<&Line>> = Vec::new();
    for l in ls {
        let fresh = groups.last().is_none_or(|g| {
            let (first, prev) = (g[0], g[g.len() - 1]);
            let text = prev.text();
            let split = has_tab(prev) || has_tab(l);
            let far = l.base - prev.base > (pitch * 1.3).max(pitch + 0.25) * prev.size.max(l.size);
            let fits = prev.right() + 0.3 * l.size + l.first_word() < right - width * 0.03;
            let shift = l.left() - prev.left();
            let indent = shift > 8.0 && g.len() > 1 || shift > 8.0 && !marker(&text) && !centered(prev, left, right);
            let look = (l.size - prev.size).abs() > 1.0;
            let ended = text.ends_with(['.', ';', ':']);
            split || far || look || fits || indent || marker(&l.text()) && (ended || l.left() <= first.left() + 1.0)
        });
        match groups.last_mut() {
            Some(g) if !fresh => g.push(l),
            _ => groups.push(vec![l]),
        }
    }
    let mut out = Vec::new();
    let mut above = from;
    for g in groups {
        let (first, last) = (g[0], g[g.len() - 1]);
        let mut p = Para::default();
        for l in &g {
            join(&mut p.runs, runs(l, rules));
        }
        let rest = g[1..].iter().map(|l| l.left()).fold(f32::MAX, f32::min);
        let body = if g.len() > 1 { rest } else { first.left() };
        if g.iter().all(|l| centered(l, left, right)) {
            p.align = Align::Center;
        } else if g.iter().all(|l| right - l.right() < 3.0 && l.left() - left > width * 0.3) {
            p.align = Align::Right;
        } else {
            if g.len() > 1 && g[..g.len() - 1].iter().all(|l| right - l.right() < 3.0) {
                p.align = Align::Both;
            }
            // A single line with a small indent is a first-line indent.
            let own = if g.len() == 1 && body - left < 60.0 { left } else { body };
            p.left = (own - left).max(0.0);
            p.first = first.left() - own.max(left);
        }
        if has_tab(first) {
            let gap = widest(first).map_or(0, |(i, _)| i);
            let at = first.glyphs[gap].left;
            p.tab = Some(if right - first.right() < 6.0 { -(right - left) } else { at - left });
        }
        if above > f32::MIN / 2.0 {
            p.before = (first.base - above - pitch * first.size).clamp(0.0, 60.0);
        }
        p.open = last.right() > right - width * 0.12 && !last.text().ends_with(['.', ';', ':']);
        above = last.base;
        out.push(Block::Para(p));
    }
    out
}

fn centered(l: &Line, left: f32, right: f32) -> bool {
    let (a, b) = (l.left() - left, right - l.right());
    a > (right - left) * 0.05 && (a - b).abs() < ((right - left) * 0.03).max(4.0)
}

/// The widest gap in a line and the number of the letter after it.
fn widest(l: &Line) -> Option<(usize, f32)> {
    (1..l.glyphs.len())
        .map(|i| (i, l.glyphs[i].left - l.glyphs[i - 1].right))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|(_, gap)| *gap > (2.5 * l.size).max(24.0))
}

fn has_tab(l: &Line) -> bool {
    widest(l).is_some()
}

fn runs(l: &Line, rules: &[Rect]) -> Vec<Run> {
    let tab = widest(l).map(|(i, _)| i);
    let mut out: Vec<Run> = Vec::new();
    for (i, g) in l.glyphs.iter().enumerate() {
        let middle = g.left.midpoint(g.right);
        let under = |r: &Rect| {
            r.top == r.bottom && r.left <= middle && r.right >= middle && r.top - g.base > -0.5 && r.top - g.base < 4.0
        };
        let style = Style {
            size: (g.size * 2.0).round() / 2.0,
            bold: g.bold,
            italic: g.italic,
            underline: g.ch != '_' && rules.iter().any(under),
            font: g.font,
        };
        let space = if tab == Some(i) {
            "\t"
        } else if g.gap && i > 0 {
            " "
        } else {
            ""
        };
        match out.last_mut() {
            Some(r) if r.style == style => {
                r.text.push_str(space);
                r.text.push(g.ch);
            }
            _ => {
                if let Some(r) = out.last_mut() {
                    r.text.push_str(space);
                }
                out.push(Run { text: g.ch.to_string(), style });
            }
        }
    }
    out
}

// --------------------------------------------------------------------- tables

struct Grid {
    xs: Vec<f32>,
    ys: Vec<f32>,
    lines: Vec<Rect>,
}

const TOUCH: f32 = 3.0;

fn cluster(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    let mut out: Vec<f32> = Vec::new();
    for v in values {
        if out.last().is_none_or(|l| v - l > TOUCH) {
            out.push(v);
        }
    }
    out
}

/// Grids made of connected lines, and the lines left on their own.
fn grids(lines: &[Rect]) -> (Vec<Grid>, Vec<Rect>) {
    let touch = |a: &Rect, b: &Rect| {
        a.left <= b.right + TOUCH && b.left <= a.right + TOUCH && a.top <= b.bottom + TOUCH && b.top <= a.bottom + TOUCH
    };
    let mut group: Vec<usize> = (0..lines.len()).collect();
    // A drawing of thousands of lines is not a table; without a limit parsing would take minutes.
    if lines.len() > 6000 {
        return (Vec::new(), Vec::new());
    }
    for i in 0..lines.len() {
        for j in 0..i {
            if group[i] != group[j] && touch(&lines[i], &lines[j]) {
                let (a, b) = (group[i], group[j]);
                group.iter_mut().filter(|g| **g == a).for_each(|g| *g = b);
            }
        }
    }
    let mut names = group.clone();
    names.sort_unstable();
    names.dedup();
    let (mut tables, mut loose) = (Vec::new(), Vec::new());
    for n in names {
        let own: Vec<Rect> = lines.iter().zip(&group).filter(|(_, g)| **g == n).map(|(l, _)| *l).collect();
        let vertical = own.iter().any(|l| l.bottom - l.top > 8.0);
        let xs = cluster(own.iter().flat_map(|l| [l.left, l.right]).collect());
        let ys = cluster(own.iter().flat_map(|l| [l.top, l.bottom]).collect());
        if vertical && xs.len() > 1 && ys.len() > 1 {
            tables.push(Grid { xs, ys, lines: own });
        } else {
            loose.extend(own);
        }
    }
    tables.sort_by(|a, b| a.ys[0].total_cmp(&b.ys[0]));
    // A frame inside another frame: the inner one is not built separately.
    let mut out: Vec<Grid> = Vec::new();
    for t in tables {
        let end = |g: &Grid| g.ys[g.ys.len() - 1];
        if out.last().is_none_or(|p| t.ys[0] >= end(p) - TOUCH) {
            out.push(t);
        }
    }
    (out, loose)
}

impl Grid {
    fn holds(&self, g: &Glyph) -> bool {
        let (x, y) = (g.left.midpoint(g.right), g.base - g.size * 0.3);
        x >= self.xs[0] - 1.0
            && x <= self.xs[self.xs.len() - 1] + 1.0
            && y >= self.ys[0]
            && y <= self.ys[self.ys.len() - 1]
    }

    /// Whether there is a line between neighbouring cells.
    fn wall(&self, vertical: bool, at: f32, from: f32, to: f32) -> bool {
        let middle = from.midpoint(to);
        self.lines.iter().any(|l| {
            if vertical {
                l.bottom - l.top > 1.0 && (l.left - at).abs() <= TOUCH && l.top <= middle && l.bottom >= middle
            } else {
                l.right - l.left > 1.0 && (l.top - at).abs() <= TOUCH && l.left <= middle && l.right >= middle
            }
        })
    }

    fn block(&self, glyphs: &[Glyph], rules: &[Rect]) -> Block {
        let (cols, rows) = (self.xs.len() - 1, self.ys.len() - 1);
        let mut owner: Vec<Option<(usize, usize)>> = vec![None; cols * rows];
        let mut size = vec![(1, 1); cols * rows];
        for r in 0..rows {
            for c in 0..cols {
                if owner[r * cols + c].is_some() {
                    continue;
                }
                let (mut w, mut h) = (1, 1);
                while c + w < cols
                    && owner[r * cols + c + w].is_none()
                    && !self.wall(true, self.xs[c + w], self.ys[r], self.ys[r + 1])
                {
                    w += 1;
                }
                while r + h < rows
                    && (c..c + w).all(|x| {
                        owner[(r + h) * cols + x].is_none()
                            && !self.wall(false, self.ys[r + h], self.xs[x], self.xs[x + 1])
                    })
                    && (c + 1..c + w).all(|x| !self.wall(true, self.xs[x], self.ys[r + h], self.ys[r + h + 1]))
                {
                    h += 1;
                }
                size[r * cols + c] = (w, h);
                for y in r..r + h {
                    for x in c..c + w {
                        owner[y * cols + x] = Some((r, c));
                    }
                }
            }
        }
        // Each letter goes into exactly one cell: by the last border to the left of it and above it.
        let mut content: Vec<Vec<Glyph>> = vec![Vec::new(); cols * rows];
        for g in glyphs {
            let (x, y) = (g.left.midpoint(g.right), g.base - g.size * 0.3);
            let c = self.xs[1..cols].iter().filter(|v| **v <= x).count();
            let r = self.ys[1..rows].iter().filter(|v| **v <= y).count();
            let (r, c) = owner[r * cols + c].unwrap_or((r, c));
            content[r * cols + c].push(g.clone());
        }
        let mut out = Vec::new();
        for r in 0..rows {
            let mut row = Vec::new();
            let mut c = 0;
            while c < cols {
                let (top, left) = owner[r * cols + c].unwrap_or((r, c));
                let (w, h) = size[top * cols + left];
                let blocks = if top == r {
                    let inside = &content[r * cols + c];
                    let pad = inside.iter().map(|g| g.left - self.xs[c]).fold(6.0, f32::min).max(0.0);
                    flow(inside, self.xs[c] + pad, self.xs[c + w] - pad, rules, f32::MIN)
                } else {
                    Vec::new()
                };
                row.push(Cell { span: w, merge: (h > 1).then_some(top == r), blocks });
                c += w;
            }
            out.push(row);
        }
        Block::Table { widths: self.xs.windows(2).map(|w| w[1] - w[0]).collect(), rows: out, borders: true }
    }
}

// ---------------------------------------------------------------------- output

fn twips(points: f32) -> i32 {
    (points * 20.0).round() as i32
}

fn write_runs(out: &mut String, runs: &[Run]) {
    for r in runs {
        let s = &r.style;
        let _ = write!(out, "<w:r><w:rPr><w:rFonts w:ascii=\"{0}\" w:hAnsi=\"{0}\" w:cs=\"{0}\"/>", s.font);
        for (on, tag) in [(s.bold, "<w:b/>"), (s.italic, "<w:i/>")] {
            if on {
                out.push_str(tag);
            }
        }
        let half = ((s.size * 2.0).round() as i32).clamp(8, 144);
        let _ = write!(out, "<w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/>");
        if s.underline {
            out.push_str("<w:u w:val=\"single\"/>");
        }
        out.push_str("</w:rPr>");
        for (i, part) in r.text.split('\t').enumerate() {
            if i > 0 {
                out.push_str("<w:tab/>");
            }
            if !part.is_empty() {
                let _ = write!(out, "<w:t xml:space=\"preserve\">{}</w:t>", escape(part));
            }
        }
        out.push_str("</w:r>");
    }
}

fn write_para(out: &mut String, p: &Para, section: &str) {
    out.push_str("<w:p><w:pPr>");
    if p.new_page {
        out.push_str("<w:pageBreakBefore/>");
    }
    if let Some(at) = p.tab {
        let kind = if at < 0.0 { "right" } else { "left" };
        let _ = write!(out, "<w:tabs><w:tab w:val=\"{kind}\" w:pos=\"{}\"/></w:tabs>", twips(at.abs()));
    }
    let _ = write!(out, "<w:spacing w:before=\"{}\" w:after=\"0\"/>", twips(p.before));
    let first = if p.first < 0.0 { "hanging" } else { "firstLine" };
    let _ = write!(out, "<w:ind w:left=\"{}\" w:{first}=\"{}\"/>", twips(p.left), twips(p.first.abs()));
    let align = match p.align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Both => "both",
    };
    let _ = write!(out, "<w:jc w:val=\"{align}\"/>{section}</w:pPr>");
    write_runs(out, &p.runs);
    out.push_str("</w:p>");
}

fn write_blocks(out: &mut String, blocks: &[Block]) {
    for (i, b) in blocks.iter().enumerate() {
        match b {
            Block::Para(p) => write_para(out, p, ""),
            Block::Table { widths, rows, borders } => {
                let line = if *borders { "single" } else { "nil" };
                out.push_str("<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/><w:tblBorders>");
                for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                    let _ = write!(out, "<w:{side} w:val=\"{line}\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>");
                }
                out.push_str("</w:tblBorders><w:tblLayout w:type=\"fixed\"/>");
                if !borders {
                    out.push_str("<w:tblCellMar><w:left w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"100\" w:type=\"dxa\"/></w:tblCellMar>");
                }
                out.push_str("</w:tblPr><w:tblGrid>");
                for w in widths {
                    let _ = write!(out, "<w:gridCol w:w=\"{}\"/>", twips(*w));
                }
                out.push_str("</w:tblGrid>");
                for row in rows {
                    out.push_str("<w:tr>");
                    let mut at = 0;
                    for cell in row {
                        let width: f32 = widths[at..at + cell.span].iter().sum();
                        at += cell.span;
                        let _ = write!(out, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", twips(width));
                        if cell.span > 1 {
                            let _ = write!(out, "<w:gridSpan w:val=\"{}\"/>", cell.span);
                        }
                        match cell.merge {
                            Some(true) => out.push_str("<w:vMerge w:val=\"restart\"/>"),
                            Some(false) => out.push_str("<w:vMerge/>"),
                            None => {}
                        }
                        out.push_str("</w:tcPr>");
                        write_blocks(out, &cell.blocks);
                        // A cell must end with a paragraph.
                        if !matches!(cell.blocks.last(), Some(Block::Para(_))) {
                            out.push_str("<w:p/>");
                        }
                        out.push_str("</w:tc>");
                    }
                    out.push_str("</w:tr>");
                }
                out.push_str("</w:tbl>");
                // Word would merge two tables in a row into one.
                if matches!(blocks.get(i + 1), Some(Block::Table { .. })) {
                    out.push_str("<w:p/>");
                }
            }
        }
    }
}

type Sheet = (Vec<Block>, (f32, f32), [f32; 4]);

fn write(pages: &[Sheet], header: &[Run], numbered: bool) -> Package {
    let mut body = String::new();
    let mut links = String::new();
    if !header.is_empty() {
        links.push_str("<w:headerReference w:type=\"default\" r:id=\"rId1\"/>");
    }
    if numbered {
        links.push_str("<w:footerReference w:type=\"default\" r:id=\"rId2\"/>");
    }
    let mut i = 0;
    while i < pages.len() {
        let size = pages[i].1;
        let same = |p: &Sheet| (p.1.0 - size.0).abs() < 2.0 && (p.1.1 - size.1).abs() < 2.0;
        let end = i + pages[i..].iter().take_while(|p| same(p)).count();
        let margin = |n: usize| twips(pages[i..end].iter().map(|p| p.2[n]).fold(f32::MAX, f32::min));
        let landscape = if size.0 > size.1 { " w:orient=\"landscape\"" } else { "" };
        let section = format!(
            "<w:sectPr>{links}<w:pgSz w:w=\"{}\" w:h=\"{}\"{landscape}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"400\" w:footer=\"400\" w:gutter=\"0\"/></w:sectPr>",
            twips(size.0),
            twips(size.1),
            margin(2),
            margin(1),
            margin(3),
            margin(0),
        );
        for (n, (blocks, ..)) in pages[i..end].iter().enumerate() {
            // Tables at a page break are not joined: their columns may differ.
            if n > 0 && matches!(blocks.first(), Some(Block::Table { .. })) {
                body.push_str("<w:p/>");
            }
            write_blocks(&mut body, blocks);
        }
        if end == pages.len() {
            body.push_str("<w:p/>");
            body.push_str(&section);
        } else {
            write_para(&mut body, &Para::default(), &section);
        }
        i = end;
    }
    let mut pkg = Package::plain(&[]);
    let word = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let xmlns = format!("xmlns:w=\"{word}\" xmlns:r=\"{office}\"");
    pkg.set("word/document.xml", format!("<w:document {xmlns}><w:body>{body}</w:body></w:document>").into_bytes());
    let mut rels = String::new();
    if !header.is_empty() {
        let mut text = format!("<w:hdr {xmlns}>");
        write_para(&mut text, &Para { runs: header.to_vec(), ..Para::default() }, "");
        text.push_str("</w:hdr>");
        pkg.attach("header", &text, &mut rels, 1);
    }
    if numbered {
        let text = format!(
            "<w:ftr {xmlns}><w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p></w:ftr>"
        );
        pkg.attach("footer", &text, &mut rels, 2);
    }
    if !rels.is_empty() {
        pkg.add(
            "word/_rels/document.xml.rels",
            format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}</Relationships>")
                .into_bytes(),
        );
    }
    pkg
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line set in letters 5 points wide.
    fn put(page: &mut Page, x: f32, base: f32, text: &str) {
        let mut gap = false;
        for (i, ch) in text.chars().enumerate() {
            if ch == ' ' {
                gap = true;
                continue;
            }
            let left = x + i as f32 * 5.0;
            page.glyphs.push(Glyph {
                ch,
                left,
                right: left + 5.0,
                base,
                size: 10.0,
                bold: false,
                italic: false,
                font: "Arial",
                gap: std::mem::take(&mut gap),
            });
        }
    }

    fn sheet() -> Page {
        Page { width: 595.0, height: 842.0, ..Page::default() }
    }

    fn texts(pages: &[Page]) -> Vec<String> {
        let pkg = Package::read(&document(pages).write().unwrap()).unwrap();
        pkg.paragraphs()
            .unwrap()
            .into_iter()
            .map(|p| p.text)
            .filter(|t| !t.trim().is_empty() && t != " PAGE ")
            .collect()
    }

    #[test]
    fn lines_become_paragraphs_and_hyphens_go() {
        let mut p = sheet();
        put(&mut p, 50.0, 100.0, "Продавец Иванов Иван Иванович обязуется передать дого-");
        put(&mut p, 50.0, 112.0, "ворную квартиру покупателю, а банк «Сож-Банк» и Сож-");
        put(&mut p, 50.0, 124.0, "Банк принять её.");
        put(&mut p, 50.0, 136.0, "2. Цена квартиры сто рублей и ещё немного сверх этого");
        assert_eq!(
            texts(&[p]),
            [
                "Продавец Иванов Иван Иванович обязуется передать договорную квартиру покупателю, а банк «Сож-Банк» и Сож-Банк принять её.",
                "2. Цена квартиры сто рублей и ещё немного сверх этого"
            ]
        );
    }

    #[test]
    fn a_sign_of_another_font_does_not_leave_a_space() {
        let mut p = sheet();
        put(&mut p, 50.0, 100.0, "далее  Продавец");
        put(&mut p, 80.0, 100.0, "«");
        assert_eq!(texts(&[p]), ["далее «Продавец"]);
    }

    #[test]
    fn a_footnote_mark_is_not_a_part_of_the_sum() {
        // An ordinary rise and a high one, a mark of two digits.
        for rise in [2.0, 5.0] {
            let mut p = sheet();
            put(&mut p, 50.0, 100.0, "Сумма 27 845,60");
            let end = p.glyphs.len();
            put(&mut p, 125.0, 100.0 - rise, "12");
            for g in &mut p.glyphs[end..] {
                g.size = 6.0;
            }
            put(&mut p, 140.0, 100.0, "рублей");
            assert_eq!(texts(&[p]), ["Сумма 27 845,60¹² рублей"]);
        }
    }

    #[test]
    fn a_raised_digit_inside_a_number_stays_a_digit() {
        // The text, which letters of it are small and raised, and what must come out.
        for (text, raised, wanted) in [
            ("МР 2847561", 9..10, "МР 284756¹"),
            ("МР 2847561", 5..6, "МР 2847561"),
            ("МР 2847561", 7..10, "МР 2847561"),
            ("14.07.1985", 1..2, "14.07.1985"),
            ("14.07.1985", 4..5, "14.07.1985"),
            ("рублей10,", 6..8, "рублей¹⁰,"),
            ("рублей01", 6..8, "рублей01"),
        ] {
            let mut p = sheet();
            put(&mut p, 50.0, 100.0, text);
            let spaces = text.chars().take(raised.start).filter(|c| *c == ' ').count();
            for g in &mut p.glyphs[raised.start - spaces..raised.end - spaces] {
                (g.size, g.base) = (6.0, 96.0);
            }
            assert_eq!(texts(&[p]), [wanted]);
        }
    }

    #[test]
    fn a_name_and_a_number_keep_their_hyphen_at_the_end_of_a_line() {
        let mut p = sheet();
        put(&mut p, 50.0, 100.0, "Договор подписала гражданка Римская\u{AD}");
        put(&mut p, 50.0, 112.0, "Корсакова, телефон для связи 63-19\u{AD}");
        put(&mut p, 50.0, 124.0, "85, другой номер для связи 63-19-");
        put(&mut p, 50.0, 136.0, "86, живёт в городе Витебске, дого\u{AD}");
        put(&mut p, 50.0, 148.0, "вор прочла");
        assert_eq!(
            texts(&[p]),
            [
                "Договор подписала гражданка Римская-Корсакова, телефон для связи 63-19-85, другой номер для связи 63-19-86, живёт в городе Витебске, договор прочла"
            ]
        );
    }

    #[test]
    fn blanks_do_not_split_a_word() {
        let mut p = sheet();
        put(&mut p, 50.0, 100.0, "Г а р а ч а я");
        p.lines.push(Rect { left: 40.0, right: 400.0, top: 106.0, bottom: 106.0 });
        put(&mut p, 300.0, 103.0, "м");
        assert!(!texts(&[p]).concat().contains("Г_"));
    }

    #[test]
    fn hyphen_of_another_font_still_joins() {
        let mut p = sheet();
        put(&mut p, 50.0, 100.0, "Оплата производится на счёт в банке ОАО «Сож-");
        put(&mut p, 50.0, 112.0, "Банк», город Гомель");
        for g in p.glyphs.iter_mut().filter(|g| g.ch == '-') {
            g.font = "Cambria";
        }
        assert_eq!(texts(&[p]), ["Оплата производится на счёт в банке ОАО «Сож-Банк», город Гомель"]);
    }

    #[test]
    fn two_columns_are_read_one_after_another() {
        let mut p = sheet();
        put(
            &mut p,
            50.0,
            80.0,
            "Договор между двумя сторонами на двух языках сразу, полная строка текста во всю ширину",
        );
        for (i, (a, b)) in [
            ("Продавец продаёт дом большой", "The seller sells the big old"),
            ("и сад Иванову Ивану Ивановичу", "house and garden to Ivanov "),
            ("вместе с забором и калиткой", "with the fence and the gate"),
        ]
        .iter()
        .enumerate()
        {
            put(&mut p, 50.0, 100.0 + i as f32 * 12.0, a);
            put(&mut p, 320.0, 100.0 + i as f32 * 12.0, b);
        }
        let t = texts(&[p]);
        assert_eq!(t[1], "Продавец продаёт дом большой и сад Иванову Ивану Ивановичу вместе с забором и калиткой");
        assert!(t[2].starts_with("The seller sells the big old house and garden to Ivanov"), "{t:?}");
    }

    #[test]
    fn grid_with_merged_cells_becomes_a_table() {
        let mut p = sheet();
        let mut h = |y, a, b| p.lines.push(Rect { left: a, right: b, top: y, bottom: y });
        h(100.0, 50.0, 350.0);
        h(120.0, 50.0, 350.0);
        h(140.0, 150.0, 350.0);
        h(160.0, 50.0, 350.0);
        for (x, a) in [(50.0, 100.0), (150.0, 120.0), (250.0, 120.0), (350.0, 100.0)] {
            p.lines.push(Rect { left: x, right: x, top: a, bottom: 160.0 });
        }
        put(&mut p, 160.0, 113.0, "Расчёт");
        put(&mut p, 55.0, 133.0, "Иванов");
        for (x, y, t) in [(155.0, 133.0, "10"), (255.0, 133.0, "20"), (155.0, 153.0, "30"), (255.0, 153.0, "40")] {
            put(&mut p, x, y, t);
        }
        assert_eq!(texts(std::slice::from_ref(&p)), ["Расчёт", "Иванов", "10", "20", "30", "40"]);
        let xml = document(&[p]);
        let xml = xml.part_str("word/document.xml").unwrap();
        assert!(xml.contains("<w:gridSpan w:val=\"3\"/>") && xml.contains("<w:vMerge w:val=\"restart\"/>"));
    }

    #[test]
    fn a_table_cut_by_the_page_is_one_table() {
        let sheet_with = |rows: &[(&str, &str)]| {
            let mut p = sheet();
            for x in [50.0, 100.0, 300.0] {
                p.lines.push(Rect { left: x, right: x, top: 50.0, bottom: 50.0 + rows.len() as f32 * 20.0 });
            }
            for i in 0..=rows.len() {
                let y = 50.0 + i as f32 * 20.0;
                p.lines.push(Rect { left: 50.0, right: 300.0, top: y, bottom: y });
            }
            for (i, (a, b)) in rows.iter().enumerate() {
                put(&mut p, 55.0, 64.0 + i as f32 * 20.0, a);
                put(&mut p, 105.0, 64.0 + i as f32 * 20.0, b);
            }
            p
        };
        let one = sheet_with(&[("№", "Работы"), ("1", "Устройство новой")]);
        let two = sheet_with(&[("№", "Работы"), ("", "перегородки"), ("2", "Окраска")]);
        assert_eq!(texts(&[one, two]), ["№", "Работы", "1", "Устройство новой перегородки", "2", "Окраска"]);
    }

    #[test]
    fn signature_line_and_wide_gap_survive() {
        let mut p = sheet();
        put(&mut p, 50.0, 100.0, "г. Минск");
        put(&mut p, 450.0, 100.0, "14 марта 2024 г.");
        put(&mut p, 50.0, 200.0, "Подпись");
        p.lines.push(Rect { left: 100.0, right: 200.0, top: 201.0, bottom: 201.0 });
        let t = texts(&[p]);
        assert_eq!(t[0], "г. Минск\t14 марта 2024 г.");
        assert!(t[1].starts_with("Подпись ____"), "{t:?}");
    }

    #[test]
    fn every_letter_is_kept() {
        // Letters in random places: the layout may be anything, but not one letter may be lost.
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for _ in 0..60 {
            let mut p = sheet();
            for _ in 0..40 {
                put(&mut p, next(500) as f32, 30.0 + next(780) as f32, "Код7");
            }
            for _ in 0..12 {
                let (x, y) = (next(400) as f32, next(700) as f32);
                p.lines.push(Rect { left: x, right: x + 150.0, top: y, bottom: y });
                p.lines.push(Rect { left: x, right: x, top: y, bottom: y + 100.0 });
            }
            let all: String = texts(&[p]).concat();
            assert_eq!(all.chars().filter(|c| c.is_alphanumeric()).count(), 160);
        }
    }

    #[test]
    fn page_numbers_go_and_a_paragraph_crosses_the_page() {
        let mut pages = Vec::new();
        for (i, t) in ["Покупатель обязуется уплатить всю сумму договора и", "все налоги по нему. Точка.", "Конец."]
            .iter()
            .enumerate()
        {
            let mut p = sheet();
            put(&mut p, 50.0, 750.0, t);
            put(&mut p, 290.0, 810.0, &(i + 1).to_string());
            pages.push(p);
        }
        let t = texts(&pages);
        assert_eq!(t[0], "Покупатель обязуется уплатить всю сумму договора и все налоги по нему. Точка.");
        assert_eq!(t.len(), 2, "{t:?}");
    }
}
