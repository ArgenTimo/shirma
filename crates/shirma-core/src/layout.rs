//! From letters on a page to a Word document: lines, paragraphs, columns, tables, pictures.
//!
//! The goal is easy editing in Word and a look close to the original. No floating frames: translations overflow them.
//! The place of every line is known, so the room before a paragraph is counted from where Word will have got to.

use crate::blocks::{
    self, Align, Block, Cell, Color, Content, Edge, Format, Leader, Origin, PAGE, PAGES, Para, Picture, Pitch, Place,
    Raise, Run, Section, Shows, Sort, Stand, Style, Tab, TabKind, Table, Turn,
};
use crate::docx::Package;
use crate::fonts;
use crate::lang::Take;
use crate::ocr::superscript;
use crate::pdf::{Art, Aside, Glyph, Page, Pen, Quality, Rect, Slot};
use crate::plain::Plain;
use crate::vault::{Form, Languages, LeftOut};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
use std::rc::Rc;

pub use crate::texts::PICTURE;

/// Stands among the letters for a line drawn to be written on.
const BLANK: char = '\u{F8F2}';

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
    /// Height of the letters above the base and of the whole line, as Word counts them for these fonts.
    fn metrics(&self) -> (f32, f32) {
        let (mut up, mut down) = (0.0f32, 0.0f32);
        for g in self.glyphs.iter().filter(|g| g.ch != BLANK) {
            let (line, below) = fonts::line(g.font);
            // A raised sign is written with the size of the text around it.
            let size = if g.size < 0.8 * self.size { self.size * 0.8 } else { g.size };
            up = up.max((line - below) * size);
            down = down.max(below * size);
        }
        if up == 0.0 { (0.93 * self.size, 1.15 * self.size) } else { (up, up + down) }
    }
    fn top(&self) -> f32 {
        self.base - self.metrics().0
    }
    fn tag(&self) -> u32 {
        self.glyphs.iter().rev().map(|g| g.tag).find(|t| *t > 0).unwrap_or(0)
    }
}

/// The place for text: a page between its margins or a cell.
#[derive(Debug, Clone, Copy)]
struct Zone {
    left: f32,
    right: f32,
    /// Where the lines of the original end: a little before `right`.
    edge: f32,
    /// Where Word will put the next line.
    y: f32,
    /// The edge is only the end of the longest line.
    narrow: bool,
}

/// Everything that stands on a part of the page.
#[derive(Default, Clone)]
struct Stuff {
    glyphs: Vec<Glyph>,
    grids: Vec<Grid>,
    art: Vec<Art>,
    /// Lines that separate one thing from another.
    rules: Vec<(Rect, Pen)>,
}

/// What is the same for the whole page.
#[derive(Default)]
struct Sheet {
    /// Lines that may be drawn under a text or through it.
    under: Vec<(Rect, Pen)>,
    /// A coloured ground under a few words.
    marks: Vec<(Rect, Color)>,
    aside: Vec<Aside>,
    slots: Vec<Option<Slot>>,
    /// Pictures that lie at their place without moving the text.
    floats: Vec<Picture>,
    /// The sheet lies on its side: it may hold two pages.
    wide: bool,
    words: Rc<Words>,
}

/// A Word document from PDF pages.
pub fn document(pages: &[Page]) -> Package {
    traced(pages).0
}

/// The document in the form the person has chosen, with what was left out of it.
pub fn document_as(pages: &[Page], form: Form) -> (Package, Vec<LeftOut>, Option<Languages>) {
    let (package, _, left_out, languages) = traced_as(pages, form, Take::Auto);
    (package, left_out, languages)
}

/// The same with the place where every paragraph was read, in the order of `Package::paragraphs`.
pub(crate) fn traced(pages: &[Page]) -> (Package, Vec<Origin>) {
    laid(pages, None)
}

/// In the text form also what was left out: the stamps, and the second text of a paper in two languages.
pub(crate) fn traced_as(
    pages: &[Page],
    form: Form,
    take: Take,
) -> (Package, Vec<Origin>, Vec<LeftOut>, Option<Languages>) {
    if form == Form::Copy {
        let (package, origins) = laid(pages, None);
        return (package, origins, vec![], None);
    }
    let both = Plain::of(pages, None);
    let (package, origins) = laid(pages, Some(&both));
    let Some((langs, better)) = both.languages() else { return (package, origins, both.left_out(), None) };
    let found = langs.to_vec();
    let taken = match take {
        Take::Both => return (package, origins, both.left_out(), Some(Languages { found, taken: None })),
        Take::Only(lang) if langs.contains(&lang) => lang,
        Take::Only(_) | Take::Auto => better,
    };
    let one = Plain::of(pages, Some(taken));
    let (package, origins) = laid(pages, Some(&one));
    (package, origins, one.left_out(), Some(Languages { found, taken: Some(taken) }))
}

fn laid(pages: &[Page], plain: Option<&Plain>) -> (Package, Vec<Origin>) {
    let mut pages: Vec<Page> = pages.to_vec();
    // In a scan `ocr` has looked at the image itself, and a doubt about a number is reported there.
    let printed = pages.iter_mut().filter(|p| p.quality != Quality::Seen);
    printed.for_each(|p| footnote_marks(&mut p.glyphs));
    // The text form has no places, so it needs neither boxes nor drawings.
    if plain.is_none() {
        hard_pages(&mut pages);
    }
    let (running, start) = take_running(&mut pages);
    let words = Rc::new(Words::collect(&pages));
    let mut out: Vec<Section> = Vec::new();
    let mut from = 0;
    while from < pages.len() {
        let size = (pages[from].width, pages[from].height);
        if let Some((mut blocks, mut margins)) = pages[from].blocks.take() {
            if let Some(plain) = plain {
                if let Some(own) = pages[from].unstamped.take() {
                    (blocks, margins) = own;
                }
                blocks = plain.page(blocks, &pages[from], from);
                margins = Plain::margins(margins);
            } else if pages[from].quality != Quality::Text {
                // Hard pages of a PDF know their things already.
                crate::apart::things(&mut blocks, size);
            }
            came_from(&mut blocks, from);
            let size = plain.map_or(size, |p| p.sheet(from, size));
            let edges = [20.0; 2];
            out.push(Section { blocks, width: size.0, height: size.1, margins, edges, ..Section::default() });
            from += 1;
            continue;
        }
        let same = |p: &&Page| p.blocks.is_none() && (p.width - size.0).abs() < 2.0 && (p.height - size.1).abs() < 2.0;
        let end = from + pages[from..].iter().take_while(same).count().max(1);
        // Word keeps one header for a section and one more for its first page.
        let end = (from + 2..end).find(|n| running[*n].text() != running[from + 1].text()).unwrap_or(end);
        let mut section = section(&pages[from..end], from, &running[from..end], &words, plain);
        section.start = start.filter(|_| from == 0);
        // Halves of lying sheets that follow each other stand upright, when all pages of the section are such.
        if let Some(plain) = plain
            && (from..end).all(|n| plain.sheet(n, size) != size)
        {
            (section.width, section.height) = plain.sheet(from, size);
        }
        out.push(section);
        from = end;
    }
    let (mut package, warnings) = blocks::write(&out);
    crate::grown::hold(&mut package);
    (package, warnings)
}

/// Pages of drawings and turned text are built region by region and then go the way of a scanned page. All others
/// stay as they are.
fn hard_pages(pages: &mut [Page]) {
    let plan = |p: &Page| if p.blocks.is_none() && p.quality == Quality::Text { crate::regions::plan(p) } else { None };
    let plans: Vec<_> = pages.iter().map(plan).collect();
    if plans.iter().all(Option::is_none) {
        return;
    }
    let words = Rc::new(Words::collect(pages));
    for (p, plan) in pages.iter_mut().zip(plans) {
        if let Some(plan) = plan {
            p.blocks = crate::regions::page(p, &plan, &words);
        }
    }
}

/// What `regions` has to know about crossing lines to tell a table from a drawing.
pub(crate) struct Lattice {
    pub rect: Rect,
    /// Which part of the outline is drawn or is the edge of a coloured ground.
    pub rim: f32,
    /// Its cells: rectangles around the squares of the grid with no line between them.
    pub cells: Vec<Rect>,
}

/// Everything on the page that `region` would take for a table, outer and inner ones alike. Boxes to tick are not.
pub(crate) fn lattices(page: &Page) -> Vec<Lattice> {
    grids(page)
        .0
        .iter()
        .filter(|g| !(g.xs.len() == 2 && g.ys.len() == 2 && g.rect().height() < 18.0))
        .map(lattice)
        .collect()
}

fn lattice(g: &Grid) -> Lattice {
    let (cols, rows) = (g.xs.len() - 1, g.ys.len() - 1);
    let rect = g.rect();
    let mut rim = 0.0;
    for c in 0..cols {
        let sides = [g.ys[0], g.ys[rows]].iter().filter(|y| g.wall(false, **y, g.xs[c], g.xs[c + 1]).is_some()).count();
        rim += sides as f32 * (g.xs[c + 1] - g.xs[c]);
    }
    for r in 0..rows {
        let sides = [g.xs[0], g.xs[cols]].iter().filter(|x| g.wall(true, **x, g.ys[r], g.ys[r + 1]).is_some()).count();
        rim += sides as f32 * (g.ys[r + 1] - g.ys[r]);
    }
    // Squares with no line between them are one cell. The number of a cell is that of its first square.
    let mut owner: Vec<usize> = (0..cols * rows).collect();
    let mut join = |a: usize, b: usize| {
        let (a, b) = (owner[a], owner[b]);
        if a != b {
            owner.iter_mut().filter(|o| **o == a.max(b)).for_each(|o| *o = a.min(b));
        }
    };
    for r in 0..rows {
        for c in 0..cols {
            let here = r * cols + c;
            if c + 1 < cols && g.wall(true, g.xs[c + 1], g.ys[r], g.ys[r + 1]).is_none() {
                join(here, here + 1);
            }
            if r + 1 < rows && g.wall(false, g.ys[r + 1], g.xs[c], g.xs[c + 1]).is_none() {
                join(here, here + cols);
            }
        }
    }
    let mut cells: BTreeMap<usize, Rect> = BTreeMap::new();
    for r in 0..rows {
        for c in 0..cols {
            let own = Rect { left: g.xs[c], right: g.xs[c + 1], top: g.ys[r], bottom: g.ys[r + 1] };
            cells.entry(owner[r * cols + c]).and_modify(|x| *x = x.union(&own)).or_insert(own);
        }
    }
    let rim = rim / (2.0 * (rect.width() + rect.height())).max(1.0);
    Lattice { rect, rim, cells: cells.into_values().collect() }
}

/// A piece of a line of text with no wide gap in it.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub rect: Rect,
    pub base: f32,
    pub size: f32,
    /// From the base line down to the next line of the same text, as the font wants it.
    pub below: f32,
    pub runs: Vec<Run>,
    /// Numbers of its letters in the list that was given.
    pub letters: Vec<usize>,
}

/// Letters as lines, without a look at anything else on the page.
pub(crate) fn rows(glyphs: &[Glyph]) -> Vec<Row> {
    // The tag is not needed here: it carries the number of the letter.
    let numbered = |(i, g): (usize, &Glyph)| Glyph { tag: i as u32 + 1, ..g.clone() };
    let own: Vec<Glyph> = glyphs.iter().enumerate().map(numbered).collect();
    let sheet = Sheet::default();
    let mut out = Vec::new();
    for mut l in lines(&own) {
        let mut cuts = wide_gaps(&l);
        while let Some(at) = cuts.pop().or_else(|| (!l.glyphs.is_empty()).then_some(0)) {
            let part = Line { glyphs: l.glyphs.split_off(at), ..l };
            let (up, all) = part.metrics();
            let mut runs: Vec<Run> = Vec::new();
            for (i, g) in part.glyphs.iter().enumerate() {
                let style = style(g, &part, &sheet);
                let space = if g.gap && i > 0 { " " } else { "" };
                match runs.last_mut() {
                    Some(r) if r.style == style => {
                        r.text.push_str(space);
                        r.text.push(g.ch);
                    }
                    _ => runs.push(Run { text: format!("{space}{}", g.ch), style }),
                }
            }
            let rect =
                Rect { left: part.left(), right: part.right(), top: part.base - up, bottom: part.base - up + all };
            let letters = part.glyphs.iter().map(|g| g.tag as usize - 1).collect();
            out.push(Row { rect, base: part.base, size: part.size, below: all - up, runs, letters });
        }
    }
    out.sort_by(|a, b| a.base.total_cmp(&b.base).then(a.rect.left.total_cmp(&b.rect.left)));
    out
}

/// Lays out a part of a page by itself: `page` holds only what belongs there, at its own place. The indents count from
/// the left edge of `area`, and the first line knows how far it is from the top.
pub(crate) fn part(page: &Page, area: Rect, words: &Rc<Words>) -> Vec<Block> {
    let (stuff, mut sheet) = sort_out(page);
    sheet.words = Rc::clone(words);
    let mut zone = Zone { left: area.left, right: area.right, edge: area.right, y: area.top, narrow: false };
    let blocks = region(stuff, &mut zone, &mut sheet);
    sheet.floats.into_iter().map(Block::Picture).chain(blocks).collect()
}

fn came_from(blocks: &mut [Block], page: usize) {
    blocks::each_paragraph(blocks, &mut |p| p.origin.pages = Some((page, page)));
}

/// The paragraphs with text that `these` chooses, as few ranges as possible. Empty ones between them belong to them.
pub(crate) fn ranges(texts: &[bool], these: impl Fn(usize) -> bool) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut open = false;
    for i in (0..texts.len()).filter(|i| texts[*i]) {
        let chosen = these(i);
        match out.last_mut().filter(|_| open && chosen) {
            Some(r) => r.end = i + 1,
            None if chosen => out.push(i..i + 1),
            None => {}
        }
        open = chosen;
    }
    out
}

/// What a person has to read again: the pages read poorly, and poor readings of pictures inside the others. `texts`:
/// is there text in the paragraph.
pub(crate) fn doubtful(origins: &[Origin], texts: &[bool], poor: &[usize]) -> Vec<Range<usize>> {
    // The counts must agree; if they do not, everything is read again.
    if origins.len() != texts.len() {
        return std::iter::once(0..texts.len()).collect();
    }
    let of = |i: usize, page: usize| origins[i].pages.is_some_and(|(a, b)| a <= page && page <= b);
    let mut out = Vec::new();
    for page in poor {
        let own = ranges(texts, |i| of(i, *page));
        if own.is_empty() && !texts.is_empty() {
            // Nothing could be read there: the place between its neighbours.
            let before = origins.iter().rposition(|o| o.pages.is_some_and(|p| p.1 < *page));
            let after = origins.iter().position(|o| o.pages.is_some_and(|p| p.0 > *page));
            let from = before.or(after).unwrap_or(0);
            out.push(from..after.unwrap_or(texts.len() - 1).max(from) + 1);
        }
        out.extend(own);
    }
    out.extend(ranges(texts, |i| origins[i].doubt && !poor.iter().any(|p| of(i, *p))));
    out.sort_by_key(|r| (r.start, r.end));
    out
}

/// The paragraph where a page begins.
pub(crate) fn begins(origins: &[Origin], page: usize) -> usize {
    let place = |f: &dyn Fn((usize, usize)) -> bool| origins.iter().position(|o| o.pages.is_some_and(f));
    // A page may have nothing but the end of a paragraph from the page before.
    let own = place(&|p| p.0 == page).or_else(|| place(&|p| p.1 == page));
    own.or_else(|| place(&|p| p.0 > page)).unwrap_or(origins.len().saturating_sub(1))
}

/// Pages of one size. `number` is the first of them in the document.
fn section(pages: &[Page], number: usize, running: &[Running], words: &Rc<Words>, plain: Option<&Plain>) -> Section {
    let (width, height) = (pages[0].width, pages[0].height);
    let mut ready: Vec<(Stuff, Sheet)> = pages.iter().map(sort_out).collect();
    let extents: Vec<Option<Rect>> = ready.iter().map(|(s, _)| extent(s)).collect();
    let whole = extents.iter().flatten().copied().reduce(|a, b| a.union(&b));
    let whole = whole.unwrap_or(Rect { left: 56.0, top: 56.0, right: width - 56.0, bottom: height - 56.0 });
    let left = whole.left.clamp(0.0, width * 0.4);
    let right = whole.right.clamp(left + 20.0, width);
    // A page of short lines says nothing about its right margin: take it as wide as the left one.
    let border = right.max(width - left);
    let top = whole.top.clamp(0.0, height * 0.9);
    let mut out = Section { width, height, ..Section::default() };
    let mut crossed: Option<f32> = None;
    // Where the blocks of each page begin and how low its text goes.
    // Where the blocks of a page begin, where its text ends, does its last paragraph run on.
    let mut ends: Vec<(usize, f32, bool)> = Vec::new();
    for (n, (stuff, sheet)) in ready.iter_mut().enumerate() {
        sheet.words = Rc::clone(words);
        // A page of full lines shows its own edges, for example when left and right pages differ.
        let own = extents[n].unwrap_or(whole);
        let dense = lines(&stuff.glyphs).iter().filter(|l| l.right() - l.left() > own.width() * 0.9).count() >= 5;
        let (a, b) = if dense { (own.left, own.right) } else { (left, right) };
        // A tall header moves the text of its page down.
        let header = running[n].header.as_ref().and_then(bottom_of).unwrap_or(0.0);
        let mut zone = Zone { left: a, right: border, edge: b, y: top.max(header), narrow: false };
        let mut blocks = region(std::mem::take(stuff), &mut zone, sheet);
        let mut aside = std::mem::take(&mut sheet.aside);
        if aside.len() > 8 {
            // The words of a chart: one paragraph under the text is easier to read than a page of tiny tables.
            let text = aside.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
            let style = Style { size: aside[0].size, font: "Arial", ..Style::default() };
            blocks.push(Block::Para(Para { runs: vec![Run { text, style }], ..Para::default() }));
            aside.clear();
        }
        for t in aside {
            sideways(t, &mut blocks);
        }
        shift(&mut blocks, a - left, 0.0);
        let mut floats: Vec<Block> = sheet.floats.drain(..).map(Block::Picture).collect();
        if let Some(plain) = plain {
            floats.append(&mut blocks);
            blocks = plain.page(std::mem::take(&mut floats), &pages[n], number + n);
        }
        came_from(&mut blocks, number + n);
        if n > 0 {
            // The page may have so much free room at the end without pulling a line or a row from the next one.
            let next = match blocks.first() {
                Some(Block::Table(t)) => t.heights.first().map_or(8.0, |h| (h - 3.0).max(8.0)),
                _ => 8.0,
            };
            let runs_on = next_page(&mut out.blocks, &mut blocks, &mut floats, words);
            if runs_on {
                crossed = Some(crossed.map_or(next, |c: f32| c.min(next)));
            }
            if let Some(before) = ends.last_mut() {
                before.2 = runs_on;
            }
            // A sentence stays whole on the sheet where it began; what follows it begins the next one.
            if plain.is_some()
                && runs_on
                && matches!(out.blocks.last(), Some(Block::Para(_)))
                && let Some(Block::Para(p)) = blocks.first_mut()
            {
                p.new_page = true;
            }
        }
        out.blocks.append(&mut floats);
        ends.push((out.blocks.len(), zone.y, false));
        out.blocks.append(&mut blocks);
    }
    let foot = running.iter().filter_map(|r| r.footer.as_ref()).filter_map(top_of).fold(height, f32::min);
    // Room under the text saves the page from a line too many. A paragraph that runs over to the next page
    // is broken by Word itself, so there the edge is where it was.
    let below = height - whole.bottom.min(height);
    let spare = (below * 0.4).min(below - 5.0).max(crossed.map_or(0.0, |free| below - free));
    let bottom = spare.max(height - foot + 2.0).clamp(14.0, height * 0.5);
    for (n, (from, end, runs_on)) in ends.iter().enumerate() {
        let to = ends.get(n + 1).map_or(out.blocks.len(), |e| e.0);
        if !runs_on && plain.is_none() {
            // The page before may leave a line of a common paragraph to this one.
            let more = n > 0 && ends[n - 1].2;
            let spare = if more { 1.5 * SPARE } else { SPARE };
            let page = &mut out.blocks[*from..to];
            let slack = slack(page, end - top);
            tighten(page, end + spare + slack - (height - bottom));
        }
    }
    // One point more on the right: Word rounds the widths of letters its own way.
    out.margins = [left, (width - border - 1.0).max(0.0), top, bottom];
    if plain.is_some() {
        out.margins = Plain::margins(out.margins);
    }
    // An empty header or footer pushes the text too.
    out.edges = [(top - 1.0).clamp(0.0, 20.0), (bottom - 2.0).clamp(0.0, 20.0)];
    let sample = running.get(1).unwrap_or(&running[0]);
    let own = number + usize::from(running.len() > 1);
    let part = |page: &Option<Page>, at: f32, from: usize| -> Vec<Block> {
        let Some(page) = page else { return Vec::new() };
        let (stuff, mut sheet) = sort_out(page);
        let mut zone = Zone { left, right: border, edge: right, y: at, narrow: false };
        let blocks = region(stuff, &mut zone, &mut sheet);
        let mut blocks: Vec<Block> = sheet.floats.into_iter().map(Block::Picture).chain(blocks).collect();
        if let Some(plain) = plain {
            blocks = plain.page(blocks, page, from);
        }
        came_from(&mut blocks, from);
        blocks
    };
    let tops = |r: &Running| r.header.as_ref().and_then(top_of);
    let head_at = running.iter().filter_map(tops).fold(f32::MAX, f32::min);
    if head_at < height {
        // A page without a header may begin higher than the header of the others.
        out.edges[0] = head_at.min(top - 1.0).max(0.0);
    }
    let foot_end = running.iter().filter_map(|r| r.footer.as_ref()).filter_map(bottom_of).fold(0.0, f32::max);
    if foot_end > 0.0 {
        out.edges[1] = (height - foot_end - 1.0).max(0.0);
    }
    (out.header, out.footer) = (part(&sample.header, out.edges[0], own), part(&sample.footer, foot, own));
    let first = &running[0];
    if pages.len() > 1 && first.text() != sample.text() {
        out.first = Some((part(&first.header, out.edges[0], number), part(&first.footer, foot, number)));
    }
    out
}

/// Room left at the end of a full page: letters of another computer may take a line more.
const SPARE: f32 = 9.0;

/// Word may set a table higher by a border in every row, and lines higher by a hundredth.
fn slack(blocks: &[Block], text: f32) -> f32 {
    let rows = blocks.iter().map(|b| if let Block::Table(t) = b { t.rows.len() } else { 0 }).sum::<usize>();
    (0.5 * rows as f32 + 0.01 * text).min(40.0)
}

/// Takes a little from the room between paragraphs and from high rows of a page that is full to the last line.
fn tighten(blocks: &mut [Block], excess: f32) {
    if excess <= 0.0 {
        return;
    }
    // What stands there gives half of its room at most, a row a twentieth of its height.
    const GIVES: f32 = 0.5;
    let of_row = |c: &Cell| c.blocks.iter().map(|b| if let Block::Para(p) = b { p.before } else { 0.0 }).sum::<f32>();
    let of_table = |t: &Table| -> f32 {
        let air = |(n, h): (usize, &f32)| {
            // The room above the text of the fullest cell can shrink together with its row.
            let least = t.rows.get(n).map_or(0.0, |r| r.iter().map(of_row).fold(f32::MAX, f32::min));
            0.05 * h + if least < f32::MAX { least * GIVES } else { 0.0 }
        };
        t.heights.iter().enumerate().map(air).sum()
    };
    let room = |b: &Block| match b {
        Block::Para(p) => p.before * GIVES,
        Block::Table(t) => of_table(t),
        Block::Picture(_) | Block::Frame(_) => 0.0,
    };
    let all: f32 = blocks.iter().map(room).sum();
    let part = (excess / all.max(1.0)).min(1.0);
    for b in blocks {
        match b {
            Block::Para(p) => p.before *= 1.0 - GIVES * part,
            Block::Table(t) => {
                for (n, h) in t.heights.iter_mut().enumerate() {
                    let row = t.rows.get_mut(n);
                    let least = row.as_ref().map_or(0.0, |r| r.iter().map(of_row).fold(f32::MAX, f32::min));
                    let less = if least < f32::MAX { least * GIVES * part } else { 0.0 };
                    *h = (*h * (1.0 - 0.05 * part) - less).max(0.0);
                    for c in row.into_iter().flatten() {
                        if let Some(Block::Para(p)) = c.blocks.first_mut() {
                            p.before = (p.before - less).max(0.0);
                        }
                    }
                }
            }
            Block::Picture(_) | Block::Frame(_) => {}
        }
    }
}

fn extent(s: &Stuff) -> Option<Rect> {
    let glyphs = lines(&s.glyphs).into_iter().map(|l| {
        let (up, all) = l.metrics();
        Rect { left: l.left(), right: l.right(), top: l.base - up, bottom: l.base - up + all }
    });
    let others = s.grids.iter().map(Grid::rect).chain(s.rules.iter().map(|r| r.0));
    glyphs.chain(others).chain(s.art.iter().map(|a| a.rect)).reduce(|a, b| a.union(&b))
}

fn top_of(p: &Page) -> Option<f32> {
    extent(&sort_out(p).0).map(|r| r.top)
}

fn bottom_of(p: &Page) -> Option<f32> {
    extent(&sort_out(p).0).map(|r| r.bottom)
}

/// Moves what was laid out for one pair of margins to another.
fn shift(blocks: &mut [Block], left: f32, right: f32) {
    if left == 0.0 && right == 0.0 {
        return;
    }
    for b in blocks {
        match b {
            Block::Para(p) => {
                p.left += left;
                p.right += right;
                p.tabs.iter_mut().for_each(|t| t.at += left);
            }
            Block::Table(t) => t.left += left,
            Block::Picture(p) => {
                if let Place::Inline { left: at, .. } = &mut p.place {
                    *at += left;
                }
            }
            Block::Frame(_) => {}
        }
    }
}

/// Joins a page to the ones before it. `true`: a paragraph or a table goes on, and Word breaks it itself.
fn next_page(before: &mut [Block], after: &mut Vec<Block>, floats: &mut Vec<Block>, words: &Words) -> bool {
    let mut joined = stitch(before, after, words);
    if let (Some(Block::Para(p)), Some(Block::Para(next))) = (before.last_mut(), after.first_mut())
        && continues(p, next)
    {
        let next = std::mem::take(next);
        join(&mut p.runs, next.runs, words);
        p.origin.join(next.origin);
        p.open = next.open;
        after.remove(0);
        joined = true;
    }
    if joined {
        // Where the next page really begins.
        return true;
    }
    match after.first_mut() {
        Some(Block::Para(p)) if p.before < 10.0 => p.new_page = true,
        Some(first) => {
            // Some programs drop the room above the first paragraph of a page, so a large one is a line of its own.
            let height = match first {
                Block::Para(p) => std::mem::take(&mut p.before),
                _ => 1.0,
            };
            let runs = vec![Run { text: String::new(), style: Style { size: 1.0, ..Style::default() } }];
            let start = Para { runs, pitch: Pitch::Exact(height), new_page: true, ..Para::default() };
            floats.insert(0, Block::Para(start));
            // The pictures of the page hang on the paragraph after them.
            floats.rotate_left(1);
        }
        None => {}
    }
    false
}

/// A table cut by the end of a page becomes one again.
fn stitch(before: &mut [Block], after: &mut Vec<Block>, words: &Words) -> bool {
    let Some(Block::Table(Table { widths, rows, heights, left, head, on_page: None, .. })) = before.last_mut() else {
        return false;
    };
    let Some(Block::Table(Table { widths: next, rows: more, heights: high, left: at, .. })) = after.first_mut() else {
        return false;
    };
    let ruled = |rows: &[Vec<Cell>]| rows.iter().flatten().any(|c| c.borders.iter().any(Option::is_some));
    if !ruled(rows)
        || !ruled(more)
        || (*left - *at).abs() > 3.0
        || widths.len() != next.len()
        || widths.iter().zip(next.iter()).any(|(a, b)| (a - b).abs() > 3.0)
    {
        return false;
    }
    let texts = |row: &[Cell]| row.iter().map(cell_text).collect::<Vec<_>>();
    // The header row is repeated on every page: keep one, Word will repeat it.
    if rows.len() > 1 && more.len() > 1 {
        let same = rows.iter().zip(more.iter()).take_while(|(a, b)| texts(a) == texts(b)).count();
        let same = same.min(more.len() - 1);
        if same > 0 && texts(&rows[0]).iter().any(|t| !t.is_empty()) {
            more.drain(..same);
            high.drain(..same.min(high.len()));
            *head = (*head).max(same);
        }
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
                    p.origin.join(n.origin);
                    join(&mut p.runs, n.runs, words);
                }
                to.blocks.extend(from);
            }
            if !high.is_empty() {
                high.remove(0);
            }
            if let Some(h) = heights.last_mut() {
                *h = 0.0;
            }
        }
    }
    heights.resize(rows.len(), 0.0);
    heights.append(high);
    rows.append(more);
    after.remove(0);
    true
}

fn continues(p: &Para, next: &Para) -> bool {
    let starts_low = next.runs.first().and_then(|r| r.text.chars().next()).is_some_and(char::is_lowercase);
    p.open && starts_low && p.align != Align::Center
}

// ---------------------------------------------------------------- headers and footers

/// The parts of a page that repeat on other pages.
#[derive(Default)]
struct Running {
    header: Option<Page>,
    footer: Option<Page>,
}

impl Running {
    fn text(&self) -> [Option<String>; 2] {
        [&self.header, &self.footer].map(|p| Some(p.as_ref()?.glyphs.iter().map(|g| g.ch).collect()))
    }
}

/// The numbers in a line and the line without them.
fn numbers(l: &Line) -> (String, Vec<(usize, usize, usize)>) {
    let (mut text, mut found) = (String::new(), Vec::new());
    let mut i = 0;
    while i < l.glyphs.len() {
        let digit = |(n, g): &(usize, &Glyph)| g.ch.is_ascii_digit() && (*n == 0 || !g.gap);
        let end = i + l.glyphs[i..].iter().enumerate().take_while(digit).count();
        if end > i {
            let digits: String = l.glyphs[i..end].iter().map(|g| g.ch).collect();
            found.push((i, end, digits.parse().unwrap_or(usize::MAX)));
            text.push('#');
            i = end;
        } else {
            text.push(l.glyphs[i].ch);
            i += 1;
        }
    }
    (text, found)
}

/// Takes headers and footers out of the pages; also the number of the first page when it is not 1.
fn take_running(pages: &mut [Page]) -> (Vec<Running>, Option<usize>) {
    let mut out: Vec<Running> = pages.iter().map(|_| Running::default()).collect();
    let mut start = None;
    let plain: Vec<usize> = (0..pages.len()).filter(|n| pages[*n].blocks.is_none()).collect();
    if plain.len() < 2 {
        return (out, None);
    }
    let all: Vec<Vec<Line>> = pages.iter().map(|p| lines(&p.glyphs)).collect();
    let total = pages.len();
    for bottom in [false, true] {
        // Distance to the edge, the text, the numbers of every line close to it.
        let facts: Vec<Vec<(f32, String, Vec<usize>)>> = (0..pages.len())
            .map(|n| {
                let (page, ls) = (&pages[n], &all[n]);
                let fact = |l: &Line| {
                    let edge = if bottom { page.height - l.base } else { l.base };
                    let limit = page.height * if total > 2 { 0.2 } else { 0.13 };
                    let (text, found) = numbers(l);
                    (edge < limit).then(|| (edge, text, found.iter().map(|f| f.2).collect()))
                };
                let near = |ls: &mut dyn Iterator<Item = &Line>| ls.map_while(fact).collect();
                if bottom { near(&mut ls.iter().rev()) } else { near(&mut ls.iter()) }
            })
            .collect();
        let need = (plain.len() - 1).div_ceil(2).max(1);
        let mut counts = vec![0usize; pages.len()];
        for &n in &plain {
            let repeats = |f: &(f32, String, Vec<usize>)| {
                let twin = |m: &&usize| {
                    facts[**m].iter().any(|g| {
                        let step = |(a, b): (&usize, &usize)| a == b || a.wrapping_sub(n) == b.wrapping_sub(**m);
                        g.1 == f.1
                            && (g.0 - f.0).abs() < 3.0
                            && f.2.len() == g.2.len()
                            && f.2.iter().zip(&g.2).all(step)
                    })
                };
                plain.iter().filter(|m| **m != n).filter(twin).count() >= need
            };
            counts[n] = facts[n].iter().take_while(|f| repeats(f)).count();
        }
        // As they were: pages lose their headers one after another.
        let drawn: Vec<[Vec<Rect>; 2]> =
            pages.iter().map(|p| [p.lines.clone(), p.art.iter().map(|a| a.rect).collect()]).collect();
        for &n in &plain {
            let ls = &all[n];
            let tables: Vec<Rect> = grids(&pages[n]).0.iter().filter(|g| g.is_drawn()).map(Grid::rect).collect();
            // The head of a table that goes on is not a header of the page: a table is taken whole or not at all.
            let mut count = counts[n];
            let order: Vec<&Line> = if bottom { ls.iter().rev().collect() } else { ls.iter().collect() };
            let of = |t: &Rect, l: &Line| t.has(l.left() + 1.0, l.base - 1.0);
            while let Some(t) = tables
                .iter()
                .find(|t| order[..count].iter().any(|l| of(t, l)) && order[count..].iter().any(|l| of(t, l)))
            {
                count = order.iter().position(|l| of(t, l)).unwrap_or(0);
            }
            let whole: Vec<Rect> = tables.iter().filter(|t| order[..count].iter().any(|l| of(t, l))).copied().collect();
            let taken: Vec<&Line> =
                if bottom { ls.iter().rev().take(count).rev().collect() } else { ls.iter().take(count).collect() };
            let rest = if bottom { ls.len().checked_sub(count + 1) } else { Some(count) };
            // The nearest line of the page itself: pictures and rules up to it may belong to the header.
            let body = rest.and_then(|i| ls.get(i)).map(|l| if bottom { l.base + 2.0 } else { l.top() });
            let page = &pages[n];
            let outside = |r: &Rect| {
                let free = tables.iter().all(|t| !t.holds(r, 1.0) || whole.contains(t));
                free && if bottom {
                    r.top > body.unwrap_or(page.height * 0.8).max(page.height * 0.75)
                } else {
                    r.bottom < body.unwrap_or(page.height * 0.2).min(page.height * 0.25)
                }
            };
            let again = |r: &Rect, kind: usize| {
                let close = |o: &Rect| {
                    [o.left - r.left, o.right - r.right, o.top - r.top, o.bottom - r.bottom]
                        .iter()
                        .all(|d| d.abs() < 3.0)
                };
                outside(r)
                    && plain.iter().filter(|m| **m != n).filter(|m| drawn[**m][kind].iter().any(close)).count() >= need
            };
            let rules: Vec<usize> = (0..page.lines.len()).filter(|i| again(&page.lines[*i], 0)).collect();
            let art: Vec<usize> = (0..page.art.len()).filter(|i| again(&page.art[*i].rect, 1)).collect();
            if taken.is_empty() && rules.is_empty() && art.is_empty() {
                continue;
            }
            let mut part = Page { width: page.width, height: page.height, ..Page::default() };
            let mut own = BTreeSet::new();
            for l in &taken {
                let (_, found) = numbers(l);
                let edge = if bottom { page.height - l.base } else { l.base };
                let mut glyphs = l.glyphs.clone();
                own.extend(l.glyphs.iter().map(place_of));
                let twin = plain.iter().filter(|m| **m != n).find_map(|m| {
                    let text = numbers(l).0;
                    facts[*m].iter().find(|g| g.1 == text && (g.0 - edge).abs() < 3.0).map(|g| (*m, g.2.clone()))
                });
                let runs = |i: usize| {
                    twin.as_ref().is_some_and(|(m, v)| {
                        v.get(i).is_some_and(|b| *b != found[i].2 && found[i].2.wrapping_sub(n) == b.wrapping_sub(*m))
                    })
                };
                let counts = (0..found.len()).any(runs);
                for (i, (a, b, value)) in found.iter().enumerate().rev() {
                    let mark = if runs(i) {
                        start = Some((value + 1).saturating_sub(n + 1)).filter(|s| *s != 1);
                        PAGE
                    } else if counts && *value == total {
                        PAGES
                    } else {
                        continue;
                    };
                    let (right, first) = (glyphs[b - 1].right, glyphs[*a].clone());
                    glyphs.splice(*a..*b, [Glyph { ch: mark, right, ..first }]);
                }
                part.glyphs.extend(glyphs);
            }
            for i in &rules {
                part.lines.push(page.lines[*i]);
                part.pens.push(pen(page, *i));
            }
            part.art = art.iter().map(|i| page.art[*i].clone()).collect();
            let page = &mut pages[n];
            page.glyphs.retain(|g| !own.contains(&place_of(g)));
            page.pens = (0..page.lines.len()).filter(|i| !rules.contains(i)).map(|i| pen(page, i)).collect();
            let mut i = 0;
            page.lines.retain(|_| (!rules.contains(&i), i += 1).0);
            i = 0;
            page.art.retain(|_| (!art.contains(&i), i += 1).0);
            if bottom { out[n].footer = Some(part) } else { out[n].header = Some(part) }
        }
    }
    (out, start)
}

fn place_of(g: &Glyph) -> (char, i32, i32) {
    (g.ch, (g.left * 20.0) as i32, (g.base * 20.0) as i32)
}

fn pen(page: &Page, line: usize) -> Pen {
    page.pens.get(line).copied().unwrap_or_default()
}

// -------------------------------------------------------------------- page

/// Sorts what is on the page: tables, separating lines, lines to write on, marks and boxes to tick.
fn sort_out(page: &Page) -> (Stuff, Sheet) {
    let mut glyphs = page.glyphs.clone();
    let mut sheet = Sheet { aside: page.aside.clone(), slots: page.slots.clone(), ..Sheet::default() };
    sheet.wide = page.width > page.height;
    let mut art = page.art.clone();
    dots(&mut glyphs, &mut art);
    let (mut grids, loose, marks) = grids(page);
    sheet.marks = marks;
    grids.retain(|g| !tick_box(g, &mut glyphs));
    // A frame around the page is a picture under the text: a table of one cell would not fit on the page.
    grids.retain(|g| {
        let r = g.rect();
        let one = g.xs.len() == 2 && g.ys.len() == 2;
        if !one || r.height() < page.height * 0.5 {
            return true;
        }
        sheet.floats.extend(frame(g));
        false
    });
    let edges = glyphs.iter().fold((page.width, 0.0f32), |e, g| (e.0.min(g.left), e.1.max(g.right)));
    let mut rules = Vec::new();
    let mut blanks = Vec::new();
    for (r, pen) in loose {
        if r.top != r.bottom {
            // A line down the page between columns or at the side of a text.
            sheet.floats.extend(stroke(&r, &pen));
            continue;
        }
        // How much of the line has text right over it, and text through which it goes.
        let over: f32 = glyphs
            .iter()
            .filter(|g| (r.top - g.base) > -0.5 * g.size && (r.top - g.base) < 0.35 * g.size)
            .map(|g| (g.right.min(r.right) - g.left.max(r.left)).max(0.0) * if g.gap { 1.3 } else { 1.0 })
            .sum();
        if over > r.width() * 0.4 {
            sheet.under.push((r, pen));
            // A word written on a longer line: the rest of the line stays too.
            if over < r.width() * 0.8 {
                blanks.push(r);
            }
            continue;
        }
        let beside = glyphs.iter().any(|g| {
            let level = r.top - g.base > -0.3 * g.size && r.top - g.base < 0.6 * g.size;
            level && (g.right <= r.left + 2.0 || g.left >= r.right - 2.0)
        });
        // Inside a cell even a short line stays a line to write on.
        let wide = r.width() > (edges.1 - edges.0).max(page.width * 0.5) * 0.6;
        if (wide && !beside) || r.width() < 12.0 {
            rules.push((r, pen));
        } else {
            sheet.under.push((r, pen));
            blanks.push(r);
        }
    }
    for r in blanks {
        write_on(&mut glyphs, &r);
    }
    // The place of a picture that could not be cut out.
    for r in page.images.iter().filter(|r| r.width() > 14.0 && r.height() > 14.0) {
        for (i, ch) in PICTURE.chars().enumerate() {
            let left = r.left + i as f32 * 5.0;
            let base = r.top.midpoint(r.bottom);
            let gap = i == 0;
            glyphs.push(Glyph {
                ch,
                left,
                right: left + 5.0,
                base,
                size: 10.0,
                font: "Arial",
                gap,
                ..Glyph::default()
            });
        }
    }
    (Stuff { glyphs, grids, art, rules }, sheet)
}

/// A line to write on stands in the text as one long sign on the level of its neighbours.
fn write_on(glyphs: &mut Vec<Glyph>, r: &Rect) {
    let near = |g: &&Glyph| r.top - g.base > -0.3 * g.size && r.top - g.base < 0.6 * g.size && g.ch != BLANK;
    let side = |g: &Glyph| (g.left - r.right).abs().min((r.left - g.right).abs());
    let same = glyphs.iter().filter(near).min_by(|a, b| side(a).total_cmp(&side(b))).cloned();
    let like = same.unwrap_or(Glyph { base: r.top - 1.0, size: 10.0, font: "Times New Roman", ..Glyph::default() });
    // Letters standing on the line keep their places: the line goes around them.
    let mut taken: Vec<(f32, f32)> = glyphs
        .iter()
        .filter(|g| (g.base - like.base).abs() < 0.4 * like.size.max(g.size) && g.right > r.left && g.left < r.right)
        .map(|g| (g.left, g.right))
        .collect();
    taken.push((r.right, r.right));
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut x = r.left;
    for (a, b) in taken {
        if a - x > 6.0 {
            glyphs.push(Glyph { ch: BLANK, left: x, right: a, gap: true, order: 0, tag: 0, ..like.clone() });
        }
        x = x.max(b);
    }
}

/// Small round or square marks drawn before the lines of a list become signs.
fn dots(glyphs: &mut Vec<Glyph>, art: &mut Vec<Art>) {
    art.retain(|a| {
        let r = &a.rect;
        if r.width() > 8.0 || r.height() > 8.0 || r.width() < 1.5 || (r.width() - r.height()).abs() > 2.0 {
            return true;
        }
        let y = r.top.midpoint(r.bottom);
        let level = |g: &&Glyph| y < g.base && y > g.base - 0.9 * g.size;
        let next = glyphs.iter().filter(level).filter(|g| g.left > r.right && g.left < r.right + 40.0);
        let next = next.min_by(|a, b| a.left.total_cmp(&b.left)).cloned();
        let before = glyphs.iter().filter(level).any(|g| g.right <= r.left && g.right > r.left - 60.0);
        let Some(next) = next.filter(|_| !before) else { return true };
        glyphs.push(Glyph { ch: '•', left: r.left, right: r.right, gap: false, order: 0, bold: false, ..next });
        false
    });
}

/// A small square is a box to tick; with a sign inside it is ticked.
fn tick_box(g: &Grid, glyphs: &mut Vec<Glyph>) -> bool {
    let r = g.rect();
    let square = (r.width() - r.height()).abs() < 2.5 && (5.0..18.0).contains(&r.height());
    if g.xs.len() != 2 || g.ys.len() != 2 || !square {
        return false;
    }
    let inside = |g: &Glyph| r.has(g.left.midpoint(g.right), g.base - g.size * 0.3);
    let signs: Vec<char> = glyphs.iter().filter(|g| inside(g)).map(|g| g.ch).collect();
    if signs.len() > 1
        || signs.first().is_some_and(|c| !matches!(c, 'x' | 'X' | 'х' | 'Х' | '✓' | '✔' | '✗' | '×' | 'V' | 'v'))
    {
        return false;
    }
    glyphs.retain(|g| !inside(g));
    let y = r.top.midpoint(r.bottom);
    let near = |g: &&Glyph| y < g.base + 0.2 * g.size && y > g.base - g.size;
    let side = |g: &Glyph| (g.left - r.right).abs().min((r.left - g.right).abs());
    let base = glyphs.iter().filter(near).min_by(|a, b| side(a).total_cmp(&side(b))).map_or(r.bottom - 1.0, |g| g.base);
    let ch = if signs.is_empty() { '☐' } else { '☒' };
    let font = "Segoe UI Symbol";
    glyphs.push(Glyph {
        ch,
        left: r.left,
        right: r.right,
        base,
        size: r.height(),
        font,
        gap: true,
        ..Glyph::default()
    });
    true
}

/// Draws a frame as a picture.
fn frame(g: &Grid) -> Option<Picture> {
    let pen = g.lines.iter().find_map(|(_, p)| *p)?;
    let r = g.rect();
    let grown = Rect {
        left: r.left - pen.width,
        top: r.top - pen.width,
        right: r.right + pen.width,
        bottom: r.bottom + pen.width,
    };
    paint(&grown, &pen, |x, y, w, h, t| x < t || y < t || x >= w - t || y >= h - t)
}

/// Draws one line as a picture.
fn stroke(r: &Rect, pen: &Pen) -> Option<Picture> {
    let half = pen.width / 2.0;
    let grown = Rect { left: r.left - half, top: r.top - half, right: r.right + half, bottom: r.bottom + half };
    paint(&grown, pen, |_, _, _, _, _| true)
}

fn paint(r: &Rect, pen: &Pen, ink: impl Fn(usize, usize, usize, usize, usize) -> bool) -> Option<Picture> {
    const DOTS: f32 = 2.0;
    let side = |v: f32| ((v * DOTS).round() as usize).clamp(1, 4000);
    let (w, h, t) = (side(r.width()), side(r.height()), side(pen.width));
    let [a, b, c] = pen.color;
    let dot = |i: usize| if ink(i % w, i / w, w, h, t) { [a, b, c, 255] } else { [255, 255, 255, 0] };
    let pixels: Vec<u8> = (0..w * h).flat_map(dot).collect();
    Some(Picture {
        bytes: blocks::png(w, h, &pixels)?,
        format: Format::Png,
        width: r.width(),
        height: r.height(),
        place: Place::OnPage { left: r.left, top: r.top, behind: true },
        sort: Sort::Plain,
        what: Content { kind: Shows::Decoration, ..Content::default() },
    })
}

// -------------------------------------------------------------------- lines

/// Letters one after another in the file.
struct Piece {
    glyphs: Vec<Glyph>,
    base: f32,
    size: f32,
}

/// Lines from top to bottom. A line is put together from whole pieces of the file, so two lines that stand close
/// never mix their letters.
fn lines(glyphs: &[Glyph]) -> Vec<Line> {
    let mut pieces: Vec<Piece> = Vec::new();
    for g in glyphs {
        let next = pieces.last().is_some_and(|p| {
            let Some(last) = p.glyphs.last() else { return false };
            let written = g.order == 0 && last.order == 0 || g.order >= last.order && g.order <= last.order + 2;
            written
                && (g.base - last.base).abs() < 0.05 * p.size.max(1.0)
                && g.left > last.left - 0.1 * g.size
                && (g.size - last.size).abs() < 0.5
        });
        match pieces.last_mut().filter(|_| next) {
            Some(p) => p.glyphs.push(g.clone()),
            None => pieces.push(Piece { glyphs: vec![g.clone()], base: g.base, size: g.size }),
        }
    }
    // The large ones first: they say where the line is, and small raised signs join them.
    pieces.sort_by(|a, b| {
        let big = |p: &Piece| (p.glyphs.len().min(3), p.size);
        big(b).0.cmp(&big(a).0).then(big(b).1.total_cmp(&big(a).1)).then(a.base.total_cmp(&b.base))
    });
    let mut out: Vec<Line> = Vec::new();
    // Lines by their height on the page, so that not every pair is compared.
    let mut shelves: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for p in pieces {
        let shelf = (p.base / 20.0) as i32;
        let reach = (p.size / 20.0) as i32 + 1;
        let mut best: Option<(f32, usize)> = None;
        for n in (shelf - reach..=shelf + reach).filter_map(|s| shelves.get(&s)).flatten() {
            let l = &out[*n];
            let away = (l.base - p.base).abs();
            let (from, to) = (p.glyphs[0].left, p.glyphs[p.glyphs.len() - 1].right);
            // A footnote mark may stand high, but then it touches its word.
            let mark = p.size < 0.8 * l.size
                && p.glyphs.len() < 4
                && p.base < l.base
                && l.glyphs.iter().any(|g| {
                    let gap = (from - g.right).abs().min((g.left - to).abs());
                    gap < 0.15 * l.size
                });
            let reach = if mark { 0.55 } else { 0.4 };
            if away >= reach * l.size.max(p.size) || best.is_some_and(|b| b.0 <= away) {
                continue;
            }
            // Letters over other letters belong to another line.
            let wide: f32 = p.glyphs.iter().map(|g| g.right - g.left).sum();
            let busy: Vec<&Glyph> = l.glyphs.iter().filter(|g| g.right > from && g.left < to).collect();
            let both: f32 = p
                .glyphs
                .iter()
                .map(|g| busy.iter().map(|o| (g.right.min(o.right) - g.left.max(o.left)).max(0.0)).sum::<f32>())
                .sum();
            if both > 0.35 * wide.max(0.1) {
                continue;
            }
            best = Some((away, *n));
        }
        match best {
            Some((_, n)) => {
                out[n].size = out[n].size.max(p.size);
                out[n].glyphs.extend(p.glyphs);
            }
            None => {
                shelves.entry(shelf).or_default().push(out.len());
                out.push(Line { glyphs: p.glyphs, base: p.base, size: p.size });
            }
        }
    }
    for l in &mut out {
        l.glyphs.sort_by(|a, b| a.left.total_cmp(&b.left));
        for i in 1..l.glyphs.len() {
            let (before, g) = (&l.glyphs[i - 1], &l.glyphs[i]);
            // Neighbours in the file already know whether there is a space between them.
            if g.order > 0 && g.order == before.order + 1 || g.order > 0 && g.gap && g.order == before.order + 2 {
                continue;
            }
            // A character in another font may have landed between letters, so distances are measured after sorting.
            let room = (g.left - before.right) / l.size;
            l.glyphs[i].gap = room > if g.gap { 0.05 } else { 0.17 };
        }
    }
    out.sort_by(|a, b| a.base.total_cmp(&b.base).then(a.left().total_cmp(&b.left())));
    out
}

// ------------------------------------------------------------------- regions

enum Kind {
    Line(Line),
    Grid(Grid),
    Art(Art),
    Rule(Pen),
}

/// Something that takes a part of the height of the page.
struct Atom {
    rect: Rect,
    kind: Kind,
}

impl Atom {
    fn line(&self) -> Option<&Line> {
        if let Kind::Line(l) = &self.kind { Some(l) } else { None }
    }
    fn spans(&self, out: &mut Vec<(f32, f32)>) {
        match &self.kind {
            Kind::Line(l) => out.extend(l.glyphs.iter().map(|g| (g.left, g.right))),
            _ => out.push((self.rect.left, self.rect.right)),
        }
    }
}

/// Things standing side by side.
type Band = Vec<Atom>;

fn band_rect(b: &[Atom]) -> Rect {
    let first = b[0].rect;
    b.iter().skip(1).fold(first, |r, a| r.union(&a.rect))
}

fn region(stuff: Stuff, zone: &mut Zone, sheet: &mut Sheet) -> Vec<Block> {
    let Stuff { mut glyphs, grids, mut art, mut rules } = stuff;
    let mut atoms: Vec<Atom> = Vec::new();
    // A table inside a cell of another table waits for its turn there.
    let outer: Vec<bool> = grids
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let area = |g: &Grid| g.rect().width() * g.rect().height();
            !grids.iter().enumerate().any(|(j, o)| i != j && o.rect().holds(&g.rect(), 1.0) && area(o) > area(g))
        })
        .collect();
    let (top, mut inner): (Vec<_>, Vec<_>) = grids.into_iter().zip(outer).partition(|g| g.1);
    for (mut g, _) in top {
        let r = g.rect();
        let (inside, outside): (Vec<Glyph>, Vec<Glyph>) = glyphs.into_iter().partition(|x| g.holds(x));
        glyphs = outside;
        g.stuff.glyphs = inside;
        let (own, others): (Vec<_>, Vec<_>) = inner.into_iter().partition(|(i, _)| r.holds(&i.rect(), 1.0));
        inner = others;
        g.stuff.grids = own.into_iter().map(|(i, _)| i).collect();
        let (own, others): (Vec<_>, Vec<_>) = art.into_iter().partition(|a| r.holds(&a.rect, 1.0));
        art = others;
        g.stuff.art = own;
        let (own, others): (Vec<_>, Vec<_>) = rules.into_iter().partition(|(l, _)| r.holds(l, 1.0));
        rules = others;
        g.stuff.rules = own;
        atoms.push(Atom { rect: r, kind: Kind::Grid(g) });
    }
    atoms.extend(rules.into_iter().map(|(rect, pen)| Atom { rect, kind: Kind::Rule(pen) }));
    let ls = lines(&glyphs);
    atoms.extend(ls.into_iter().map(|l| {
        let (up, all) = l.metrics();
        let rect = Rect { left: l.left(), right: l.right(), top: l.base - up, bottom: l.base - up + all };
        Atom { rect, kind: Kind::Line(l) }
    }));
    for a in art {
        let r = a.rect;
        let meets = |o: &Atom| {
            let high = o.rect.bottom.min(r.bottom) - o.rect.top.max(r.top);
            high > 0.3 * o.rect.height().min(r.height()) && !matches!(o.kind, Kind::Rule(_)) || high > 0.8 * r.height()
        };
        let over = |o: &Atom| {
            let wide = o.rect.right.min(r.right) - o.rect.left.max(r.left);
            let high = o.rect.bottom.min(r.bottom) - o.rect.top.max(r.top);
            wide > 1.0 && high > 1.0
        };
        // A picture with something beside it or over it lies where it lay; otherwise it is a paragraph of its own.
        if atoms.iter().any(meets) || r.left < zone.left - 5.0 || r.right > zone.right + 5.0 {
            let behind = atoms.iter().any(over);
            sheet.floats.push(Picture {
                bytes: a.bytes,
                format: a.format,
                width: r.width(),
                height: r.height(),
                place: Place::OnPage { left: r.left, top: r.top, behind },
                sort: Sort::Plain,
                what: Content::default(),
            });
        } else {
            atoms.push(Atom { rect: r, kind: Kind::Art(a) });
        }
    }
    let mut bands = bands(atoms);
    if std::mem::take(&mut sheet.wide)
        && let Some(gap) = fold(&bands, zone)
    {
        return vec![columns(bands, Some(gap), zone, sheet)];
    }
    let mut out = Vec::new();
    let mut plain: Vec<Line> = Vec::new();
    while !bands.is_empty() {
        let n = tagged_run(&bands, sheet).unwrap_or(0);
        if n > 0 {
            let run: Vec<Band> = bands.drain(..n).collect();
            out.extend(paragraphs(&std::mem::take(&mut plain), zone, sheet));
            out.push(tagged(&run, zone, sheet));
            continue;
        }
        let n = column_run(&bands);
        if n > 0 {
            let run: Vec<Band> = bands.drain(..n).collect();
            out.extend(paragraphs(&std::mem::take(&mut plain), zone, sheet));
            out.push(columns(run, None, zone, sheet));
            continue;
        }
        for a in bands.remove(0) {
            let kind = match a.kind {
                Kind::Line(l) => {
                    plain.push(l);
                    continue;
                }
                other => other,
            };
            out.extend(paragraphs(&std::mem::take(&mut plain), zone, sheet));
            let before = (a.rect.top - zone.y).max(0.0);
            match kind {
                Kind::Grid(mut g) => {
                    g.mend();
                    if before > 0.5 {
                        out.push(room(before));
                    }
                    out.push(g.block(zone, sheet));
                    zone.y = zone.y.max(a.rect.top) + a.rect.height();
                }
                Kind::Art(p) if !p.text.is_empty() => {
                    // Read text keeps the place of its picture: a table of one cell.
                    let mut blocks = p.text;
                    // An older version did not say how sure it was.
                    if p.sure.is_none_or(|s| s < crate::ocr::CLEAR) {
                        blocks::each_paragraph(&mut blocks, &mut |p| p.origin.doubt = true);
                    }
                    blocks.retain(|b| match b {
                        Block::Picture(f) if matches!(f.place, Place::OnPage { .. }) => {
                            sheet.floats.push(f.clone());
                            false
                        }
                        _ => true,
                    });
                    if before > 0.5 {
                        out.push(room(before));
                    }
                    out.push(Block::Table(Table {
                        widths: vec![p.rect.width()],
                        rows: vec![vec![Cell { span: 1, blocks, ..Cell::default() }]],
                        heights: vec![p.rect.height()],
                        left: p.rect.left - zone.left,
                        ..Table::default()
                    }));
                    zone.y = zone.y.max(p.rect.top) + p.rect.height();
                }
                Kind::Art(p) => {
                    let (l, r) = (p.rect.left - zone.left, zone.edge - p.rect.right);
                    let middle = (l - r).abs() < 6.0 && l > 6.0;
                    let align = if middle { Align::Center } else { Align::Left };
                    let left = if middle { 0.0 } else { l.max(0.0) };
                    out.push(Block::Picture(Picture {
                        bytes: p.bytes,
                        format: p.format,
                        width: p.rect.width(),
                        height: p.rect.height(),
                        place: Place::Inline { align, left, before },
                        sort: Sort::Plain,
                        what: Content::default(),
                    }));
                    zone.y = zone.y.max(p.rect.top) + p.rect.height() + 3.0;
                }
                Kind::Rule(pen) => {
                    let style = Style { size: 1.0, ..Style::default() };
                    let edge = Edge { width: pen.width, color: pen.color, double: false };
                    out.push(Block::Para(Para {
                        runs: vec![Run { text: String::new(), style }],
                        left: a.rect.left - zone.left,
                        right: zone.right - a.rect.right,
                        before: (before - 1.0).max(0.0),
                        pitch: Pitch::Exact(1.0),
                        rule_below: Some(edge),
                        ..Para::default()
                    }));
                    zone.y = zone.y.max(a.rect.top - 1.0) + 1.0 + pen.width;
                }
                Kind::Line(_) => {}
            }
        }
    }
    out.extend(paragraphs(&plain, zone, sheet));
    out
}

/// An empty line of this height.
fn room(height: f32) -> Block {
    let runs = vec![Run { text: String::new(), style: Style { size: 1.0, ..Style::default() } }];
    let rest = (height - 1.0).max(0.0);
    Block::Para(Para { runs, pitch: Pitch::Exact(1.0), before: rest, ..Para::default() })
}

fn bands(mut atoms: Vec<Atom>) -> Vec<Band> {
    atoms.sort_by(|a, b| a.rect.top.total_cmp(&b.rect.top).then(a.rect.left.total_cmp(&b.rect.left)));
    let mut out: Vec<Band> = Vec::new();
    for a in atoms {
        let beside = |o: &Atom| {
            let high = o.rect.bottom.min(a.rect.bottom) - o.rect.top.max(a.rect.top);
            let apart = o.rect.right <= a.rect.left + 1.0 || a.rect.right <= o.rect.left + 1.0;
            apart && high > 0.35 * o.rect.height().min(a.rect.height()).max(0.5)
        };
        // Look back a little: a tall thing may stand beside several lines.
        let from = out.len().saturating_sub(12);
        let hit = (from..out.len()).find(|n| out[*n].iter().any(beside));
        match hit {
            Some(n) => {
                let later: Vec<Band> = out.drain(n + 1..).collect();
                out[n].extend(later.into_iter().flatten());
                out[n].push(a);
            }
            None => out.push(vec![a]),
        }
    }
    out
}

/// Empty vertical strips inside bands.
fn gutters(bands: &[Band]) -> Vec<(f32, f32)> {
    let size = bands.iter().flatten().filter_map(Atom::line).map(|l| l.size).fold(0.0, f32::max);
    let mut spans = Vec::new();
    bands.iter().flatten().for_each(|a| a.spans(&mut spans));
    strips(spans, (1.2 * size).max(10.0))
}

fn strips(mut spans: Vec<(f32, f32)>, least: f32) -> Vec<(f32, f32)> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut end = spans.first().map_or(0.0, |s| s.1);
    for (a, b) in spans {
        if a - end >= least {
            out.push((end, a));
        }
        end = end.max(b);
    }
    out
}

/// How many bands from the first one stand in columns.
fn column_run(bands: &[Band]) -> usize {
    let mixed = |b: &Band| b.len() > 1;
    if gutters(&bands[..1]).is_empty() {
        return 0;
    }
    let mut end = 1;
    while end < bands.len() {
        let gaps = gutters(&bands[..=end]);
        if gaps.is_empty() {
            break;
        }
        // A large distance ends the columns.
        let (above, below) = (band_rect(&bands[end - 1]), band_rect(&bands[end]));
        let size = bands[end].iter().filter_map(Atom::line).map(|l| l.size).fold(8.0, f32::max);
        if below.top - above.bottom > 4.0 * size {
            break;
        }
        end += 1;
    }
    // End of the columns: next comes a line only on the left and lower, which is already the next paragraph.
    while end > 1 {
        let edge = gutters(&bands[..end])[0].0;
        let (last, before) = (band_rect(&bands[end - 1]), band_rect(&bands[end - 2]));
        if last.right <= edge + 1.0 && last.top - before.bottom > 0.5 * last.height().min(20.0) {
            end -= 1
        } else {
            break;
        }
    }
    let gaps = gutters(&bands[..end]);
    let both = |b: &&Band| {
        let r = band_rect(b);
        gaps.iter().any(|g| r.left < g.0 && r.right > g.1)
    };
    let run = &bands[..end];
    let blank = |b: &Band| b.iter().filter_map(Atom::line).any(|l| l.glyphs.iter().any(|g| g.ch == BLANK));
    if both(&&run[0]) && (run.iter().filter(both).count() >= 2 || run.len() >= 4) && !run.iter().all(blank) {
        // One gap that holds a list mark is not a column.
        let marks = run.iter().all(|b| {
            let left: String = b.iter().filter_map(Atom::line).map(Line::text).next().unwrap_or_default();
            b.iter().all(|a| a.rect.left > gaps[0].0) || marker(&left)
        });
        return if gaps.len() == 1 && marks { 0 } else { end };
    }
    // Things side by side that are not one line of text.
    let one_line = !mixed(&run[0]) && run[0][0].line().is_some();
    if one_line || !both(&&run[0]) { 0 } else { 1 + run[1..].iter().take_while(|b| mixed(b)).count() }
}

/// The part of a band between two edges.
fn cut(bands: &[Band], from: f32, to: f32) -> Stuff {
    let mut out = Stuff::default();
    for a in bands.iter().flatten() {
        let here = |x: f32| x >= from - 0.5 && x < to - 0.5;
        match &a.kind {
            Kind::Line(l) => out.glyphs.extend(l.glyphs.iter().filter(|g| here(g.left)).cloned()),
            _ if !here(a.rect.left) => {}
            Kind::Grid(g) => {
                let mut g = g.clone();
                let own = std::mem::take(&mut g.stuff);
                out.glyphs.extend(own.glyphs);
                out.grids.extend(own.grids);
                out.art.extend(own.art);
                out.rules.extend(own.rules);
                out.grids.push(g);
            }
            Kind::Art(p) => out.art.push(p.clone()),
            Kind::Rule(p) => out.rules.push((a.rect, *p)),
        }
    }
    out
}

fn is_empty(s: &Stuff) -> bool {
    s.glyphs.is_empty() && s.grids.is_empty() && s.art.is_empty() && s.rules.is_empty()
}

/// Two pages side by side on one sheet: the only free strip from top to bottom, near the middle.
fn fold(bands: &[Band], zone: &Zone) -> Option<(f32, f32)> {
    let mut spans = Vec::new();
    bands.iter().flatten().for_each(|a| a.spans(&mut spans));
    let gaps = strips(spans, 5.0);
    let [gap] = gaps.as_slice() else { return None };
    let at = (gap.0.midpoint(gap.1) - zone.left) / (zone.right - zone.left).max(1.0);
    // How many lines and rows stand there. A whole table is one piece of the page.
    let side = |a: f32, b: f32| {
        let part = cut(bands, a, b);
        lines(&part.glyphs).len() + part.grids.iter().map(|g| g.ys.len()).sum::<usize>()
    };
    ((0.35..0.65).contains(&at) && side(f32::MIN, gap.0) > 5 && side(gap.1, f32::MAX) > 5).then_some(*gap)
}

/// Text in columns. With `fold` these are two pages on one sheet and nothing ties their lines together.
fn columns(run: Vec<Band>, fold: Option<(f32, f32)>, zone: &mut Zone, sheet: &mut Sheet) -> Block {
    let gaps = fold.map_or_else(|| gutters(&run), |g| vec![g]);
    let whole = run.iter().map(|b| band_rect(b)).reduce(|a, b| a.union(&b));
    let whole = whole.unwrap_or(Rect { left: zone.left, right: zone.right, top: zone.y, bottom: zone.y });
    let mut xs = vec![zone.left.min(whole.left)];
    // Text in columns starts at one place; numbers end at one place and need a little air on the left.
    xs.extend(gaps.iter().map(|g| (g.1 - 2.0).max(g.0.midpoint(g.1))));
    xs.push(zone.right.max(whole.right));
    let count = xs.len() - 1;
    let outer = |n: usize| if n + 1 == count { f32::MAX } else { xs[n + 1] };
    let first = |n: usize| if n == 0 { f32::MIN } else { xs[n] };
    let filled = |b: &Band, n: usize| !is_empty(&cut(std::slice::from_ref(b), first(n), outer(n)));
    // Text that fills the column almost completely is running text. Otherwise these are rows of a table without lines.
    let dense = |n: usize| {
        let edge = if n < gaps.len() { gaps[n].0 } else { whole.right };
        let mut wide: Vec<f32> = run
            .iter()
            .filter_map(|b| {
                let part = cut(std::slice::from_ref(b), first(n), outer(n));
                let r = extent(&part)?;
                Some(r.width() / (edge - xs[n]).max(1.0))
            })
            .collect();
        wide.sort_by(f32::total_cmp);
        wide.len() >= 3 && wide[wide.len() / 2] > 0.7
    };
    let flowing = fold.is_some() || gaps.len() <= 2 && (0..count).all(dense);
    let mut starts = vec![0];
    if !flowing {
        for (i, b) in run.iter().enumerate().skip(1) {
            let above = band_rect(&run[i - 1]);
            let size = b.iter().filter_map(Atom::line).map(|l| l.size).fold(0.0, f32::max);
            let far = band_rect(b).top - above.bottom > 0.45 * size;
            let cells = (0..count).filter(|n| filled(b, *n)).count();
            if cells >= 2 && filled(b, 0) || far && cells >= 1 {
                starts.push(i);
            }
        }
    }
    starts.push(run.len());
    let mut edges: Vec<f32> = starts[..starts.len() - 1].iter().map(|i| band_rect(&run[*i]).top).collect();
    let before = (edges[0] - zone.y).max(0.0);
    // The room above a table without lines is a part of its first row.
    edges[0] -= before;
    edges.push(whole.bottom);
    let mut rows = Vec::new();
    let mut heights = Vec::new();
    for (n, w) in starts.windows(2).enumerate() {
        let mut row = Vec::new();
        for c in 0..count {
            let part = cut(&run[w[0]..w[1]], first(c), outer(c));
            let edge = extent(&cut(&run, first(c), outer(c))).map_or(xs[c + 1], |r| r.right).min(xs[c + 1]);
            let mut inner = Zone { left: xs[c], right: xs[c + 1], edge, y: edges[n], narrow: fold.is_none() };
            row.push(Cell { span: 1, blocks: region(part, &mut inner, sheet), ..Cell::default() });
        }
        rows.push(row);
        heights.push((edges[n + 1] - edges[n]).max(0.0));
    }
    zone.y = whole.bottom.max(zone.y);
    let widths = xs.windows(2).map(|w| w[1] - w[0]).collect();
    Block::Table(Table { widths, rows, heights, left: xs[0] - zone.left, ..Table::default() })
}

// ------------------------------------------------------- tables named by the file

fn slot_of(l: &Line, sheet: &Sheet) -> Option<Slot> {
    let slots: Vec<Option<Slot>> =
        l.glyphs.iter().filter(|g| g.tag > 0).map(|g| sheet.slots.get(g.tag as usize - 1).copied().flatten()).collect();
    let first = slots.first().copied().flatten()?;
    slots.iter().all(|s| s.is_some_and(|s| s.table == first.table)).then_some(first)
}

/// How many bands from the first one the file itself calls a table.
fn tagged_run(bands: &[Band], sheet: &Sheet) -> Option<usize> {
    let table = |b: &Band| {
        let mut all = b.iter().map(|a| a.line().and_then(|l| slot_of(l, sheet)));
        let first = all.next()??;
        all.all(|s| s.is_some_and(|s| s.table == first.table)).then_some(first.table)
    };
    let own = table(&bands[0])?;
    let n = bands.iter().take_while(|b| table(b) == Some(own)).count();
    let slots: Vec<Slot> = glyphs_of(&bands[..n]).filter_map(|g| slot(g, sheet)).collect();
    let cols: BTreeSet<u32> = slots.iter().map(|s| s.col).collect();
    // The file may be wrong: a cell never ends in the middle of a word or of a phrase.
    let torn = bands[..n].iter().flatten().filter_map(Atom::line).any(|l| {
        l.glyphs.windows(2).any(|w| {
            let (a, b) = (slot(&w[0], sheet), slot(&w[1], sheet));
            a.is_some() && b.is_some() && a != b && w[1].left - w[0].right < 0.6 * l.size
        })
    });
    if torn {
        return None;
    }
    // Columns must really stand side by side.
    let lefts: Vec<(f32, f32)> = cols
        .iter()
        .map(|c| {
            glyphs_of(&bands[..n])
                .filter(|g| slot(g, sheet).is_some_and(|s| s.col == *c && s.cols == 1))
                .fold((f32::MAX, f32::MIN), |e, g| (e.0.min(g.left), e.1.max(g.right)))
        })
        .collect();
    (cols.len() > 1 && lefts.windows(2).all(|w| w[0].1 <= w[1].0 + 1.0 && w[0].0 < f32::MAX && w[1].0 < f32::MAX))
        .then_some(n)
}

fn glyphs_of(bands: &[Band]) -> impl Iterator<Item = &Glyph> {
    bands.iter().flatten().filter_map(Atom::line).flat_map(|l| &l.glyphs)
}

fn slot(g: &Glyph, sheet: &Sheet) -> Option<Slot> {
    sheet.slots.get((g.tag as usize).checked_sub(1)?).copied().flatten()
}

/// A table without lines whose cells the file names.
fn tagged(run: &[Band], zone: &mut Zone, sheet: &mut Sheet) -> Block {
    let mut cells: BTreeMap<(u32, u32), (Slot, Vec<Glyph>)> = BTreeMap::new();
    let mut last = None;
    for g in glyphs_of(run) {
        let Some(s) = slot(g, sheet).or(last) else { continue };
        last = Some(s);
        cells.entry((s.row, s.col)).or_insert_with(|| (s, Vec::new())).1.push(g.clone());
    }
    let cols: BTreeSet<u32> = cells.keys().map(|k| k.1).collect();
    let cols: Vec<u32> = cols.into_iter().collect();
    let rows: BTreeSet<u32> = cells.keys().map(|k| k.0).collect();
    let single = |c: u32| cells.values().filter(move |(s, _)| s.col == c && s.cols == 1).flat_map(|(_, g)| g);
    let mut xs = vec![zone.left.min(single(cols[0]).map(|g| g.left).fold(f32::MAX, f32::min))];
    xs.extend(cols[1..].iter().map(|c| single(*c).map(|g| g.left).fold(f32::MAX, f32::min)));
    let edges: Vec<f32> = cols.iter().map(|c| single(*c).map(|g| g.right).fold(0.0, f32::max)).collect();
    xs.push(zone.right.max(edges[edges.len() - 1]));
    let count = cols.len();
    let top = |g: &[Glyph]| lines(g).first().map_or(f32::MAX, Line::top);
    let mut tops: Vec<f32> = rows
        .iter()
        .map(|r| cells.iter().filter(|(k, _)| k.0 == *r).map(|(_, c)| top(&c.1)).fold(f32::MAX, f32::min))
        .collect();
    let bottom = run.iter().map(|b| band_rect(b).bottom).fold(0.0, f32::max);
    tops[0] = tops[0].min(zone.y);
    tops.push(bottom);
    let mut out = Vec::new();
    let mut heights = Vec::new();
    for (n, r) in rows.iter().enumerate() {
        let mut row = Vec::new();
        let mut c = 0;
        while c < count {
            let (span, blocks) = match cells.remove(&(*r, cols[c])) {
                Some((s, glyphs)) => {
                    let span = cols[c..].iter().take_while(|v| **v < s.col + s.cols).count().max(1);
                    let own = glyphs.iter().map(|g| g.right).fold(0.0, f32::max);
                    let edge = edges[c + span - 1].max(own).min(xs[c + span]);
                    let mut inner = Zone { left: xs[c], right: xs[c + span], edge, y: tops[n], narrow: false };
                    let stuff = Stuff { glyphs, ..Stuff::default() };
                    (span, region(stuff, &mut inner, sheet))
                }
                None => (1, Vec::new()),
            };
            row.push(Cell { span, blocks, ..Cell::default() });
            c += span;
        }
        out.push(row);
        heights.push((tops[n + 1] - tops[n]).max(0.0));
    }
    zone.y = bottom.max(zone.y);
    let widths = xs.windows(2).map(|w| w[1] - w[0]).collect();
    Block::Table(Table { widths, rows: out, heights, left: xs[0] - zone.left, ..Table::default() })
}

// ----------------------------------------------------------------- text

fn cell_text(cell: &Cell) -> String {
    let mut out = String::new();
    for b in &cell.blocks {
        if let Block::Para(p) = b {
            p.runs.iter().for_each(|r| out.push_str(&r.text));
        }
    }
    out
}

/// Words of the document: they tell a word cut at the end of a line from a word with a hyphen of its own.
#[derive(Default)]
pub(crate) struct Words(HashSet<String>);

impl Words {
    pub(crate) fn collect(pages: &[Page]) -> Self {
        let mut out = HashSet::new();
        for l in pages.iter().flat_map(|p| lines(&p.glyphs)) {
            let text = l.text().to_lowercase();
            for word in text.split_whitespace() {
                let word = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\u{AD}');
                // The last word of a line may be only a half.
                if word.ends_with(['-', '\u{AD}']) {
                    continue;
                }
                out.extend(word.split('-').filter(|w| w.chars().count() > 2).map(str::to_string));
                out.insert(word.to_string());
            }
        }
        Self(out)
    }

    /// «Rimsky-/Korsakov», «tax-/exempt» keep the hyphen, «agree-/ment» does not.
    fn keep_hyphen(&self, left: &str, right: &str) -> bool {
        const AFTER: [&str; 5] = ["то", "либо", "нибудь", "таки", "небудь"];
        const BEFORE: [&str; 6] = ["кое", "по", "во", "из", "self", "non"];
        let (left, right) = (left.to_lowercase(), right.to_lowercase());
        if self.0.contains(&format!("{left}{right}")) {
            return false;
        }
        let long = |w: &str, n: usize| w.chars().count() >= n && self.0.contains(w);
        self.0.contains(&format!("{left}-{right}"))
            || AFTER.contains(&right.as_str())
            || BEFORE.contains(&left.as_str()) && long(&right, 3)
            || long(&left, 3) && long(&right, 3)
            || long(&left, 6)
    }
}

/// Joins pieces of one paragraph; the hyphenation is removed.
fn join(to: &mut Vec<Run>, from: Vec<Run>, words: &Words) {
    let next = from.first().and_then(|r| r.text.chars().next());
    // A hyphen may be set in another font; then the letter before it is in the previous piece.
    let mut back = to.iter().rev().flat_map(|r| r.text.chars().rev());
    let mark = back.next();
    let left: String = back.take_while(|c| c.is_alphabetic()).collect();
    let left: String = left.chars().rev().collect();
    let before = to.iter().rev().flat_map(|r| r.text.chars().rev()).nth(1);
    let right: String = from.iter().flat_map(|r| r.text.chars()).take_while(|c| c.is_alphabetic()).collect();
    if let Some(last) = to.last_mut() {
        let low = before.is_some_and(char::is_lowercase) && next.is_some_and(char::is_lowercase);
        let digits = before.is_some_and(|c| c.is_ascii_digit()) && next.is_some_and(|c| c.is_ascii_digit());
        let known =
            before.is_some_and(char::is_alphabetic) && next.is_some_and(|c| c.is_alphabetic() || c.is_ascii_digit());
        match mark {
            // PDFium marks every hyphen at the end of a line this way: «Rimsky-/Korsakov», «63-19-/85».
            Some('\u{AD}') => {
                last.text.pop();
                if !low || words.keep_hyphen(&left, &right) {
                    last.text.push('-');
                }
            }
            // A phone number goes on: no space inside.
            Some('-') if digits => {}
            // «agree-/ment» is hyphenation; «Rimsky-/Korsakov» is part of a name.
            Some('-') if known => {
                if low && !words.keep_hyphen(&left, &right) {
                    last.text.pop();
                }
            }
            _ => last.text.push(' '),
        }
    }
    for run in from {
        match to.last_mut() {
            Some(last) if last.style == run.style => last.text.push_str(&run.text),
            _ => to.push(run),
        }
    }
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
        // The number in the corner of a crossword square: tiny, of another colour, and the next letter follows at once.
        let corner = |g: &Glyph| g.size < 0.5 * main.size && g.color != main.color;
        if !ends && corner(&glyphs[i]) && glyphs.get(i + run).is_some_and(|g| g.color == main.color) {
            i += run + 1;
            continue;
        }
        for g in &mut glyphs[i..i + run] {
            let ch = superscript(g.ch).filter(|_| mark).unwrap_or(g.ch);
            *g = Glyph { ch, base: main.base, size: main.size, ..g.clone() };
        }
        i += run + 1;
    }
}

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

// ---------------------------------------------------------------------- paragraphs

struct Group<'a> {
    lines: Vec<&'a Line>,
    /// The text goes on from a new line because the author wanted so.
    breaks: Vec<bool>,
    /// Where its lines end.
    edge: f32,
}

fn paragraphs(ls: &[Line], zone: &mut Zone, sheet: &Sheet) -> Vec<Block> {
    let mut out = Vec::new();
    if ls.is_empty() {
        return out;
    }
    let (left, right) = (zone.left, zone.edge);
    let width = (right - left).max(1.0);
    let mut pitches: Vec<f32> = ls.windows(2).map(|w| (w[1].base - w[0].base) / w[0].size.max(1.0)).collect();
    pitches.sort_by(f32::total_cmp);
    // The usual line spacing is the lower quartile: large gaps between paragraphs do not distort it.
    let mut usual = pitches.get(pitches.len() / 4).copied().unwrap_or(1.2);
    // Short paragraphs far apart, as in a cell with an address: only the lines closest to each other are of one text.
    if let Some(least) = pitches.first().filter(|p| **p > 0.95 && **p * 1.3 < usual) {
        usual = *least;
    }
    let usual = usual.clamp(0.9, 2.2);
    for g in groups(ls, zone, usual) {
        let (first, last) = (g.lines[0], g.lines[g.lines.len() - 1]);
        let count = g.lines.len();
        let mut p = Para::default();
        let place = |l: &Line| {
            let (up, all) = l.metrics();
            Rect { left: l.left(), right: l.right(), top: l.base - up, bottom: l.base - up + all }
        };
        p.origin.at = g.lines.iter().map(|l| place(l)).reduce(|a, b| a.union(&b)).map(|r| blocks::spot(&r));
        let mark = list_mark(first);
        for (n, l) in g.lines.iter().enumerate() {
            let own = runs(l, zone, sheet, if n == 0 { mark } else { None }, &mut p.tabs);
            if g.breaks[n] {
                if let Some(r) = p.runs.last_mut() {
                    r.text.push('\n');
                }
                p.runs.extend(own);
            } else {
                join(&mut p.runs, own, &sheet.words);
            }
        }
        let rest = g.lines[1..].iter().map(|l| l.left()).fold(f32::MAX, f32::min);
        let tight = |l: &&Line| g.edge - l.right() < 2.0;
        if g.lines.iter().all(|l| centered(l, left, right))
            && !g.lines.windows(3).any(|three| even(three.iter().copied()))
            && mark.is_none()
        {
            p.align = Align::Center;
            p.right = zone.right - right;
        } else if g.lines.iter().all(|l| right - l.right() < 3.0 && l.left() - left > width * 0.3) && p.tabs.is_empty()
        {
            p.align = Align::Right;
            p.right = (zone.right - last.right()).max(0.0);
        } else {
            let full = g.lines[..count - 1].iter().zip(&g.breaks[1..]).all(|(l, b)| *b || tight(l));
            if count > 1 && full && !g.breaks[1..].iter().all(|b| *b) && (count > 2 || width > 200.0) {
                p.align = Align::Both;
            }
            let text = mark.map(|i| first.glyphs[i].left);
            let body = match (count, text) {
                (1, Some(at)) => at,
                (1, None) => first.left(),
                // Lines after a mark start under the text or under the mark itself.
                _ => rest,
            };
            // A single line with a small indent is a first-line indent.
            let own = if count == 1 && text.is_none() && body - left < 60.0 && p.tabs.is_empty() { left } else { body };
            p.left = own - left;
            p.first = first.left() - own;
            if let Some(at) = text
                && (at - own).abs() > 1.0
            {
                p.tabs.insert(0, Tab { at: at - left, ..Tab::default() });
            }
            if count > 1 {
                p.right = (zone.right - g.edge - 0.7).max(0.0);
            }
        }
        // A line that only just fits would break in Word, where letters are a hair wider: let it out over the edge.
        let widest = g.lines.iter().map(|l| l.right() - l.left()).fold(0.0, f32::max);
        let end = g.lines.iter().map(|l| l.right()).fold(0.0, f32::max);
        let extra = (0.03 * widest).min(12.0);
        if count > 1 {
            // Here more room could pull a word up from the next line.
            if p.align == Align::Left && end + 1.5 > zone.right {
                p.right = zone.right - end - 1.5;
            }
        } else if p.align == Align::Center && widest + 2.0 * extra > width {
            p.left -= extra;
            p.right -= extra;
        } else if p.align == Align::Left && end + extra > zone.right {
            p.right = -extra;
        }
        // The room above and between the lines.
        let (up, one) = first.metrics();
        let step = if count > 1 { (last.base - first.base) / (count - 1) as f32 } else { one };
        let times = step / one;
        let free = first.base - up - zone.y;
        zone.y += if (0.97..=3.0).contains(&times) && free > -1.5 {
            let times = if times < 1.03 { 1.0 } else { times };
            p.pitch = Pitch::Times(times);
            p.before = free.max(0.0);
            p.before + times * one * count as f32
        } else {
            // Lines closer than the font wants them. Word puts the base at four fifths of an exact line.
            let step = if count > 1 { step } else { one.min((first.base - zone.y) / 0.8) };
            let step = step.max(blocks::LEAST_LINE * first.size);
            p.pitch = Pitch::Exact(step);
            p.before = (first.base - 0.8 * step - zone.y).max(0.0);
            p.before + step * count as f32
        };
        p.open = last.right() > right - width * 0.12 && !last.text().ends_with(['.', ';', ':']);
        out.push(Block::Para(p));
    }
    out
}

fn groups<'a>(ls: &'a [Line], zone: &Zone, pitch: f32) -> Vec<Group<'a>> {
    let (left, right) = (zone.left, zone.edge);
    let width = (right - left).max(1.0);
    // A narrow block, for example an abstract, stands in the middle as a whole; its lines do not.
    let block = |n: usize| (n.saturating_sub(2)..=n).any(|i| ls.get(i..i + 3).is_some_and(|three| even(three.iter())));
    let middle = |n: usize| centered(&ls[n], left, right) && !block(n);
    let mut out: Vec<Group> = Vec::new();
    // Too many lines under one name: the outline of the file is of no use.
    let mut names: BTreeMap<u32, usize> = BTreeMap::new();
    ls.iter().for_each(|l| *names.entry(l.tag()).or_default() += 1);
    let useless = names.iter().any(|(t, n)| *t > 0 && *n > 25 && *n * 10 > ls.len() * 8);
    let tag = |l: &Line| if useless { 0 } else { l.tag() };
    for (n, l) in ls.iter().enumerate() {
        let mut wrapped = false;
        let fresh = out.last().is_none_or(|g| {
            let (first, prev) = (g.lines[0], g.lines[g.lines.len() - 1]);
            let text = prev.text();
            let one = list_mark(first).is_none() || g.lines.len() > 1;
            let split = has_tab(prev, one) || has_tab(l, true);
            let far = l.base - prev.base > (pitch * 1.3).max(pitch + 0.25) * prev.size.max(l.size);
            let look = (l.size - prev.size).abs() > 1.0;
            let edge = narrow(ls, n, right).unwrap_or(right);
            let word = 0.3 * l.size + l.first_word();
            // A line in the middle or at the right has its free room on the left.
            let aside = middle(n - 1) && middle(n)
                || right - prev.right() < 2.0 && right - l.right() < 2.0 && prev.left() - left > width * 0.3;
            let fits = if aside {
                prev.right() - prev.left() + word < width * 0.97
            } else {
                prev.right() + word < edge - width * 0.03
            };
            // Short lines of a stamp or an address: the longest of them only looks full.
            let own = zone.narrow
                && l.glyphs[0].ch.is_uppercase()
                && !text.ends_with([',', '-', '\u{AD}'])
                && ls.iter().filter(|l| right - l.right() < 3.0).count() * 3 <= ls.len() + 1;
            // The name of a paper in the middle of the page: every sentence is a line of its own.
            let ended = text.ends_with(['.', ';', ':']);
            let even = (prev.left() - left - right + prev.right()).abs() < width * 0.03;
            if ended && even && middle(n) {
                return true;
            }
            let (a, b) = (tag(prev), tag(l));
            if a > 0 && b > 0 && !split {
                wrapped = fits && !look;
                return a != b || l.base - prev.base > 3.0 * prev.size.max(l.size);
            }
            let shift = l.left() - prev.left();
            let after_mark =
                g.lines.len() == 1 && list_mark(first).is_some_and(|i| (first.glyphs[i].left - l.left()).abs() < 3.0);
            let indent = !after_mark
                && (shift > 8.0 && g.lines.len() > 1
                    || shift > 8.0 && !marker(&text) && !middle(n - 1)
                    // The first line stood further right than the second: a line to the right again is a new beginning.
                    || g.lines.len() > 1 && shift > 4.0);
            let middle = middle(n - 1) != middle(n) && prev.right() < right - width * 0.1;
            split
                || far
                || look
                || fits
                || own
                || indent
                || middle
                || marker(&l.text()) && (ended || l.left() <= first.left() + 1.0)
        });
        match out.last_mut() {
            Some(g) if !fresh => {
                g.lines.push(l);
                g.breaks.push(wrapped);
            }
            _ => out.push(Group { lines: vec![l], breaks: vec![false], edge: right }),
        }
    }
    for g in &mut out {
        if g.lines.len() > 1 {
            g.edge = g.lines.iter().map(|l| l.right()).fold(0.0, f32::max).max(left + 10.0);
            if right - g.edge < 12.0 {
                g.edge = right;
            }
        }
    }
    out
}

/// Text up or down the edge of the sheet stands there in a table of its own, which takes no room from the others.
fn sideways(t: Aside, blocks: &mut Vec<Block>) {
    let style = Style { size: t.size, font: "Arial", ..Style::default() };
    let origin = Origin { at: Some(blocks::spot(&t.rect)), ..Origin::default() };
    let para = Block::Para(Para { runs: vec![Run { text: t.text, style }], origin, ..Para::default() });
    let last = blocks.iter().rposition(|b| matches!(b, Block::Para(_)));
    let (wide, high) = (t.rect.width().max(1.2 * t.size), t.rect.height());
    // The table hangs on the paragraph after it; the first one of the page may belong to the page before.
    let Some(at) = last.filter(|n| *n > 0 && high > t.rect.width()) else {
        blocks.push(para);
        return;
    };
    let turn = if t.up { Turn::Up } else { Turn::Down };
    let cell = Cell { span: 1, blocks: vec![para], turn, ..Cell::default() };
    let table = Table {
        widths: vec![wide],
        rows: vec![vec![cell]],
        // Another font may be wider.
        heights: vec![high * 1.05],
        on_page: Some([t.rect.left, t.rect.top]),
        ..Table::default()
    };
    blocks.insert(at, Block::Table(table));
}

/// The right edge of a block of lines narrower than the page: at least three full lines of one text.
fn narrow(ls: &[Line], n: usize, right: f32) -> Option<f32> {
    let like = |a: &Line, b: &Line| {
        (a.size - b.size).abs() < 0.6 && (a.left() - b.left()).abs() < 40.0 && (b.base - a.base).abs() < 1.8 * a.size
    };
    let mut from = n;
    while from > 0 && like(&ls[from - 1], &ls[from]) {
        from -= 1;
    }
    let mut to = n;
    while to + 1 < ls.len() && like(&ls[to], &ls[to + 1]) {
        to += 1;
    }
    let part = &ls[from..=to];
    let edge = part.iter().map(Line::right).fold(0.0, f32::max);
    let long = part.iter().filter(|l| edge - l.right() < 3.0).count();
    (part.len() >= 3 && long * 2 >= part.len() && long >= 2 && edge < right - 12.0).then_some(edge)
}

/// Do these lines of one text begin at one place?
fn even<'a>(mut ls: impl Iterator<Item = &'a Line>) -> bool {
    let Some(first) = ls.next() else { return false };
    let mut base = first.base;
    ls.all(|l| {
        let step = l.base - std::mem::replace(&mut base, l.base);
        (l.left() - first.left()).abs() < 1.0 && (l.size - first.size).abs() < 0.6 && step < 1.8 * l.size
    })
}

fn centered(l: &Line, left: f32, right: f32) -> bool {
    let (a, b) = (l.left() - left, right - l.right());
    a > (right - left) * 0.05 && (a - b).abs() < ((right - left) * 0.03).max(4.0)
}

/// The letter after the mark of a list: «1.», «a)», «–».
fn list_mark(l: &Line) -> Option<usize> {
    let word = l.glyphs.iter().skip(1).position(|g| g.gap).map(|i| i + 1).filter(|i| *i < 9)?;
    let text: String = l.glyphs[..word].iter().map(|g| g.ch).collect();
    let room = l.glyphs[word].left - l.glyphs[word - 1].right;
    // With an ordinary space after it the mark is a part of the text.
    let mut usual: Vec<f32> = (word + 1..l.glyphs.len())
        .filter(|i| l.glyphs[*i].gap && l.glyphs[*i].ch != '.')
        .map(|i| l.glyphs[i].left - l.glyphs[i - 1].right)
        .collect();
    usual.sort_by(f32::total_cmp);
    let usual = usual.get(usual.len() / 2).copied().unwrap_or(0.3 * l.size);
    let least = (0.45 * l.size).max(1.5 * usual);
    let letter = text.chars().count() == 1 && text.chars().all(char::is_lowercase);
    let number = (letter || text.len() <= 2 && text.bytes().all(|b| b.is_ascii_digit())) && room > 0.9 * l.size;
    ((marker(&text) || number) && room > least && room < 6.0 * l.size.max(8.0)).then_some(word)
}

/// The letters before which there is much more room than between words.
fn wide_gaps(l: &Line) -> Vec<usize> {
    let mut usual: Vec<f32> =
        (1..l.glyphs.len()).filter(|i| l.glyphs[*i].gap).map(|i| l.glyphs[i].left - l.glyphs[i - 1].right).collect();
    usual.sort_by(f32::total_cmp);
    let usual = usual.get(usual.len() / 3).copied().unwrap_or(0.0).min(0.6 * l.size);
    let least = (1.6 * l.size).max(11.0).max(3.0 * usual).max(0.55 * l.size + 3.0 * usual);
    (1..l.glyphs.len()).filter(|i| l.glyphs[*i].left - l.glyphs[*i - 1].right > least).collect()
}

fn has_tab(l: &Line, whole: bool) -> bool {
    let mark = if whole { None } else { list_mark(l) };
    wide_gaps(l).iter().any(|i| Some(*i) != mark) || l.glyphs.iter().any(|g| g.ch == BLANK) || leader(l).is_some()
}

/// Dots that lead to the number of a page: from which letter to which.
fn leader(l: &Line) -> Option<(usize, usize)> {
    let mut from = 0;
    for i in 0..=l.glyphs.len() {
        if l.glyphs.get(i).is_some_and(|g| g.ch == '.') {
            continue;
        }
        if i - from >= 6 {
            return Some((from, i));
        }
        from = i + 1;
    }
    None
}

fn runs(l: &Line, zone: &Zone, sheet: &Sheet, mark: Option<usize>, tabs: &mut Vec<Tab>) -> Vec<Run> {
    let wide = wide_gaps(l);
    let dotted = leader(l);
    let mut out: Vec<Run> = Vec::new();
    let mut stop = |at: f32, kind: TabKind, leader: Leader| tabs.push(Tab { at: at - zone.left, kind, leader });
    let mut space = String::new();
    let mut rooms: Vec<f32> =
        (1..l.glyphs.len()).filter(|i| l.glyphs[*i].gap).map(|i| l.glyphs[i].left - l.glyphs[i - 1].right).collect();
    rooms.sort_by(f32::total_cmp);
    let usual = rooms.get(rooms.len().saturating_sub(1) / 2).copied().unwrap_or(0.0);
    for (i, g) in l.glyphs.iter().enumerate() {
        if let Some((a, b)) = dotted
            && (a..b).contains(&i)
        {
            // The dots may begin far from the text, after a bracket.
            if i == a && i > 0 && g.left - l.glyphs[i - 1].right > 5.0 * l.size {
                space.push('\t');
                stop(g.left, TabKind::Left, Leader::None);
            }
            continue;
        }
        let end = l.right();
        let last = wide.last().is_none_or(|w| i >= *w);
        if dotted.is_some_and(|(_, b)| b == i) {
            space.push('\t');
            // The number after the dots ends where the next piece of the line begins.
            let next = (i + 1..l.glyphs.len()).find(|n| wide.contains(n) || l.glyphs[*n].ch == BLANK);
            stop(next.map_or(end, |n| l.glyphs[n - 1].right), TabKind::Right, Leader::Dots);
        } else if mark == Some(i) {
            space.push('\t');
        } else if wide.contains(&i) {
            space.push('\t');
            if last && zone.edge - end < 6.0 && !l.glyphs[i..].iter().any(|g| g.ch == BLANK) {
                stop(end, TabKind::Right, Leader::None);
            } else {
                stop(g.left, TabKind::Left, Leader::None);
            }
        } else if g.gap && i > 0 {
            // Several spaces in a row: in a stretched line one space may be as wide.
            let one = 0.26 * l.size;
            let room = g.left - l.glyphs[i - 1].right;
            let many = zone.edge - end > 3.0 && room > 2.2 * one && room > 2.0 * usual;
            space.push_str(&" ".repeat(if many { (room / one).round().min(20.0) as usize } else { 1 }));
        }
        if g.ch == BLANK {
            space.push('\t');
            stop(g.right, TabKind::Left, Leader::Underscore);
            if i + 1 == l.glyphs.len() {
                out.push(Run { text: std::mem::take(&mut space), style: style(g, l, sheet) });
            }
            continue;
        }
        let style = style(g, l, sheet);
        let space = std::mem::take(&mut space);
        match out.last_mut() {
            Some(r) if r.style == style => {
                r.text.push_str(&space);
                r.text.push(g.ch);
            }
            Some(r) if !space.contains('\t') && !r.style.underline && r.style.back.is_none() => {
                r.text.push_str(&space);
                out.push(Run { text: g.ch.to_string(), style });
            }
            _ => out.push(Run { text: format!("{space}{}", g.ch), style }),
        }
    }
    // Dots up to the edge of a cell: the number stands in the next one.
    if let Some((_, b)) = dotted
        && b == l.glyphs.len()
        && let Some(r) = out.last_mut()
    {
        r.text.push('\t');
        stop(l.right(), TabKind::Right, Leader::Dots);
    }
    out
}

/// A small sign under the line hangs on a letter; a small word a little lower is just a small word.
fn hangs(g: &Glyph, l: &Line) -> bool {
    let at = l.glyphs.iter().position(|o| o.left >= g.left).unwrap_or(0);
    let start = l.glyphs[..=at].iter().rposition(|o| o.gap).unwrap_or(0);
    l.glyphs[start].size > g.size * 1.2
}

fn style(g: &Glyph, l: &Line, sheet: &Sheet) -> Style {
    let (x, small) = (g.left.midpoint(g.right), g.size < 0.8 * l.size);
    let mut raise = Raise::None;
    if small && l.base - g.base > 0.12 * l.size {
        raise = Raise::Super;
    } else if small && g.base - l.base > 0.05 * l.size && hangs(g, l) {
        raise = Raise::Sub;
    }
    let size = if raise == Raise::None { g.size } else { l.size };
    let line = |from: f32, to: f32| {
        let own = |r: &(Rect, Pen)| {
            r.0.left <= x && r.0.right >= x && r.0.top - g.base > from * g.size && r.0.top - g.base < to * g.size
        };
        g.ch != '_' && g.ch != BLANK && sheet.under.iter().any(own)
    };
    Style {
        size: (size * 2.0).round() / 2.0,
        bold: g.bold,
        italic: g.italic,
        underline: line(-0.03, 0.35),
        strike: line(-0.5, -0.1),
        raise,
        color: g.color,
        back: sheet.marks.iter().find(|(r, _)| r.has(x, g.base - 0.3 * g.size)).map(|m| m.1),
        spacing: g.track,
        stretch: if g.stretch > 0.0 { g.stretch } else { 1.0 },
        font: g.font,
    }
}

// --------------------------------------------------------------------- tables

/// Lines that make a table. A line without a pen is not drawn: it is the edge of a coloured cell or of a column.
#[derive(Clone, Default)]
struct Grid {
    xs: Vec<f32>,
    ys: Vec<f32>,
    lines: Walls,
    fills: Vec<(Rect, Color)>,
    stuff: Stuff,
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

type Loose = Vec<(Rect, Pen)>;
/// A line without a pen is not drawn.
type Walls = Vec<(Rect, Option<Pen>)>;

/// Grids made of connected lines, the lines left on their own and the coloured grounds of single words.
fn grids(page: &Page) -> (Vec<Grid>, Loose, Vec<(Rect, Color)>) {
    // A drawing of thousands of lines is not a table; without a limit parsing would take minutes.
    if page.lines.len() + page.fills.len() * 4 > 6000 {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let ls = lines(&page.glyphs);
    let squares = small_squares(page);
    let free = |i: &usize| !squares.iter().any(|(n, _)| (*n..n + 4).contains(i));
    let mut segments: Walls = (0..page.lines.len()).filter(free).map(|i| (page.lines[i], Some(pen(page, i)))).collect();
    let mut marks = Vec::new();
    let mut fills = Vec::new();
    let near = |a: &Rect, b: &Rect| {
        a.left <= b.right + TOUCH && b.left <= a.right + TOUCH && a.top <= b.bottom + TOUCH && b.top <= a.bottom + TOUCH
    };
    for (i, (r, c)) in page.fills.iter().enumerate() {
        let own: Vec<&Line> = ls
            .iter()
            .filter(|l| l.glyphs.iter().any(|g| r.has(g.left.midpoint(g.right), g.base - 0.3 * g.size)))
            .collect();
        let alone = !page.lines.iter().any(|l| near(l, r))
            && !page.fills.iter().enumerate().any(|(j, (o, _))| i != j && near(o, r) && (o.left - r.left).abs() < 1.0);
        // A ground as high as one line and as wide as its words is a mark over the text.
        if let [l] = own.as_slice()
            && alone
            && r.height() < 1.45 * l.size
            && r.left > l.left() - 2.0
            && r.right < l.right() + 2.0
        {
            marks.push((*r, *c));
            continue;
        }
        fills.push((*r, *c));
        let Rect { left, right, top, bottom } = *r;
        for edge in [
            Rect { left, right, top, bottom: top },
            Rect { left, right, top: bottom, bottom },
            Rect { left, right: left, top, bottom },
            Rect { left: right, right, top, bottom },
        ] {
            segments.push((edge, None));
        }
    }
    let mut group: Vec<usize> = (0..segments.len()).collect();
    for i in 0..segments.len() {
        for j in 0..i {
            if group[i] != group[j] && near(&segments[i].0, &segments[j].0) {
                let (a, b) = (group[i], group[j]);
                group.iter_mut().filter(|g| **g == a).for_each(|g| *g = b);
            }
        }
    }
    let mut names = group.clone();
    names.sort_unstable();
    names.dedup();
    let (mut tables, mut flat) = (Vec::new(), Vec::new());
    for n in names {
        let own: Walls = segments.iter().zip(&group).filter(|(_, g)| **g == n).map(|(l, _)| *l).collect();
        let vertical = own.iter().any(|(l, _)| l.bottom - l.top > 5.0);
        let xs = cluster(own.iter().flat_map(|(l, _)| [l.left, l.right]).collect());
        let ys = cluster(own.iter().flat_map(|(l, _)| [l.top, l.bottom]).collect());
        let drawn = own.iter().any(|(l, pen)| pen.is_some() && l.height() > 5.0);
        if vertical && drawn && xs.len() > 1 && ys.len() > 1 {
            tables.push(Grid { xs, ys, lines: own, ..Grid::default() });
        } else {
            flat.push(own);
        }
    }
    let mut loose = whole_lines(open_tables(flat, &ls, &mut tables));
    for (n, r) in &squares {
        let lines = page.lines[*n..n + 4].iter().map(|l| (*l, Some(pen(page, *n)))).collect();
        tables.push(Grid { xs: vec![r.left, r.right], ys: vec![r.top, r.bottom], lines, ..Grid::default() });
    }
    for t in &mut tables {
        t.fills = fills.iter().filter(|f| t.rect().holds(&f.0, 2.0)).copied().collect();
        t.split_columns(&ls);
    }
    loose.sort_by(|a, b| a.0.top.total_cmp(&b.0.top));
    tables.sort_by(|a, b| a.ys[0].total_cmp(&b.ys[0]));
    (tables, loose, marks)
}

/// Tables without lines down: rows separated by horizontal lines or by their colour, one under another.
fn open_tables(flat: Vec<Walls>, ls: &[Line], tables: &mut Vec<Grid>) -> Loose {
    let mut rows: Vec<(Rect, Walls)> =
        flat.into_iter().filter_map(|own| Some((own.iter().map(|l| l.0).reduce(|a, b| a.union(&b))?, own))).collect();
    rows.sort_by(|a, b| a.0.top.total_cmp(&b.0.top));
    let mut loose = Vec::new();
    while !rows.is_empty() {
        let first = rows[0].0;
        let mut own = vec![0];
        for (i, (r, _)) in rows.iter().enumerate().skip(1) {
            let above = rows[own[own.len() - 1]].0;
            let same = (r.left - first.left).abs() < TOUCH && (r.right - first.right).abs() < TOUCH;
            // By letters: a line may hold those of a neighbour on the other half of the sheet, a little higher or lower.
            let inside = |g: &Glyph| g.base > above.bottom && g.base < r.top && g.left < r.right && g.right > r.left;
            let near = |l: &&Line| l.base > above.bottom - 0.5 * l.size && l.base < r.top + 0.5 * l.size;
            let text = same && ls.iter().filter(near).any(|l| l.glyphs.iter().any(inside));
            if same && (text || r.top < above.bottom + TOUCH) && r.top - above.bottom < 150.0 {
                own.push(i);
            }
        }
        // A line far above or below the others and drawn in another way does not belong to them.
        let look = |n: usize| rows[n].1.iter().find_map(|l| l.1);
        let gap = |a: usize, b: usize| rows[b].0.top - rows[a].0.bottom;
        let mut gaps: Vec<f32> = own.windows(2).map(|w| gap(w[0], w[1])).collect();
        gaps.sort_by(f32::total_cmp);
        let far = gaps.get(gaps.len() / 2).map_or(f32::MAX, |g| 1.8 * g.max(8.0) + 6.0);
        if own.len() > 3 && gap(own[0], own[1]) > far && look(own[0]) != look(own[2]) {
            own.truncate(1);
        }
        let n = own.len();
        if n > 3 && gap(own[n - 2], own[n - 1]) > far && look(own[n - 1]) != look(own[n - 3]) {
            own.pop();
        }
        let mut taken: Vec<_> = Vec::new();
        for i in own.iter().rev() {
            taken.push(rows.remove(*i));
        }
        taken.reverse();
        let last = taken[taken.len() - 1].0;
        let colored = taken.iter().any(|t| t.1.iter().any(|l| l.1.is_none()));
        let mut grid = Grid::default();
        // Lines to write on in a form: the text around them goes over their ends, and a table keeps it inside.
        let form = !colored
            && [first.left, first.right].iter().any(|x| {
                ls.iter().filter(|l| l.base > first.top + 1.0 && l.base < last.bottom - 1.0).any(|l| {
                    l.glyphs.windows(2).any(|w| {
                        let crosses = w[0].left < x - 2.0 && w[1].right > x + 2.0;
                        crosses && w[1].left - w[0].right < 0.6 * l.size
                    })
                })
            });
        if !form && (colored || taken.len() > 2) && first.width() > 60.0 {
            // The head of the table may stand over the first line.
            let head = ls.iter().rev().find_map(|l| {
                let (own, others): (Vec<&Glyph>, Vec<&Glyph>) =
                    l.glyphs.iter().partition(|g| g.left >= first.left - 2.0 && g.right <= first.right + 2.0);
                let g = own.first()?;
                let near = g.base < first.top && first.top - g.base < 1.2 * l.size;
                // Text that goes on over the end of the line is not a head; that of the other half of a sheet is far.
                let over = own.iter().any(|g| others.iter().any(|o| (o.left - g.right).max(g.left - o.right) < l.size));
                // One line of a head of several: they stay together above the table.
                let more = ls.iter().flat_map(|l| &l.glyphs).any(|o| {
                    o.left >= first.left
                        && o.right <= first.right
                        && (0.8..1.25).contains(&((g.base - o.base) / l.size))
                });
                let more = near && more;
                (first.height() < 1.0 && near && !over && !more).then(|| l.top() + g.base - l.base)
            });
            let top = head.map_or(first.top, |t| t.min(first.top));
            let area = Rect { top: top - 0.5, bottom: last.bottom, ..first };
            grid.lines = taken.iter().flat_map(|t| t.1.iter().copied()).collect();
            grid.ys = cluster(grid.lines.iter().flat_map(|l| [l.0.top, l.0.bottom]).chain([top]).collect());
            grid.xs = cluster(grid.lines.iter().flat_map(|l| [l.0.left, l.0.right]).collect());
            if head.is_some() {
                grid.lines.push((Rect { top, bottom: top, ..first }, None));
            }
            if grid.xs.len() == 2 && grid.ys.len() > 2 {
                let gaps = inner_gaps(ls, &area);
                grid.xs.splice(1..1, gaps);
            }
            for x in &grid.xs {
                grid.lines.push((Rect { left: *x, right: *x, top, bottom: last.bottom }, None));
            }
        }
        if grid.xs.len() > 2 || colored && grid.xs.len() == 2 && grid.ys.len() > 1 {
            tables.push(grid);
        } else {
            loose.extend(taken.into_iter().flat_map(|t| t.1).filter_map(|(r, p)| Some((r, p?))));
        }
    }
    loose
}

/// Pieces of one line drawn one after another.
fn whole_lines(mut lines: Loose) -> Loose {
    lines.sort_by(|a, b| {
        (a.0.top.round(), a.0.left).partial_cmp(&(b.0.top.round(), b.0.left)).unwrap_or(Ordering::Equal)
    });
    let mut out: Loose = Vec::new();
    for (r, pen) in lines {
        match out.last_mut() {
            Some((l, p))
                if r.top == r.bottom
                    && l.top == l.bottom
                    && (r.top - l.top).abs() < 0.6
                    && r.left < l.right + 1.5
                    && r.left >= l.left
                    && p.color == pen.color =>
            {
                l.right = l.right.max(r.right);
            }
            _ => out.push((r, pen)),
        }
    }
    out
}

/// Small squares standing alone: four lines written one after another.
fn small_squares(page: &Page) -> Vec<(usize, Rect)> {
    let square = |(i, w): (usize, &[Rect])| {
        let r = w.iter().copied().reduce(|a, b| a.union(&b))?;
        let edge = |l: &Rect| {
            let near = |a: f32, b: f32| (a - b).abs() < 0.8;
            near(l.top, r.top) && near(l.bottom, r.top)
                || near(l.top, r.bottom) && near(l.bottom, r.bottom)
                || near(l.left, r.left) && near(l.right, r.left)
                || near(l.left, r.right) && near(l.right, r.right)
        };
        let flat = w.iter().filter(|l| l.top == l.bottom).count();
        let small = (5.0..18.0).contains(&r.height()) && (r.width() - r.height()).abs() < 2.5;
        (small && flat == 2 && w.iter().all(edge)).then_some((i, r))
    };
    let all: Vec<(usize, Rect)> = page.lines.windows(4).enumerate().filter_map(square).collect();
    // Squares side by side are places for digits.
    let alone = |a: &(usize, Rect)| {
        !all.iter().any(|b| {
            let apart = (b.1.left - a.1.right).max(a.1.left - b.1.right);
            a.0.abs_diff(b.0) > 3 && (a.1.top - b.1.top).abs() < 2.0 && apart < 2.0
        })
    };
    all.iter().filter(|a| alone(a)).copied().collect()
}

/// Where the columns inside an area begin, judged by its text.
fn inner_gaps(ls: &[Line], area: &Rect) -> Vec<f32> {
    // The other half of a spread stands on the same lines but not in this table.
    let within = |g: &&Glyph| area.has(g.left.midpoint(g.right), g.base - 1.0);
    let own: Vec<Vec<&Glyph>> = ls.iter().map(|l| l.glyphs.iter().filter(within).collect()).collect();
    let size = own.iter().flatten().map(|g| g.size).fold(0.0, f32::max);
    let spans = own.iter().flatten().map(|g| (g.left, g.right)).collect();
    let gaps = strips(spans, (0.9 * size).max(8.0));
    let both = |l: &&Vec<&Glyph>| {
        gaps.iter().any(|g| l.iter().any(|x| x.right <= g.0 + 0.1) && l.iter().any(|x| x.left >= g.1 - 0.1))
    };
    if own.iter().filter(both).count() < 2 {
        return Vec::new();
    }
    gaps.iter().map(|g| (g.1 - 5.4).max(g.0.midpoint(g.1))).collect()
}

impl Grid {
    fn rect(&self) -> Rect {
        let last = |v: &[f32]| v.last().copied().unwrap_or(0.0);
        Rect { left: self.xs[0], right: last(&self.xs), top: self.ys[0], bottom: last(&self.ys) }
    }

    /// Has lines down between its cells or at its sides.
    fn is_drawn(&self) -> bool {
        self.lines.iter().any(|(l, pen)| pen.is_some() && l.height() > 5.0)
    }

    fn holds(&self, g: &Glyph) -> bool {
        let (x, y) = (g.left.midpoint(g.right), g.base - g.size * 0.3);
        let r = self.rect();
        x >= r.left - 1.0 && x <= r.right + 1.0 && y >= r.top && y <= r.bottom
    }

    /// Coloured rows without lines between the columns: the text shows where they are.
    fn split_columns(&mut self, ls: &[Line]) {
        if self.xs.len() != 2 || self.ys.len() < 4 {
            return;
        }
        let r = self.rect();
        let gaps = inner_gaps(ls, &r);
        self.lines.extend(gaps.iter().map(|x| (Rect { left: *x, right: *x, ..r }, None)));
        self.xs.splice(1..1, gaps);
    }

    /// The line between neighbouring cells: nothing, one that is not drawn, one that is.
    fn wall(&self, vertical: bool, at: f32, from: f32, to: f32) -> Option<Option<Pen>> {
        let middle = from.midpoint(to);
        let mut found = None;
        for (l, pen) in &self.lines {
            let here = if vertical {
                l.bottom - l.top > 1.0 && (l.left - at).abs() <= TOUCH && l.top <= middle && l.bottom >= middle
            } else {
                l.right - l.left > 1.0 && (l.top - at).abs() <= TOUCH && l.left <= middle && l.right >= middle
            };
            if here && !matches!(found, Some(Some(_))) {
                found = Some(*pen);
            }
        }
        found
    }

    /// Borders that are not drawn never cut a word or a phrase: there the cells are one.
    fn mend(&mut self) {
        let ls = lines(&self.stuff.glyphs);
        let torn = |x: f32, top: f32, bottom: f32| {
            ls.iter().filter(|l| l.base - 0.3 * l.size > top && l.base - 0.3 * l.size < bottom).any(|l| {
                l.glyphs.windows(2).any(|w| {
                    let (a, b) = (w[0].left.midpoint(w[0].right), w[1].left.midpoint(w[1].right));
                    a < x && b >= x && w[1].left - w[0].right < 0.6 * l.size
                })
            })
        };
        let mut out = Vec::new();
        for (l, pen) in std::mem::take(&mut self.lines) {
            if pen.is_some() || l.height() < 1.0 || !torn(l.left, l.top, l.bottom) {
                out.push((l, pen));
                continue;
            }
            for y in self.ys.windows(2).filter(|y| l.top <= y[0] + TOUCH && l.bottom >= y[1] - TOUCH) {
                if !torn(l.left, y[0], y[1]) {
                    out.push((Rect { top: y[0], bottom: y[1], ..l }, None));
                }
            }
        }
        self.lines = out;
    }

    fn block(&self, zone: &Zone, sheet: &mut Sheet) -> Block {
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
                    && self.wall(true, self.xs[c + w], self.ys[r], self.ys[r + 1]).is_none()
                {
                    w += 1;
                }
                // A cell is a rectangle: where the line at its right side ends, another cell begins.
                let side = |y: usize| {
                    let at = |x: usize| self.wall(true, self.xs[x], self.ys[y], self.ys[y + 1]).is_some();
                    (c == 0 || at(c), c + w == cols || at(c + w))
                };
                while r + h < rows
                    && side(r + h) == side(r)
                    && (c..c + w).all(|x| {
                        owner[(r + h) * cols + x].is_none()
                            && self.wall(false, self.ys[r + h], self.xs[x], self.xs[x + 1]).is_none()
                    })
                    && (c + 1..c + w).all(|x| self.wall(true, self.xs[x], self.ys[r + h], self.ys[r + h + 1]).is_none())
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
        // Each thing goes into exactly one cell: by the last border to the left of it and above it.
        let home = |x: f32, y: f32| {
            let c = self.xs[1..cols].iter().filter(|v| **v <= x).count();
            let r = self.ys[1..rows].iter().filter(|v| **v <= y).count();
            let (r, c) = owner[r * cols + c].unwrap_or((r, c));
            r * cols + c
        };
        let middle = |r: &Rect| home(r.left.midpoint(r.right), r.top.midpoint(r.bottom));
        let mut content: Vec<Stuff> = vec![Stuff::default(); cols * rows];
        for g in &self.stuff.glyphs {
            content[home(g.left.midpoint(g.right), g.base - g.size * 0.3)].glyphs.push(g.clone());
        }
        for g in &self.stuff.grids {
            content[middle(&g.rect())].grids.push(g.clone());
        }
        for a in &self.stuff.art {
            content[middle(&a.rect)].art.push(a.clone());
        }
        for r in &self.stuff.rules {
            content[middle(&r.0)].rules.push(*r);
        }
        // Room between the border and the text, one for the whole table.
        let mut pad = [5.4f32; 2];
        for r in 0..rows {
            for c in 0..cols {
                if let Some(e) = extent(&content[r * cols + c]) {
                    let w = size[r * cols + c].0;
                    pad = [pad[0].min(e.left - self.xs[c]), pad[1].min(self.xs[c + w] - e.right)];
                }
            }
        }
        let pad = pad.map(|p| p.clamp(0.0, 5.4));
        let pad = [pad[0], (pad[1] - 0.6).max(0.0)];
        let mut out = Vec::new();
        for r in 0..rows {
            let mut row = Vec::new();
            let mut c = 0;
            while c < cols {
                let (top, left) = owner[r * cols + c].unwrap_or((r, c));
                let (w, h) = size[top * cols + left];
                let edge = |vertical: bool, at: f32, from: f32, to: f32| {
                    let pen = self.wall(vertical, at, from, to)??;
                    Some(Edge { width: pen.width, color: pen.color, double: false })
                };
                let (x0, x1) = (self.xs[c], self.xs[c + w]);
                let (y0, y1) = (self.ys[r], self.ys[r + 1]);
                let borders = [
                    if top == r { edge(false, y0, x0, self.xs[c + 1]) } else { None },
                    edge(true, x1, y0, y1),
                    if r + 1 == top + h { edge(false, y1, x0, self.xs[c + 1]) } else { None },
                    edge(true, x0, y0, y1),
                ];
                let (mx, my) = (x0.midpoint(x1), y0.midpoint(y1));
                let shade = self.fills.iter().rfind(|f| f.0.has(mx, my)).map(|f| f.1);
                let area = Rect { left: x0, right: x1, top: self.ys[top], bottom: self.ys[top + h] };
                let mut cell = Cell { span: w, merge: (h > 1).then_some(top == r), borders, shade, ..Cell::default() };
                if top == r {
                    fill_cell(&mut cell, std::mem::take(&mut content[r * cols + c]), &area, pad, sheet);
                }
                row.push(cell);
                c += w;
            }
            out.push(row);
        }
        let widths = self.xs.windows(2).map(|w| w[1] - w[0]).collect();
        let heights = self.ys.windows(2).map(|w| w[1] - w[0]).collect();
        Block::Table(Table {
            widths,
            rows: out,
            heights,
            left: self.xs[0] - zone.left,
            pad,
            at: Some([self.xs[0], self.ys[0]]),
            ..Table::default()
        })
    }
}

fn fill_cell(cell: &mut Cell, stuff: Stuff, area: &Rect, pad: [f32; 2], sheet: &mut Sheet) {
    let inside = |a: &Aside| area.has(a.rect.left.midpoint(a.rect.right), a.rect.top.midpoint(a.rect.bottom));
    if stuff.glyphs.is_empty() && sheet.aside.iter().any(inside) {
        let mut own: Vec<Aside> = sheet.aside.iter().filter(|a| inside(a)).cloned().collect();
        sheet.aside.retain(|a| !inside(a));
        let up = own[0].up;
        own.sort_by(|a, b| if up { a.rect.left.total_cmp(&b.rect.left) } else { b.rect.left.total_cmp(&a.rect.left) });
        cell.turn = if up { Turn::Up } else { Turn::Down };
        cell.stand = Stand::Middle;
        let para = |a: Aside| {
            let stretch = if a.stretch > 0.0 { a.stretch } else { 1.0 };
            let style = Style { size: (a.size * 2.0).round() / 2.0, font: "Arial", stretch, ..Style::default() };
            Block::Para(Para { runs: vec![Run { text: a.text, style }], align: Align::Center, ..Para::default() })
        };
        cell.blocks = own.into_iter().map(para).collect();
        return;
    }
    let Some(own) = extent(&stuff) else { return };
    let (above, below) = (own.top - area.top, area.bottom - own.bottom);
    // Text in the middle of a high row stays in the middle when its neighbour grows.
    let y = if above > 3.0 && (above - below).abs() < 3.0 {
        cell.stand = Stand::Middle;
        own.top
    } else if above > 8.0 && below < 3.0 {
        cell.stand = Stand::Bottom;
        own.top
    } else {
        // Word starts under the border.
        area.top + cell.borders[0].map_or(0.0, |b| b.width)
    };
    let right = area.right - pad[1];
    let mut zone = Zone { left: area.left + pad[0], right, edge: right, y, narrow: false };
    cell.blocks = region(stuff, &mut zone, sheet);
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
                ..Glyph::default()
            });
        }
    }

    fn sheet() -> Page {
        Page { width: 595.0, height: 842.0, ..Page::default() }
    }

    fn texts(pages: &[Page]) -> Vec<String> {
        let pkg = Package::read(&document(pages).write().unwrap()).unwrap();
        crate::word_rules::check(&pkg);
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
        assert!(t[1].starts_with("Подпись") && t[1].ends_with('\t'), "{t:?}");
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

    /// Everything the package holds as text: the body, headers and footers.
    fn part(pages: &[Page], name: &str) -> String {
        document(pages).part_str(name).unwrap_or_default().to_string()
    }

    fn flat(y: f32, left: f32, right: f32) -> Rect {
        Rect { left, right, top: y, bottom: y }
    }

    #[test]
    fn headers_go_to_the_header_and_numbers_count() {
        let page = |n: usize| {
            let mut p = sheet();
            put(&mut p, 50.0, 40.0, "Договор 17");
            put(&mut p, 400.0, 40.0, &format!("Страница {n} из 3"));
            put(&mut p, 50.0, 200.0, ["Первая часть.", "Вторая часть.", "Третья часть."][n - 1]);
            p
        };
        let pages: Vec<Page> = (1..4).map(page).collect();
        assert!(!part(&pages, "word/document.xml").contains("Договор 17"));
        let header = part(&pages, "word/header1.xml");
        assert!(header.contains("Договор 17") && header.contains(" PAGE ") && header.contains(" NUMPAGES "));
    }

    #[test]
    fn a_header_of_a_few_pages_is_not_lost() {
        // The first two pages have no header: the others need a section of their own.
        let page = |n: usize| {
            let mut p = sheet();
            if n > 2 {
                put(&mut p, 50.0, 40.0, "Инструкция");
            }
            put(&mut p, 50.0, 200.0, &format!("Часть {} конец.", ["а", "б", "в", "г", "д", "е"][n - 1]));
            p
        };
        let pages: Vec<Page> = (1..7).map(page).collect();
        let pkg = document(&pages);
        let names: Vec<String> = (1..12).map(|n| format!("word/header{n}.xml")).collect();
        let headers: Vec<&str> = names.iter().filter_map(|n| pkg.part_str(n).ok()).collect();
        assert_eq!(headers.iter().filter(|h| h.contains("Инструкция")).count(), 1);
        assert_eq!(pkg.part_str("word/document.xml").unwrap().matches("<w:sectPr>").count(), 2);
    }

    #[test]
    fn lines_to_write_on_are_not_a_table() {
        let mut p = sheet();
        for i in 0..4 {
            let y = 100.0 + i as f32 * 30.0;
            p.lines.push(flat(y + 1.0, 100.0, 300.0));
            put(&mut p, 160.0, y, "Иванов Иван");
            // This text crosses the left end of the lines.
            put(&mut p, 50.0, y + 15.0, "прибыл на работу в июле");
        }
        let xml = part(&[p], "word/document.xml");
        assert!(!xml.contains("<w:tbl>") && xml.contains("прибыл на работу в июле"));
    }

    #[test]
    fn rows_under_rules_without_lines_down_are_a_table() {
        let mut p = sheet();
        for (i, (a, b)) in [("Предмет", "Отметка"), ("Анатомия", "девять"), ("Химия", "восемь")].iter().enumerate()
        {
            let y = 100.0 + i as f32 * 20.0;
            put(&mut p, 55.0, y, a);
            put(&mut p, 250.0, y, b);
            // The other half of the spread is on the same lines.
            put(&mut p, 420.0, y, "другое");
            p.lines.push(flat(y + 5.0, 50.0, 350.0));
        }
        let pages = [p];
        assert!(part(&pages, "word/document.xml").matches("<w:tbl>").count() > 0);
        let all = texts(&pages);
        let at = |t: &str| all.iter().position(|x| x == t).unwrap_or_else(|| panic!("{t} in {all:?}"));
        assert!(at("Анатомия") + 1 == at("девять") && at("Химия") + 1 == at("восемь"));
    }

    #[test]
    fn two_pages_on_one_sheet_do_not_mix() {
        let mut p = Page { width: 842.0, height: 595.0, ..Page::default() };
        for i in 0..8 {
            let y = 60.0 + i as f32 * 14.0;
            put(&mut p, 40.0, y, &format!("Левая страница разворота, полная строка номер {i} до самого сгиба листа х"));
            put(&mut p, 412.0, y, &format!("Правая страница разворота, полная строка номер {i} до края листа"));
        }
        let all = texts(&[p]).join(" ");
        assert!(all.rfind("Левая") < all.find("Правая"), "{all}");
    }

    #[test]
    fn a_word_keeps_its_own_hyphen_at_the_end_of_a_line() {
        let words = Words(["scholarship", "granting", "agreement"].iter().map(|w| w.to_string()).collect());
        assert!(words.keep_hyphen("scholarship", "granting"));
        assert!(words.keep_hyphen("какой", "либо"));
        assert!(!words.keep_hyphen("agree", "ment"));
        assert!(!words.keep_hyphen("дого", "вор"));
    }

    #[test]
    fn a_small_square_is_a_box_to_tick() {
        let mut p = sheet();
        put(&mut p, 70.0, 100.0, "согласен");
        let (a, b, c, d) = (50.0, 60.0, 91.0, 101.0);
        p.lines.extend([flat(c, a, b), flat(d, a, b)]);
        p.lines.push(Rect { left: a, right: a, top: c, bottom: d });
        p.lines.push(Rect { left: b, right: b, top: c, bottom: d });
        assert_eq!(texts(&[p]), ["☐ согласен"]);
    }

    #[test]
    fn dots_before_a_number_become_a_tab() {
        let mut p = sheet();
        put(&mut p, 50.0, 100.0, "Введение . . . . . . . . . . . . . 5");
        put(&mut p, 50.0, 115.0, "Глава вторая . . . . . . . . . . 12");
        assert_eq!(texts(&[p]), ["Введение\t5", "Глава вторая\t12"]);
    }

    #[test]
    fn read_pictures_stand_where_the_picture_was() {
        let mut p = sheet();
        put(&mut p, 50.0, 60.0, "До картинки.");
        put(&mut p, 50.0, 400.0, "После картинки.");
        let rect = Rect { left: 60.0, right: 400.0, top: 100.0, bottom: 300.0 };
        let line = Run { text: "Прочитано".into(), style: Style::default() };
        let text = vec![Block::Para(Para { runs: vec![line], ..Para::default() })];
        let bytes = blocks::png(1, 1, &[0, 0, 0, 255]).unwrap();
        p.art.push(Art { rect, bytes, format: Format::Png, text, sure: Some(0.95) });
        assert_eq!(texts(&[p]), ["До картинки.", "Прочитано", "После картинки."]);
    }

    #[test]
    fn a_narrow_block_is_not_centred_line_by_line() {
        let mut p = sheet();
        put(&mut p, 50.0, 60.0, &"слово ".repeat(17));
        for i in 0..4 {
            // As far from the left edge as from the right one.
            put(
                &mut p,
                100.0,
                100.0 + i as f32 * 12.0,
                "короткая строка в узком поле, которая стоит посередине листа вместе со всем полем",
            );
        }
        assert_eq!(texts(&[p]).len(), 2);
    }

    #[test]
    fn text_up_the_edge_of_the_sheet_stands_there() {
        let mut p = sheet();
        put(&mut p, 50.0, 60.0, "Первый абзац.");
        put(&mut p, 50.0, 200.0, "Второй абзац.");
        let rect = Rect { left: 10.0, right: 22.0, top: 300.0, bottom: 500.0 };
        p.aside.push(Aside { text: "Архив 12".into(), rect, size: 12.0, up: true, stretch: 0.0 });
        let xml = part(&[p], "word/document.xml");
        assert!(xml.contains("w:tblpX=\"200\" w:tblpY=\"6000\"") && xml.contains("btLr") && xml.contains("Архив 12"));
    }

    #[test]
    fn a_high_footnote_mark_stays_with_its_word() {
        let mut p = sheet();
        put(&mut p, 50.0, 95.6, "2");
        p.glyphs[0].size = 6.0;
        let end = p.glyphs[0].right;
        put(&mut p, end, 100.0, "Примечание к договору");
        assert_eq!(texts(&[p]).len(), 1);
    }

    #[test]
    fn a_line_of_the_other_half_does_not_hide_a_row() {
        // The left half of the sheet has its lines a little lower than the table on the right half.
        let mut p = Page { width: 842.0, height: 595.0, ..Page::default() };
        for i in 0..8 {
            let y = 60.0 + i as f32 * 14.0;
            put(
                &mut p,
                40.0,
                y + 3.0,
                &format!("Левая страница разворота, полная строка номер {i} до самого сгиба листа х"),
            );
            put(&mut p, 442.0, y, &format!("Предмет {i}"));
            put(&mut p, 640.0, y, "девять");
            p.lines.push(flat(y + 2.0, 430.0, 780.0));
        }
        let all = texts(&[p]);
        let at = |t: &str| all.iter().position(|x| x == t).unwrap_or_else(|| panic!("{t} in {all:?}"));
        (0..8).for_each(|i| assert_eq!(all[at(&format!("Предмет {i}")) + 1], "девять"));
        assert!(all.iter().all(|t| !t.contains('\t')), "{all:?}");
    }

    /// A page with these lines; `inset` is the text read from a picture lower on it, and how sure the reading is.
    fn read_page(lines: &[&str], inset: Option<(&[&str], Option<f32>)>) -> Page {
        let mut p = sheet();
        for (i, l) in lines.iter().enumerate() {
            put(&mut p, 50.0, 60.0 + i as f32 * 40.0, l);
        }
        if let Some((lines, sure)) = inset {
            let para = |t: &&str| {
                let runs = vec![Run { text: t.to_string(), style: Style::default() }];
                Block::Para(Para { runs, ..Para::default() })
            };
            let rect = Rect { left: 60.0, right: 400.0, top: 300.0, bottom: 500.0 };
            let bytes = blocks::png(1, 1, &[0, 0, 0, 255]).unwrap();
            p.art.push(Art { rect, bytes, format: Format::Png, text: lines.iter().map(para).collect(), sure });
        }
        p
    }

    /// The texts a person is asked to read, one list for every range.
    fn asked(pages: &[Page], poor: &[usize]) -> Vec<Vec<String>> {
        let (pkg, origins) = traced(pages);
        let texts: Vec<String> = pkg.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
        assert_eq!(origins.len(), texts.len());
        let filled: Vec<bool> = texts.iter().map(|t| !t.trim().is_empty()).collect();
        let own = |r: Range<usize>| r.filter(|i| filled[*i]).map(|i| texts[i].clone()).collect();
        doubtful(&origins, &filled, poor).into_iter().map(own).collect()
    }

    #[test]
    fn a_picture_with_text_does_not_shift_what_is_asked() {
        // The picture holds far more letters than the page that was read poorly.
        let long = "Длинная строка на картинке первой страницы. ".repeat(20);
        let one = read_page(&["Договор."], Some((&[&long, &long, &long], Some(0.97))));
        let two = read_page(&["Город Минск.", "Зуев Игорь."], None);
        let three = read_page(&["Конец."], None);
        assert_eq!(asked(&[one, two, three], &[1]), [["Город Минск.", "Зуев Игорь."]]);
    }

    #[test]
    fn a_poor_picture_in_an_ordinary_page_is_asked() {
        for (sure, wanted) in [(Some(0.85), 1), (None, 1), (Some(0.95), 0)] {
            let one = read_page(&["Договор."], Some((&["Паспорт МР 1234567", "Выдан давно"], sure)));
            let asked = asked(&[one, read_page(&["Конец."], None)], &[]);
            assert_eq!(asked.len(), wanted, "{sure:?}");
            assert!(asked.iter().all(|t| *t == ["Паспорт МР 1234567", "Выдан давно"]), "{asked:?}");
        }
    }

    #[test]
    fn a_paragraph_over_two_pages_belongs_to_both() {
        let full = |t: &str| {
            let mut p = sheet();
            put(&mut p, 50.0, 60.0, t);
            put(&mut p, 50.0, 72.0, t);
            p
        };
        let one = full(
            "покупатель обязуется уплатить всю сумму настоящего договора в срок и все налоги по нему к концу срока",
        );
        let two = read_page(&["вместе с пеней.", "Другое."], None);
        let pages = [one, two];
        let (pkg, origins) = traced(&pages);
        assert_eq!(pkg.paragraphs().unwrap().iter().filter(|p| !p.text.is_empty()).count(), 2);
        assert_eq!(origins[0].pages, Some((0, 1)));
        assert_eq!((begins(&origins, 0), asked(&pages, &[0]).len(), asked(&pages, &[1])[0].len()), (0, 1, 2));
        assert_eq!(pkg.paragraphs().unwrap()[begins(&origins, 1)].text, "Другое.");
    }

    #[test]
    fn a_page_without_text_is_asked_by_its_neighbours() {
        let page = |t: &str| read_page(&[t], None);
        assert_eq!(asked(&[page("Начало."), sheet(), page("Конец.")], &[1]), [["Начало.", "Конец."]]);
        assert_eq!(doubtful(&[], &[true; 3], &[1]), std::iter::once(0..3).collect::<Vec<_>>());
    }

    #[test]
    fn a_page_saved_by_an_older_version_opens() {
        let page = read_page(&["Договор."], Some((&["Паспорт"], Some(0.95))));
        let mut saved = serde_json::to_value(&page).unwrap();
        saved["art"][0].as_object_mut().unwrap().remove("sure").unwrap();
        let old: Page = serde_json::from_value(saved).unwrap();
        assert_eq!(asked(&[old], &[]), [["Паспорт"]], "nobody knows how well it was read");
    }

    #[test]
    fn a_doubt_is_saved_with_its_paragraph() {
        let scan = || {
            let para = |text: &str, doubt| {
                let runs = vec![Run { text: text.into(), style: Style::default() }];
                Block::Para(Para { runs, origin: Origin { doubt, ..Origin::default() }, ..Para::default() })
            };
            let blocks = vec![para("Договор.", false), para("Паспорт МР 1234567", true), para("Подписи", false)];
            Page { blocks: Some((blocks, [50.0; 4])), quality: Quality::Seen, ..sheet() }
        };
        let again = |saved: serde_json::Value| -> Page { serde_json::from_value(saved).unwrap() };
        let mut saved = serde_json::to_value(scan()).unwrap();
        assert_eq!(asked(&[scan(), scan()], &[]).len(), 2);
        assert_eq!(asked(&[again(saved.clone())], &[]), [["Паспорт МР 1234567"]]);
        let whole = ["Договор.", "Паспорт МР 1234567", "Подписи"];
        assert_eq!(asked(&[scan()], &[0]), [whole], "a page read poorly is asked whole and once");
        // 0.4.0 saved no doubt with a paragraph: it called the whole page poor.
        for block in saved["blocks"][0].as_array_mut().unwrap() {
            block["Para"].as_object_mut().unwrap().remove("origin").unwrap();
        }
        assert_eq!(asked(&[again(saved.clone())], &[0]), [whole]);
        assert!(asked(&[again(saved)], &[]).is_empty());
    }
}
