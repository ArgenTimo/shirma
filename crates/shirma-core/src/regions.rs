//! Hard pages: which pages need more than text and tables, and which part of them goes to which builder.
//! The plan is in docs/16-hard-pages.md.
//!
//! Only what a flow of text cannot show is taken out of the page: drawings with words, stamps, turned blocks. All the
//! rest is one flow, laid out by the usual code as if the drawings were not there.

use crate::blocks::{Block, Picture, Place};
use crate::curve;
use crate::layout::{self, Lattice, Row, Words};
use crate::pdf::{self, Aside, Glyph, Page, Rect};
use crate::{boxes, check, measure, pieces, scene, turned};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The text of the page with its tables. Every plan has exactly one, the last.
    Flow,
    /// A table that has to stand at its place, for example along the frame of a drawing.
    Table,
    /// Text turned by 90, 180 or 270 degrees clockwise.
    Turned(u16),
    /// One letter to a box.
    Comb,
    /// A drawing, a chart, a stamp.
    Scene,
}

/// A part of the page. The numbers point into the lists of `Page`; every letter belongs to exactly one region.
#[derive(Debug, Clone)]
pub(crate) struct Region {
    pub kind: Kind,
    pub rect: Rect,
    /// Upright letters. One that is in `Page::loose` too is only counted there.
    pub glyphs: Vec<usize>,
    pub loose: Vec<usize>,
    pub art: Vec<usize>,
    pub lines: Vec<usize>,
    pub fills: Vec<usize>,
}

impl Region {
    pub(crate) fn new(kind: Kind, rect: Rect) -> Self {
        let none = Vec::new;
        Self { kind, rect, glyphs: none(), loose: none(), art: none(), lines: none(), fills: none() }
    }
}

/// What a builder gets. It answers with blocks at places of the sheet, or with `None`: then the next simpler way is
/// taken.
pub(crate) struct Job<'a> {
    pub page: &'a Page,
    pub region: &'a Region,
    pub words: &'a Rc<Words>,
}

/// A page goes the new way only when so many letters are lost or torn on the old one. Stamps and signatures of an
/// ordinary paper stay below.
const LEAST_LETTERS: usize = 60;

/// The step of the map of ink, in points.
const STEP: f32 = 3.0;
/// Strokes this many steps apart belong to one drawing.
const REACH: usize = 2;

/// The regions of a hard page. `None`: nothing on it needs more than text and tables, it is laid out as always.
pub(crate) fn plan(page: &Page) -> Option<Vec<Region>> {
    if !pdf::is_hard(page.loose.iter().map(|l| l.angle)) {
        return None;
    }
    let regions = Plan::new(page).regions();
    (gain(&regions) >= LEAST_LETTERS && is_whole(page, &regions)).then_some(regions)
}

/// The margins of a hard page: only the empty paragraph that holds its frames stands between them.
const MARGIN: f32 = 36.0;
/// The margin under a table that stands at the bottom of the sheet.
const SMALL: f32 = 5.0;

/// `Page::loose` also has upright neighbours of turned letters.
fn is_turned(angle: f32) -> bool {
    angle.abs() > pdf::UPRIGHT
}

/// Every letter of the page is in exactly one region. If not, the page is safer on the old way.
fn is_whole(page: &Page, regions: &[Region]) -> bool {
    let once = |count: usize, of: fn(&Region) -> &Vec<usize>, free: &dyn Fn(usize) -> bool| {
        let mut seen = vec![0; count];
        regions.iter().flat_map(of).for_each(|i| seen[*i] += 1);
        seen.iter().enumerate().all(|(i, n)| *n == 1 || *n == 0 && free(i))
    };
    let taken: HashSet<u32> = regions.iter().flat_map(|r| &r.loose).map(|i| page.loose[*i].order).collect();
    let upright: HashSet<u32> = page.glyphs.iter().map(|g| g.order).collect();
    // The same letter may be in both lists.
    once(page.glyphs.len(), |r| &r.glyphs, &|i| page.glyphs[i].order > 0 && taken.contains(&page.glyphs[i].order))
        && once(page.loose.len(), |r| &r.loose, &|i| {
            !is_turned(page.loose[i].angle) && upright.contains(&page.loose[i].order)
        })
}

/// Letters that the flow would lose or tear.
fn gain(regions: &[Region]) -> usize {
    let of = |r: &Region| match r.kind {
        Kind::Flow | Kind::Table | Kind::Comb => 0,
        Kind::Turned(_) => r.loose.len(),
        Kind::Scene => r.loose.len() + r.glyphs.len(),
    };
    regions.iter().map(of).sum()
}

/// The blocks of a hard page and its margins (left, right, top, bottom).
///
/// Everything stands at its place on the sheet, so nothing can run over to another page, however wide the font is.
pub(crate) fn page(page: &Page, plan: &[Region], words: &Rc<Words>) -> Option<(Vec<Block>, [f32; 4])> {
    let page = &measure::measured(page);
    let mut out = Vec::new();
    let tables: Vec<Rect> = layout::lattices(page)
        .iter()
        // A larger one is the frame of a drawing.
        .filter(|l| l.cells.len() > 1 && area(&l.rect) < 0.75 * page.width * page.height)
        .map(|l| l.rect)
        .collect();
    // LibreOffice puts a later thing over an earlier one, tables included, so what lies over a table comes after it.
    let paper = |r: &&Region| r.fills.iter().any(|i| area(&page.fills[*i].0) > 0.5 * page.width * page.height);
    let text = |r: &&Region| !paper(r) && r.kind != Kind::Scene;
    let rest = |r: &&Region| !paper(r) && r.kind == Kind::Scene;
    let order = plan.iter().filter(paper).chain(plan.iter().filter(text)).chain(plan.iter().filter(rest));
    for region in order {
        let job = Job { page, region, words };
        let own = match region.kind {
            Kind::Scene => None,
            Kind::Flow => Some(pieces::flow(&job)),
            Kind::Table => pieces::table(&cut(page, region), region.rect, words),
            Kind::Turned(_) => turned::build(&job),
            Kind::Comb => boxes::build(&job),
        };
        let good = own.filter(|b| check::check(&job, b).is_ok());
        let mut own = scene::as_one(good.or_else(|| scene::build(&job))?);
        if region.kind == Kind::Scene {
            // Over the cells of a table: their grounds would hide what lies behind the text.
            for b in &mut own {
                if let Block::Picture(Picture { place: Place::OnPage { left, top, behind }, width, height, .. }) = b {
                    let r = Rect { left: *left, right: *left + *width, top: *top, bottom: *top + *height };
                    *behind &= area(&r) > 0.5 * page.width * page.height || !tables.iter().any(|t| meet(t, &r));
                }
            }
        }
        out.extend(own);
    }
    // If a letter was lost on the way, the old way is safer.
    check::whole(page, plan, &out).ok()?;
    if !check::is_anchored(&out) {
        return None;
    }
    // LibreOffice moves the rows of a table that reach into the margin to a sheet of their own, wherever the table is
    // anchored. Everywhere else the usual margin stays, because Word warns of a small one before printing.
    let own = plan.iter().filter(|r| r.kind == Kind::Table).map(|r| r.rect);
    let lowest = tables.iter().copied().chain(own).map(|t| t.bottom).fold(0.0, f32::max);
    let bottom = if lowest > page.height - MARGIN - 6.0 { SMALL } else { MARGIN };
    Some((out, [MARGIN, MARGIN, MARGIN, bottom]))
}

/// A line under or through a word that begins at the border of its cell passes for a border itself: it is made
/// shorter there.
fn apart(l: &Rect, glyphs: &[Glyph], lines: &[Rect]) -> Rect {
    const ROOM: f32 = 3.2;
    if l.width() < l.height() {
        return *l;
    }
    let level = |g: &&Glyph| l.top - g.base > -0.5 * g.size && l.top - g.base < 0.35 * g.size;
    let own = glyphs.iter().filter(level).map(|g| (g.right.min(l.right) - g.left.max(l.left)).max(0.0));
    if own.sum::<f32>() < 0.7 * l.width() {
        return *l;
    }
    let mut out = *l;
    for v in lines.iter().filter(|v| v.height() > v.width() && v.top < l.top && v.bottom > l.top) {
        // Only at one end: a line from border to border is a border.
        if (l.left - v.left).abs() < ROOM && l.left > v.left + 0.3 {
            out.left = out.left.max(v.left + ROOM);
        }
        if (v.left - l.right).abs() < ROOM && l.right < v.left - 0.3 {
            out.right = out.right.min(v.left - ROOM);
        }
    }
    if out.right > out.left { out } else { *l }
}

/// Letters of a handwriting stand closer than those of the font Word will have: narrower letters are read more easily
/// than letters that lie over each other.
pub(crate) fn unsqueezed(mut glyphs: Vec<Glyph>) -> Vec<Glyph> {
    let same = |a: &Glyph, b: &Glyph| a.track == b.track && a.stretch == b.stretch && a.size == b.size;
    for own in glyphs.chunk_by_mut(same) {
        let wide = own.iter().map(|g| g.right - g.left).sum::<f32>() / own.len() as f32;
        let first = &own[0];
        if first.track >= -0.04 * first.size || wide <= 0.0 || first.stretch <= 0.0 {
            continue;
        }
        let k = (first.stretch * (1.0 + first.track / wide) * 100.0).round() / 100.0;
        own.iter_mut().for_each(|g| (g.stretch, g.track) = (k.max(0.4), 0.0));
    }
    glyphs
}

/// A page with only what belongs to the region.
pub(crate) fn cut(page: &Page, region: &Region) -> Page {
    let own: Vec<Rect> = region.loose.iter().map(|i| spot(page, *i)).collect();
    let mine = |a: &&Aside| own.iter().any(|r| a.rect.has(r.left.midpoint(r.right), r.top.midpoint(r.bottom)));
    let measured = |a: &Aside| {
        let in_it = |(r, _): &(&Rect, &usize)| a.rect.has(r.left.midpoint(r.right), r.top.midpoint(r.bottom));
        let of = own.iter().zip(&region.loose).filter(in_it).map(|(_, i)| page.loose[*i].style.stretch);
        let (sum, count) = of.fold((0.0, 0.0f32), |(s, n), v| (s + v, n + 1.0));
        Aside { stretch: (100.0 * sum / count.max(1.0)).round() / 100.0, ..a.clone() }
    };
    let whole = region.rect;
    let inside = |r: &Rect| match region.kind {
        // Lines of a neighbour that reach into the table end at its edge.
        Kind::Table => Rect {
            left: r.left.max(whole.left),
            right: r.right.min(whole.right),
            top: r.top.max(whole.top),
            bottom: r.bottom.min(whole.bottom),
        },
        _ => *r,
    };
    let glyphs: Vec<Glyph> = region.glyphs.iter().map(|i| page.glyphs[*i].clone()).collect();
    let lines: Vec<Rect> = region.lines.iter().map(|i| inside(&page.lines[*i])).collect();
    let lines = lines.iter().map(|l| apart(l, &glyphs, &lines)).collect();
    let pen = |i: &usize| page.pens.get(*i).copied().unwrap_or_default();
    Page {
        width: page.width,
        height: page.height,
        glyphs: unsqueezed(glyphs),
        lines,
        pens: region.lines.iter().map(pen).collect(),
        fills: region.fills.iter().map(|i| page.fills[*i]).collect(),
        art: region.art.iter().map(|i| page.art[*i].clone()).collect(),
        aside: page.aside.iter().filter(mine).map(measured).collect(),
        slots: page.slots.clone(),
        quality: page.quality,
        ..Page::default()
    }
}

/// The rectangle around a loose letter.
pub(crate) fn spot(page: &Page, i: usize) -> Rect {
    let l = &page.loose[i];
    let (s, c) = l.angle.to_radians().sin_cos();
    let up = 0.7 * l.style.size;
    let far = [l.at[0] + c * l.width, l.at[1] + s * l.width];
    let xs = [l.at[0], far[0], l.at[0] + s * up, far[0] + s * up];
    let ys = [l.at[1], far[1], l.at[1] - c * up, far[1] - c * up];
    let least = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
    let most = |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max);
    Rect { left: least(xs), right: most(xs), top: least(ys), bottom: most(ys) }
}

/// The nearest quarter turn, for text that is turned by one.
pub(crate) fn quarter(angle: f32) -> Option<u16> {
    let turned = angle.rem_euclid(360.0);
    [90u16, 180, 270].into_iter().find(|q| (turned - f32::from(*q)).abs() < 1.5)
}

/// Letters that follow each other in one direction.
struct Word {
    letters: Vec<usize>,
    rect: Rect,
    quarter: Option<u16>,
    curved: bool,
}

/// What lies on the page and who has taken it.
struct Plan<'a> {
    page: &'a Page,
    /// Upright letters that are not loose as well.
    rows: Vec<Row>,
    /// Is the row a line of a paragraph?
    running: Vec<bool>,
    words: Vec<Word>,
    /// Outer ones only.
    lattices: Vec<Lattice>,
    /// Tables inside of others.
    nested: Vec<Rect>,
    combs: Vec<Rect>,
}

fn middle(r: &Rect) -> (f32, f32) {
    (r.left.midpoint(r.right), r.top.midpoint(r.bottom))
}

fn area(r: &Rect) -> f32 {
    r.width().max(0.0) * r.height().max(0.0)
}

pub(crate) fn grown(r: &Rect, by: f32) -> Rect {
    Rect { left: r.left - by, right: r.right + by, top: r.top - by, bottom: r.bottom + by }
}

fn meet(a: &Rect, b: &Rect) -> bool {
    a.left <= b.right && b.left <= a.right && a.top <= b.bottom && b.top <= a.bottom
}

impl<'a> Plan<'a> {
    fn new(page: &'a Page) -> Self {
        let words = words(page);
        let twice: HashSet<u32> = words.iter().flat_map(|w| &w.letters).map(|i| page.loose[*i].order).collect();
        let kept: Vec<usize> = (0..page.glyphs.len())
            .filter(|i| page.glyphs[*i].order == 0 || !twice.contains(&page.glyphs[*i].order))
            .collect();
        let glyphs: Vec<Glyph> = kept.iter().map(|i| page.glyphs[*i].clone()).collect();
        let mut lattices = layout::lattices(page);
        // One box around the whole page is a border, and the usual code knows it.
        lattices.retain(|l| l.cells.len() > 1 || area(&l.rect) < 0.5 * page.width * page.height);
        // The letters of a comb never share a row with the words beside it.
        let sure: Vec<Rect> = lattices.iter().filter(|l| is_comb(l, &glyphs, 4)).map(|l| l.rect).collect();
        // Short ones beside it: the day and the month of a date.
        let beside = |r: &Rect| sure.iter().any(|s| (s.top - r.top).abs() < 1.0 && (s.bottom - r.bottom).abs() < 1.0);
        let short = |l: &&Lattice| beside(&l.rect) && is_comb(l, &glyphs, 2);
        let combs: Vec<Rect> = lattices.iter().filter(short).map(|l| l.rect).collect();
        // So does the first letter of a chapter: it is as high as some lines beside it.
        let on_it = |r: &Rect| {
            let mut own = glyphs.iter().filter(|g| r.has(g.left.midpoint(g.right), g.base - 0.3 * g.size));
            own.next().filter(|g| own.next().is_none() && is_initial(g.size, r)).is_some()
        };
        let apart = page.fills.iter().map(|f| f.0).filter(|r| on_it(r));
        let apart: Vec<Rect> = combs.iter().copied().chain(apart).collect();
        let home = |g: &Glyph| apart.iter().position(|c| c.has(g.left.midpoint(g.right), g.base - 0.3 * g.size));
        let mut rows = Vec::new();
        for part in std::iter::once(None).chain((0..apart.len()).map(Some)) {
            let own: Vec<usize> = (0..glyphs.len()).filter(|i| home(&glyphs[*i]) == part).collect();
            let letters: Vec<Glyph> = own.iter().map(|i| glyphs[*i].clone()).collect();
            let mut found = layout::rows(&letters);
            found.iter_mut().flat_map(|r| &mut r.letters).for_each(|i| *i = kept[own[*i]]);
            rows.extend(found);
        }
        // Words beside a table in the same cell of another one are not in its row.
        let rects: Vec<Rect> = lattices.iter().map(|l| l.rect).collect();
        let nested = |r: &Rect| rects.iter().any(|o| o != r && o.holds(r, 1.0) && area(o) > area(r));
        let nested: Vec<Rect> = rects.iter().filter(|r| nested(r)).copied().collect();
        let inside = |g: &Glyph| {
            let at = (g.left.midpoint(g.right), g.base - 0.3 * g.size);
            nested.iter().rposition(|t| t.has(at.0, at.1)).map_or(0, |n| n + 1)
        };
        let rows = rows.into_iter().flat_map(|r| split(r, &inside, &page.glyphs)).collect::<Vec<_>>();
        let running = running(&rows);
        // A table inside another one follows it.
        let rects: Vec<Rect> = lattices.iter().map(|l| l.rect).collect();
        let mut n = 0;
        lattices.retain(|l| {
            let me = n;
            n += 1;
            let outer = |(i, o): (usize, &Rect)| i != me && o.holds(&l.rect, 1.0) && area(o) > area(&l.rect);
            !rects.iter().enumerate().any(outer)
        });
        let mut plan = Self { page, rows, running, words, lattices, nested, combs };
        // A mark on the border of a drawing is not in the row of the table beside it.
        let edge = |l| if let Looks::Frame(tables) = plan.kind(l) { tables } else { Vec::new() };
        let edge: Vec<Rect> = plan.lattices.iter().flat_map(edge).collect();
        if !edge.is_empty() {
            let inside = |g: &Glyph| {
                let at = (g.left.midpoint(g.right), g.base - 0.3 * g.size);
                edge.iter().position(|t| t.has(at.0, at.1)).map_or(0, |n| n + 1)
            };
            let rows = std::mem::take(&mut plan.rows);
            plan.rows = rows.into_iter().flat_map(|r| split(r, &inside, &page.glyphs)).collect();
            plan.running = self::running(&plan.rows);
        }
        plan
    }

    fn regions(&self) -> Vec<Region> {
        let mut left = Left::new(self);
        let sheet = Rect { left: 0.0, top: 0.0, right: self.page.width, bottom: self.page.height };
        // The colour of the paper lies under all the rest.
        let mut paper = Region::new(Kind::Scene, sheet);
        paper.fills = left.fills.take_all(|i| area(&self.page.fills[i].0) > 0.5 * area(&sheet));
        let mut out: Vec<Region> = Vec::new();
        if !paper.fills.is_empty() {
            out.push(paper);
        }
        // Tables, and crossing lines that only look like one.
        let mut tables: Vec<Rect> = Vec::new();
        let mut drawn: Vec<Rect> = Vec::new();
        let mut frame: Option<Rect> = None;
        for l in &self.lattices {
            match self.kind(l) {
                Looks::Frame(inner) => {
                    frame = Some(l.rect);
                    out.extend(self.over_tables(&mut left, &inner));
                    for t in inner {
                        out.push(left.take(self, Kind::Table, t));
                        tables.push(t);
                    }
                }
                Looks::Block(kind) => {
                    out.push(left.take(self, kind, l.rect));
                    tables.push(l.rect);
                }
                Looks::Table => tables.push(l.rect),
                Looks::Drawing => drawn.push(l.rect),
            }
        }
        out.extend(self.over_tables(&mut left, &tables));
        out.extend(self.patterns(&mut left, &tables));
        out.extend(self.initials(&mut left, &tables));
        for ink in self.ink(&left, &tables, &drawn) {
            out.extend(self.scene(&mut left, ink, &tables));
        }
        if let Some(frame) = frame {
            // The marks around a drawing and the names of its views are not a text either.
            let mut region = Region::new(Kind::Scene, sheet);
            for i in left.rows.free() {
                if !self.running[i] {
                    left.rows.take(i);
                    region.glyphs.extend(&self.rows[i].letters);
                }
            }
            for i in left.lines.free() {
                if grown(&frame, 20.0).holds(&self.page.lines[i], 0.0) {
                    left.lines.take(i);
                    region.lines.push(i);
                }
            }
            out.push(region);
        }
        let mut flow = Region::new(Kind::Flow, sheet);
        flow.glyphs = left.rows.free().into_iter().flat_map(|i| self.rows[i].letters.clone()).collect();
        flow.glyphs.sort_unstable();
        flow.loose = left.words.free().into_iter().flat_map(|i| self.words[i].letters.clone()).collect();
        (flow.art, flow.lines, flow.fills) = (left.art.free(), left.lines.free(), left.fills.free());
        out.push(flow);
        out
    }

    /// What would make a row of a table higher than it was: the bars of a calendar and the arrows between them, a
    /// drawing with words over it, words beside a table in the same cell. All that stands over the table at its place.
    fn over_tables(&self, left: &mut Left, tables: &[Rect]) -> Vec<Region> {
        let mut out = Vec::new();
        for t in tables {
            // A table along the edge of a drawing is a part of its frame.
            let Some(l) = self.lattices.iter().find(|l| l.rect.holds(t, 1.0)) else { continue };
            let cells = l.cells.iter().filter(|c| t.holds(c, 1.5)).copied().collect();
            let l = &Lattice { rect: *t, rim: l.rim, cells };
            let mut region = Region::new(Kind::Scene, l.rect);
            let inside = |i: usize| l.rect.holds(&self.page.art[i].rect, 1.5);
            let crosses = |i: usize| inside(i) && !l.cells.iter().any(|c| c.holds(&self.page.art[i].rect, 1.5));
            // The smaller ones between them belong to the same drawing.
            let all = left.art.free().into_iter().any(crosses);
            let worded = |i: usize| {
                let r = &self.page.art[i].rect;
                let cell = l.cells.iter().find(|c| c.holds(r, 1.5));
                r.height() > 24.0 && cell.is_some_and(|c| self.rows.iter().any(|row| on(c, &row.rect)))
            };
            region.art = left.art.take_all(|i| inside(i) && (all || worded(i)));
            // The bars of a chart look like a table without a word.
            let lettered =
                |r: &Rect| self.rows.iter().any(|row| on(r, &row.rect)) || self.words.iter().any(|w| on(r, &w.rect));
            let bars = |n: &&Rect| {
                l.rect.holds(n, 1.5)
                    && !lettered(n)
                    && self.page.fills.iter().filter(|f| n.holds(&f.0, 1.0)).count() > 3
            };
            for n in self.nested.iter().filter(bars) {
                region.fills.extend(left.fills.take_all(|i| n.holds(&self.page.fills[i].0, 1.5)));
                let own = |r: &Rect| r.width() < 1.1 * n.width() && grown(n, 3.0).holds(r, 3.0);
                region.lines.extend(left.lines.take_all(|i| own(&self.page.lines[i])));
            }
            if !(region.art.is_empty() && region.fills.is_empty()) {
                out.push(region);
            }
            let beside = |r: &Rect| {
                self.nested.iter().any(|n| {
                    let cell = l.cells.iter().find(|c| c.holds(n, 1.5) && on(c, r));
                    cell.is_some() && !on(n, r) && r.top < n.bottom && r.bottom > n.top
                })
            };
            let mut words = Region::new(Kind::Scene, l.rect);
            for i in left.rows.free() {
                if beside(&self.rows[i].rect) && left.rows.take(i) {
                    words.glyphs.extend(&self.rows[i].letters);
                }
            }
            if !words.glyphs.is_empty() {
                out.push(words);
            }
        }
        out
    }

    fn patterns(&self, left: &mut Left, tables: &[Rect]) -> Vec<Region> {
        let own = |r: &Rect| !tables.iter().any(|t| t.holds(r, 1.5));
        let lines: Vec<usize> = left.lines.free().into_iter().filter(|i| own(&self.page.lines[*i])).collect();
        let fills: Vec<usize> = left.fills.free().into_iter().filter(|i| own(&self.page.fills[*i].0)).collect();
        let found = codes(self.page, &lines, &fills, &|r| self.rows.iter().any(|row| on(r, &row.rect)));
        for r in &found {
            r.lines.iter().for_each(|i| left.lines.0[*i] = false);
            r.fills.iter().for_each(|i| left.fills.0[*i] = false);
        }
        found
    }

    /// The first letter of a chapter on a ground of its own: the ground is lost in a text, and a white letter with it.
    fn initials(&self, left: &mut Left, tables: &[Rect]) -> Vec<Region> {
        let mut out = Vec::new();
        for i in left.fills.free() {
            let ground = self.page.fills[i].0;
            let mut on_it = self.rows.iter().enumerate().filter(|(_, r)| on(&ground, &r.rect));
            let (Some((n, row)), None) = (on_it.next(), on_it.next()) else { continue };
            let large = row.letters.len() == 1 && is_initial(row.size, &ground);
            if large && !tables.iter().any(|t| t.holds(&ground, 1.5)) && left.rows.take(n) {
                left.fills.take(i);
                let (glyphs, fills) = (row.letters.clone(), vec![i]);
                out.push(Region { glyphs, fills, ..Region::new(Kind::Scene, ground) });
            }
        }
        out
    }

    /// What crossing lines are, by the text between them.
    fn kind(&self, l: &Lattice) -> Looks {
        let sheet = self.page.width * self.page.height;
        let inside: Vec<&Word> = self.words.iter().filter(|w| on(&l.rect, &w.rect)).collect();
        let field = l.cells.iter().map(area).fold(0.0, f32::max);
        if area(&l.rect) > 0.6 * sheet && l.cells.len() > 1 && field > 0.25 * sheet {
            let straight = |t: &Rect| {
                self.rows.iter().any(|r| on(t, &r.rect))
                    && inside.iter().filter(|w| on(t, &w.rect)).all(|w| matches!(w.quarter, Some(90 | 270)))
            };
            return Looks::Frame(along_the_frame(l, 0.25 * sheet).into_iter().filter(straight).collect());
        }
        if self.combs.contains(&l.rect) {
            return Looks::Block(Kind::Comb);
        }
        let upright: usize = self.rows.iter().filter(|r| on(&l.rect, &r.rect)).map(|r| r.letters.len()).sum();
        let all = upright + inside.iter().map(|w| w.letters.len()).sum::<usize>();
        let count = |q: u16| -> usize { inside.iter().filter(|w| w.quarter == Some(q)).map(|w| w.letters.len()).sum() };
        // Numbers standing on the bars of a chart are no block of text.
        let digit = |i: &&usize| self.page.loose[**i].ch.is_ascii_digit();
        let text = inside.iter().flat_map(|w| &w.letters).filter(digit).count() * 2 < all;
        let most = |q: &u16| count(*q) >= 12 && count(*q) * 5 >= all * 4;
        if let Some(q) = [90, 180, 270].into_iter().find(most).filter(|_| text) {
            return Looks::Block(Kind::Turned(q));
        }
        // A crossword: equal squares with a letter or a number in some of them.
        let mut sizes: Vec<(f32, f32)> = l.cells.iter().map(|c| (c.width(), c.height())).collect();
        sizes.sort_by(|a, b| (a.0 * a.1).total_cmp(&(b.0 * b.1)));
        let (wide, high) = sizes.get(sizes.len() / 2).copied().unwrap_or_default();
        let equal = |c: &Rect| (c.width() - wide).abs() < 1.0 && (c.height() - high).abs() < 1.0;
        let squares = l.cells.iter().filter(|c| equal(c)).count() * 4 > l.cells.len() * 3;
        if l.cells.len() > 4 && squares && (wide - high).abs() < 0.1 * wide && wide < 40.0 && all < 2 * l.cells.len() {
            return Looks::Drawing;
        }
        let ways: HashSet<Option<u16>> = inside.iter().map(|w| w.quarter).collect();
        let label = l.cells.len() < 3 && (ways.len() > 1 || inside.iter().any(|w| w.curved));
        // A calendar with bars over its lines is still a table.
        let rim = if l.cells.len() > 40 { 0.5 } else { 0.8 };
        if l.rim < rim || label || all == 0 { Looks::Drawing } else { Looks::Table }
    }

    /// Groups of strokes and turned words that touch each other, outside tables.
    fn ink(&self, left: &Left, tables: &[Rect], drawn: &[Rect]) -> Vec<Ink> {
        let page = self.page;
        let mut map = Map::new(page.width, page.height);
        let in_table = |r: &Rect| tables.iter().any(|t| t.holds(r, 1.5));
        let in_drawing = |r: &Rect| !in_table(r) && drawn.iter().any(|d| d.holds(r, 1.5));
        for i in left.art.free() {
            let a = &page.art[i];
            // A small drawing in a cell belongs to its table, unless there are slanted words in it: then it lies over.
            let slanted = || self.words.iter().any(|w| w.quarter.is_none() && on(&a.rect, &w.rect));
            if !self.is_ground(&a.rect) && (!in_table(&a.rect) || slanted()) {
                map.art(i, a);
            }
        }
        for i in left.lines.free().into_iter().filter(|i| in_drawing(&page.lines[*i])) {
            map.stroke(Thing::Line(i), &page.lines[i]);
        }
        for i in left.fills.free().into_iter().filter(|i| in_drawing(&page.fills[*i].0)) {
            map.stroke(Thing::Fill(i), &page.fills[i].0);
        }
        for i in left.words.free() {
            let w = &self.words[i];
            // The usual code finds the cell of a word on its side.
            let at_home = matches!(w.quarter, Some(90 | 270)) && tables.iter().any(|t| on(t, &w.rect));
            if !at_home {
                map.stroke(Thing::Word(i), &w.rect);
            }
        }
        let mut groups = map.groups();
        // Lines that touch a drawing with words are a part of it: axes, dimensions, leaders.
        let under = |l: &Rect| {
            let meets = |r: &Row| l.left < r.rect.right && l.right > r.rect.left;
            self.rows.iter().any(|r| (l.top - r.base).abs() < 0.4 * r.size && meets(r))
        };
        let free = left.lines.free();
        for g in groups.iter_mut().filter(|g| g.has_words()) {
            for i in &free {
                let l = &page.lines[*i];
                let own = g.things.contains(&Thing::Line(*i));
                if !own && l.width() < 0.6 * page.width && !in_table(l) && g.touches(l) && !under(l) {
                    g.things.push(Thing::Line(*i));
                }
            }
        }
        groups
    }

    /// A group of strokes with the words that belong to it. `None`: a signature or a logo without words stays with
    /// the text, as always.
    fn scene(&self, left: &mut Left, ink: Ink, tables: &[Rect]) -> Option<Region> {
        let count = |t: &Thing| if let Thing::Word(i) = t { self.words[*i].letters.len() } else { 0 };
        let words: usize = ink.things.iter().map(count).sum();
        // A stamp lies over the text and takes only what is wholly in it.
        let stamp = words >= 8 && !ink.has_strokes();
        let own = |r: &Row| {
            let inside = ink.covers(&r.rect);
            if stamp {
                return inside > 0.95 && on(&grown(&ink.rect, -3.0), &r.rect);
            }
            inside > 0.5 || r.letters.len() <= 25 && ink.touches(&grown(&r.rect, 1.0))
        };
        // A signature stands where it stood, whatever the text around it does.
        if let [Thing::Art(i)] = ink.things.as_slice()
            && scene::is_signature(self.page, &ink.rect)
            && left.art.take(*i)
        {
            // Its line stays exactly under it: in the text it would be a row of underscores.
            let under = |l: &Rect| l.height() < 1.0 && scene::is_signature_line(&ink.rect, l);
            let lines = left.lines.take_all(|i| under(&self.page.lines[i]));
            return Some(Region { art: vec![*i], lines, ..Region::new(Kind::Scene, ink.rect) });
        }
        let mut rows = left.rows.free();
        rows.retain(|i| {
            let r = &self.rows[*i];
            !self.running[*i] && !tables.iter().any(|t| on(t, &r.rect)) && own(r)
        });
        if words == 0 && rows.len() < if ink.has_strokes() { 1 } else { 3 } {
            return None;
        }
        let mut region = Region::new(Kind::Scene, ink.rect);
        for i in rows {
            left.rows.take(i);
            region.glyphs.extend(&self.rows[i].letters);
            region.rect = region.rect.union(&self.rows[i].rect);
        }
        for t in ink.things {
            match t {
                Thing::Art(i) if left.art.take(i) => region.art.push(i),
                Thing::Line(i) if left.lines.take(i) => region.lines.push(i),
                Thing::Fill(i) if left.fills.take(i) => region.fills.push(i),
                Thing::Word(i) if left.words.take(i) => region.loose.extend(&self.words[i].letters),
                _ => {}
            }
        }
        Some(region)
    }

    /// A border or a watermark: the text of the page runs over it.
    fn is_ground(&self, r: &Rect) -> bool {
        let sheet = self.page.width * self.page.height;
        let letters = |only: bool| -> usize {
            let own = |i: &usize| on(r, &self.rows[*i].rect) && (!only || self.running[*i]);
            (0..self.rows.len()).filter(own).map(|i| self.rows[i].letters.len()).sum()
        };
        area(r) > 0.6 * sheet || area(r) > 0.12 * sheet && letters(true) > 200
    }
}

/// The least number of strokes in a code.
pub(crate) const CODE: usize = 25;

/// Codes for machines: many small strokes close together and no letter between them.
pub(crate) fn codes(page: &Page, lines: &[usize], fills: &[usize], text: &dyn Fn(&Rect) -> bool) -> Vec<Region> {
    const LONGEST: f32 = 80.0;
    let small = |r: &Rect| r.width().max(r.height()) < LONGEST;
    let mut map = Map::new(page.width, page.height);
    for i in lines.iter().filter(|i| small(&page.lines[**i])) {
        map.stroke(Thing::Line(*i), &page.lines[*i]);
    }
    for i in fills.iter().filter(|i| small(&page.fills[**i].0)) {
        map.stroke(Thing::Fill(*i), &page.fills[*i].0);
    }
    let mut out = Vec::new();
    let place = |t: &Thing| match t {
        Thing::Line(i) => page.lines[*i],
        Thing::Fill(i) => page.fills[*i].0,
        _ => Rect::default(),
    };
    for ink in map.groups() {
        let (things, rect) = (ink.things, ink.rect);
        let code = |things: &[Thing], rect: &Rect| {
            things.len() >= CODE && rect.width().min(rect.height()) >= 12.0 && !text(rect)
        };
        // A table close to the bars is in one group with them.
        let (things, rect) = if code(&things, &rect) { (things, rect) } else { bars(things, &place) };
        if !code(&things, &rect) {
            continue;
        }
        let mut region = Region::new(Kind::Scene, rect);
        for t in things {
            match t {
                Thing::Line(i) => region.lines.push(i),
                Thing::Fill(i) => region.fills.push(i),
                _ => {}
            }
        }
        out.push(region);
    }
    out
}

/// The most strokes of one length that stand side by side, and where they are.
fn bars(things: Vec<Thing>, place: &dyn Fn(&Thing) -> Rect) -> (Vec<Thing>, Rect) {
    const WIDEST: f32 = 6.0;
    let mut best = (Vec::new(), Rect::default());
    for across in [false, true] {
        // From where to where a bar reaches, and where it stands in the row.
        let ends = |r: &Rect| if across { (r.left, r.right) } else { (r.top, r.bottom) };
        let side = |r: &Rect| if across { (r.top, r.bottom) } else { (r.left, r.right) };
        for first in &things {
            let (from, to) = ends(&place(first));
            let same = |t: &&Thing| {
                let r = place(t);
                (ends(&r).0 - from).abs() < 0.5 && (ends(&r).1 - to).abs() < 0.5 && side(&r).1 - side(&r).0 < to - from
            };
            let mut own: Vec<Thing> = things.iter().filter(same).copied().collect();
            if own.len() <= best.0.len() {
                continue;
            }
            own.sort_by(|a, b| side(&place(a)).0.total_cmp(&side(&place(b)).0));
            if own.windows(2).any(|w| side(&place(&w[1])).0 - side(&place(&w[0])).1 > WIDEST) {
                continue;
            }
            let rect = own.iter().map(place).reduce(|a, b| a.union(&b)).unwrap_or_default();
            best = (own, rect);
        }
    }
    best
}

/// The row in pieces, one for every `home` that its letters have.
pub(crate) fn split(row: Row, home: &dyn Fn(&Glyph) -> usize, glyphs: &[Glyph]) -> Vec<Row> {
    let home = |i: &usize| home(&glyphs[*i]);
    let homes: BTreeSet<usize> = row.letters.iter().map(home).collect();
    if homes.len() < 2 {
        return vec![row];
    }
    let mut out = Vec::new();
    for h in homes {
        let own: Vec<usize> = row.letters.iter().copied().filter(|i| home(i) == h).collect();
        let letters: Vec<Glyph> = own.iter().map(|i| glyphs[*i].clone()).collect();
        let mut found = layout::rows(&letters);
        found.iter_mut().flat_map(|r| &mut r.letters).for_each(|i| *i = own[*i]);
        out.extend(found);
    }
    out.sort_by(|a, b| a.rect.left.total_cmp(&b.rect.left));
    out
}

/// What crossing lines turned out to be.
enum Looks {
    /// The sheet of a drawing, with the tables along its edge.
    Frame(Vec<Rect>),
    Block(Kind),
    /// The usual code lays it out.
    Table,
    Drawing,
}

/// Things that no region has taken yet.
struct Free(Vec<bool>);

impl Free {
    fn free(&self) -> Vec<usize> {
        (0..self.0.len()).filter(|i| self.0[*i]).collect()
    }

    /// `false`: it was taken before.
    fn take(&mut self, i: usize) -> bool {
        std::mem::replace(&mut self.0[i], false)
    }

    fn take_all(&mut self, these: impl Fn(usize) -> bool) -> Vec<usize> {
        let own: Vec<usize> = self.free().into_iter().filter(|i| these(*i)).collect();
        own.iter().for_each(|i| self.0[*i] = false);
        own
    }
}

struct Left {
    rows: Free,
    words: Free,
    art: Free,
    lines: Free,
    fills: Free,
}

impl Left {
    fn new(plan: &Plan) -> Self {
        let all = |n: usize| Free(vec![true; n]);
        let p = plan.page;
        Self {
            rows: all(plan.rows.len()),
            words: all(plan.words.len()),
            art: all(p.art.len()),
            lines: all(p.lines.len()),
            fills: all(p.fills.len()),
        }
    }

    /// Everything in the rectangle.
    fn take(&mut self, plan: &Plan, kind: Kind, rect: Rect) -> Region {
        let p = plan.page;
        let mut region = Region::new(kind, rect);
        for i in self.rows.take_all(|i| on(&rect, &plan.rows[i].rect)) {
            region.glyphs.extend(&plan.rows[i].letters);
        }
        for i in self.words.take_all(|i| on(&rect, &plan.words[i].rect)) {
            region.loose.extend(&plan.words[i].letters);
        }
        region.art = self.art.take_all(|i| rect.holds(&p.art[i].rect, 2.0));
        region.fills = self.fills.take_all(|i| rect.holds(&p.fills[i].0, 1.5));
        region.lines = self.lines.take_all(|i| rect.holds(&p.lines[i], 1.5));
        if kind == Kind::Table {
            // An edge of the table may be a part of a longer line, which its neighbour needs too.
            region.lines.extend(self.lines.free().into_iter().filter(|i| {
                let l = &p.lines[*i];
                let high = l.bottom.min(rect.bottom) - l.top.max(rect.top);
                let wide = l.right.min(rect.right) - l.left.max(rect.left);
                meet(&grown(&rect, 1.0), l) && high.max(wide) > 1.5
            }));
        }
        region
    }
}

/// Is a letter of this size the first one of a chapter, if it stands alone on this ground?
fn is_initial(size: f32, ground: &Rect) -> bool {
    size > 0.5 * ground.height() && size > 16.0
}

/// The middle of the second lies in the first.
fn on(r: &Rect, thing: &Rect) -> bool {
    let (x, y) = middle(thing);
    r.has(x, y)
}

/// One row of equal boxes with a letter in some of them.
fn is_comb(l: &Lattice, glyphs: &[Glyph], least: usize) -> bool {
    let wide = l.rect.width() / l.cells.len().max(1) as f32;
    let even = l.cells.iter().all(|c| (c.width() - wide).abs() < 0.15 * wide && c.height() > 0.9 * l.rect.height());
    if l.cells.len() < least || !even || wide > 40.0 {
        return false;
    }
    let count = |c: &Rect| glyphs.iter().filter(|g| c.has(g.left.midpoint(g.right), g.base - 0.3 * g.size)).count();
    let counts: Vec<usize> = l.cells.iter().map(count).collect();
    counts.iter().all(|n| *n <= 1) && counts.iter().sum::<usize>() >= 2
}

/// Lines of a paragraph: long ones, one under another.
fn running(rows: &[Row]) -> Vec<bool> {
    let long = |r: &Row| r.letters.len() >= 20 && r.rect.width() > 90.0;
    let next = |a: &Row, b: &Row| {
        let pitch = (a.base - b.base).abs();
        let common = a.rect.right.min(b.rect.right) - a.rect.left.max(b.rect.left);
        pitch > 0.7 * a.size
            && pitch < 1.9 * a.size
            && (a.size - b.size).abs() < 1.0
            && common > 0.6 * a.rect.width().min(b.rect.width())
    };
    let sure: Vec<bool> = (0..rows.len())
        .map(|i| {
            let beside = rows.iter().enumerate().filter(|(j, r)| i != *j && long(r) && next(&rows[i], r)).count();
            long(&rows[i]) && beside >= 1
        })
        .collect();
    // The last line of a paragraph is short.
    (0..rows.len())
        .map(|i| {
            let left = |r: &Row| (r.rect.left - rows[i].rect.left).abs() < 3.0;
            sure[i] || rows.iter().zip(&sure).any(|(r, s)| *s && r.base < rows[i].base && left(r) && next(&rows[i], r))
        })
        .collect()
}

fn words(page: &Page) -> Vec<Word> {
    let curved: HashSet<usize> = curve::chains(&page.loose).into_iter().flat_map(|c| c.letters).collect();
    let mut out: Vec<Word> = Vec::new();
    for (i, l) in page.loose.iter().enumerate() {
        let rect = spot(page, i);
        let (s, c) = l.angle.to_radians().sin_cos();
        let bent = curved.contains(&i);
        if !bent && !is_turned(l.angle) {
            continue;
        }
        let follows = |w: &Word| {
            let Some(b) = w.letters.last().map(|n| &page.loose[*n]) else { return false };
            let (dx, dy) = (l.at[0] - b.at[0], l.at[1] - b.at[1]);
            let (along, off) = (dx * c + dy * s, (dy * c - dx * s).abs());
            let size = l.style.size;
            if bent || w.curved {
                return bent && w.curved && dx.hypot(dy) < 2.5 * size;
            }
            (l.angle - b.angle).abs() < 1.0 && off < 0.3 * size && along > 0.0 && along < b.width + 1.2 * size
        };
        match out.last_mut().filter(|w| follows(w)) {
            Some(w) => {
                w.letters.push(i);
                w.rect = w.rect.union(&rect);
            }
            None => out.push(Word { letters: vec![i], rect, quarter: quarter(l.angle), curved: bent }),
        }
    }
    out.iter_mut().filter(|w| w.curved).for_each(|w| w.quarter = None);
    out
}

/// The sheet of a drawing has tables along its frame: groups of small cells that touch each other.
fn along_the_frame(l: &Lattice, field: f32) -> Vec<Rect> {
    let mut groups: Vec<(Rect, usize)> = Vec::new();
    for c in l.cells.iter().filter(|c| area(c) < field) {
        let mut own = (*c, 1);
        // Side by side, not only corner to corner.
        let beside = |a: &Rect, b: &Rect| {
            let wide = a.right.min(b.right) - a.left.max(b.left);
            let high = a.bottom.min(b.bottom) - a.top.max(b.top);
            wide > -1.0 && high > -1.0 && wide.max(high) > 2.0
        };
        while let Some(at) = groups.iter().position(|g| beside(&g.0, &own.0)) {
            let g = groups.swap_remove(at);
            own = (own.0.union(&g.0), own.1 + g.1);
        }
        groups.push(own);
    }
    groups.into_iter().filter(|g| g.1 > 1 && area(&g.0) < field).map(|g| g.0).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Thing {
    Art(usize),
    Line(usize),
    Fill(usize),
    Word(usize),
}

/// Squares of `STEP` points with ink in them.
struct Map {
    wide: usize,
    high: usize,
    things: Vec<(Thing, Rect, Vec<usize>)>,
}

/// Things that touch each other.
struct Ink {
    things: Vec<Thing>,
    rect: Rect,
    /// Squares of the ink with some room around it, and everything it encloses.
    own: Vec<bool>,
    wide: usize,
    high: usize,
}

fn squares(r: &Rect, wide: usize, high: usize) -> impl Iterator<Item = usize> + use<> {
    let at = |v: f32, most: usize| ((v / STEP).max(0.0) as usize).min(most - 1);
    let (a, b, c, d) = (at(r.left, wide), at(r.right, wide), at(r.top, high), at(r.bottom, high));
    (c..=d).flat_map(move |y| (a..=b).map(move |x| y * wide + x))
}

impl Map {
    fn new(width: f32, height: f32) -> Self {
        let side = |v: f32| (v / STEP).ceil().max(1.0) as usize;
        Self { wide: side(width), high: side(height), things: Vec::new() }
    }

    fn stroke(&mut self, thing: Thing, r: &Rect) {
        // A ground is felt by its edges like a frame of lines: what stands in it is enclosed.
        self.things.push((thing, *r, squares(r, self.wide, self.high).collect()));
    }

    /// A picture counts where it is not transparent.
    fn art(&mut self, n: usize, a: &crate::pdf::Art) {
        let image = image::load_from_memory(&a.bytes).ok().map(|i| i.to_rgba8());
        let Some(image) = image.filter(|i| i.width() > 0 && i.height() > 0) else {
            return self.stroke(Thing::Art(n), &a.rect);
        };
        let (w, h) = (a.rect.width() / image.width() as f32, a.rect.height() / image.height() as f32);
        let mut own = HashSet::new();
        for (x, y, p) in image.enumerate_pixels() {
            if p.0[3] > 40 {
                let (x, y) = (a.rect.left + x as f32 * w, a.rect.top + y as f32 * h);
                own.extend(squares(&Rect { left: x, right: x, top: y, bottom: y }, self.wide, self.high));
            }
        }
        self.things.push((Thing::Art(n), a.rect, own.into_iter().collect()));
    }

    fn groups(self) -> Vec<Ink> {
        let (wide, high) = (self.wide, self.high);
        // Everything grows by half of the reach; what then shares a square belongs together.
        let near = |at: usize| {
            let (x, y) = (at % wide, at / wide);
            let (a, b) = (x.saturating_sub(REACH), (x + REACH).min(wide - 1));
            (y.saturating_sub(REACH)..=(y + REACH).min(high - 1)).flat_map(move |y| (a..=b).map(move |x| y * wide + x))
        };
        let mut owner: Vec<Option<usize>> = vec![None; wide * high];
        let mut group: Vec<usize> = (0..self.things.len()).collect();
        fn root(group: &mut [usize], mut n: usize) -> usize {
            while group[n] != n {
                group[n] = group[group[n]];
                n = group[n];
            }
            n
        }
        for (n, (_, _, own)) in self.things.iter().enumerate() {
            for s in own.iter().flat_map(|s| near(*s)) {
                match owner[s] {
                    Some(o) => {
                        let (a, b) = (root(&mut group, n), root(&mut group, o));
                        group[a.max(b)] = a.min(b);
                    }
                    None => owner[s] = Some(n),
                }
            }
        }
        let mut out: Vec<(usize, Ink)> = Vec::new();
        for (n, (thing, rect, own)) in self.things.iter().enumerate() {
            let name = root(&mut group, n);
            let at = out.iter().position(|g| g.0 == name).unwrap_or_else(|| {
                out.push((name, Ink { things: Vec::new(), rect: *rect, own: vec![false; wide * high], wide, high }));
                out.len() - 1
            });
            let g = &mut out[at].1;
            g.things.push(*thing);
            g.rect = g.rect.union(rect);
            own.iter().flat_map(|s| near(*s)).for_each(|s| g.own[s] = true);
        }
        let mut out: Vec<Ink> = out.into_iter().map(|g| g.1).collect();
        out.iter_mut().for_each(Ink::enclose);
        out
    }
}

impl Ink {
    /// Squares that cannot be reached from the edge of the sheet without crossing the ink are inside.
    fn enclose(&mut self) {
        let (wide, high) = (self.wide, self.high);
        let mut outside = vec![false; wide * high];
        let edge = |s: usize| s.is_multiple_of(wide) || s % wide == wide - 1 || s < wide || s >= wide * (high - 1);
        let mut open: Vec<usize> = (0..wide * high).filter(|s| edge(*s) && !self.own[*s]).collect();
        while let Some(s) = open.pop() {
            if std::mem::replace(&mut outside[s], true) {
                continue;
            }
            let next = [
                (s % wide > 0).then(|| s - 1),
                (s % wide < wide - 1).then(|| s + 1),
                s.checked_sub(wide),
                Some(s + wide).filter(|n| *n < wide * high),
            ];
            open.extend(next.into_iter().flatten().filter(|n| !outside[*n] && !self.own[*n]));
        }
        for (own, out) in self.own.iter_mut().zip(outside) {
            *own = !out;
        }
    }

    fn covers(&self, r: &Rect) -> f32 {
        let all: Vec<usize> = squares(r, self.wide, self.high).collect();
        all.iter().filter(|s| self.own[**s]).count() as f32 / all.len().max(1) as f32
    }

    fn touches(&self, r: &Rect) -> bool {
        squares(r, self.wide, self.high).any(|s| self.own[s])
    }

    fn has_words(&self) -> bool {
        self.things.iter().any(|t| matches!(t, Thing::Word(_)))
    }

    fn has_strokes(&self) -> bool {
        self.things.iter().any(|t| matches!(t, Thing::Line(_) | Thing::Fill(_)))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::blocks::{Format, Style};
    use crate::pdf::{Art, Loose, Pen};

    pub(crate) fn sheet() -> Page {
        Page { width: 600.0, height: 800.0, ..Page::default() }
    }

    /// Letters of five points one after another.
    pub(crate) fn put(page: &mut Page, x: f32, base: f32, text: &str) {
        let first = page.glyphs.last().map_or(0, |g| g.order) + 11;
        let mut gap = false;
        for (order, (n, ch)) in (first..).zip(text.chars().enumerate()) {
            if ch == ' ' {
                gap = true;
                continue;
            }
            let left = x + n as f32 * 5.0;
            let (right, size, font) = (left + 5.0, 10.0, "Arial");
            page.glyphs.push(Glyph { ch, left, right, base, size, font, order, gap, ..Glyph::default() });
            gap = false;
        }
    }

    pub(crate) fn slant(page: &mut Page, at: [f32; 2], angle: f32, text: &str) {
        let (s, c) = angle.to_radians().sin_cos();
        let mut gap = false;
        for (n, ch) in text.chars().enumerate() {
            if ch == ' ' {
                gap = true;
                continue;
            }
            let far = n as f32 * 5.0;
            let style = Style { size: 10.0, ..Style::default() };
            let order = 100_000 + page.loose.len() as u32;
            let at = [at[0] + far * c, at[1] + far * s];
            page.loose.push(Loose { ch, at, angle, width: 5.0, style, gap, order });
            gap = false;
        }
    }

    pub(crate) fn line(page: &mut Page, left: f32, top: f32, right: f32, bottom: f32) {
        page.lines.push(Rect { left, top, right, bottom });
        page.pens.push(Pen::default());
    }

    fn boxes(page: &mut Page, xs: &[f32], top: f32, bottom: f32) {
        for y in [top, bottom] {
            line(page, xs[0], y, xs[xs.len() - 1], y);
        }
        xs.iter().for_each(|x| line(page, *x, top, *x, bottom));
    }

    fn solid(page: &mut Page, rect: Rect) {
        let bytes = crate::blocks::png(4, 4, &[255; 64]).unwrap_or_default();
        page.art.push(Art { rect, bytes, format: Format::Png, text: Vec::new(), sure: None });
    }

    fn text(page: &Page, r: &Region) -> String {
        let upright = r.glyphs.iter().map(|i| page.glyphs[*i].ch);
        upright.chain(r.loose.iter().map(|i| page.loose[*i].ch)).collect()
    }

    const LINE: &str = "Поставщик передаёт изделие в срок, указанный в договоре поставки,";

    #[test]
    fn an_ordinary_page_has_no_plan() {
        let mut p = sheet();
        (0..20).for_each(|n| put(&mut p, 50.0, 60.0 + 14.0 * n as f32, LINE));
        boxes(&mut p, &[50.0, 200.0, 400.0], 500.0, 520.0);
        assert!(plan(&p).is_none());
        // A stamp with a date does not change that either.
        slant(&mut p, [300.0, 600.0], -10.0, "Получено 12 мая");
        assert!(plan(&p).is_none());
    }

    #[test]
    fn a_drawing_takes_its_words_and_leaves_the_text() {
        let mut p = sheet();
        (0..5).for_each(|n| put(&mut p, 50.0, 60.0 + 14.0 * n as f32, LINE));
        solid(&mut p, Rect { left: 100.0, right: 400.0, top: 200.0, bottom: 500.0 });
        put(&mut p, 200.0, 300.0, "Бункер");
        slant(
            &mut p,
            [150.0, 450.0],
            -30.0,
            "смотри лист четыре и лист пять внимательно и до самого конца, потом сначала",
        );
        let plan = plan(&p).unwrap();
        let kinds: Vec<Kind> = plan.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [Kind::Scene, Kind::Flow]);
        assert!(text(&p, &plan[0]).starts_with("Бункерсмотри"));
        assert_eq!(plan[1].glyphs.len(), 5 * LINE.replace(' ', "").chars().count());
        assert!(is_whole(&p, &plan));
    }

    #[test]
    fn a_hard_page_stays_one_sheet_however_much_is_on_it() {
        let mut p = sheet();
        // More text and a longer table than the sheet has room for, and every letter as wide as it can be.
        (0..90).for_each(|n| put(&mut p, 50.0, 12.0 + 6.0 * n as f32, LINE));
        for n in 0..12 {
            let top = 560.0 + 16.0 * n as f32;
            boxes(&mut p, &[50.0, 200.0, 400.0], top, top + 16.0);
            put(&mut p, 60.0, top + 12.0, "Винт М6");
        }
        solid(&mut p, Rect { left: 420.0, right: 590.0, top: 560.0, bottom: 740.0 });
        slant(&mut p, [430.0, 600.0], 30.0, "смотри лист четыре и лист пять внимательно");
        slant(&mut p, [430.0, 640.0], 30.0, "потом сначала и до самого конца опять");
        p.glyphs.iter_mut().for_each(|g| g.stretch = 2.0);
        let plan = plan(&p).unwrap();
        let (blocks, margins) = page(&p, &plan, &Rc::default()).unwrap();
        assert!(check::is_anchored(&blocks));
        let frame = |b: &Block| matches!(b, Block::Frame(f) if f.wrap && f.rect.bottom == p.height);
        assert!(blocks.iter().any(frame), "the rest of a longer text is seen");
        assert!(margins.iter().all(|m| *m < 100.0));
        let package = layout::document(&[p.clone(), p]);
        let body = package.part_str("word/document.xml").unwrap();
        assert_eq!(body.matches("<w:sectPr").count(), 2);
    }

    #[test]
    fn a_code_close_to_a_table_is_found() {
        let mut page = sheet();
        for n in 0..30 {
            let left = 200.0 + 3.0 * n as f32;
            line(&mut page, left, 300.0, left, 320.0);
        }
        boxes(&mut page, &[150.0, 250.0, 350.0], 330.0, 350.0);
        let text = |r: &Rect| r.has(160.0, 340.0) || r.has(260.0, 340.0);
        let all: Vec<usize> = (0..page.lines.len()).collect();
        let found = codes(&page, &all, &[], &text);
        assert_eq!(found.iter().map(|r| r.lines.len()).collect::<Vec<_>>(), [30]);
        assert_eq!(found[0].rect.bottom, 320.0);
    }

    #[test]
    fn a_large_first_letter_does_not_mix_the_lines_beside_it() {
        let mut page = sheet();
        let ground = Rect { left: 50.0, right: 80.0, top: 100.0, bottom: 134.0 };
        page.fills.push((ground, [40, 100, 70]));
        put(&mut page, 52.0, 128.0, "T");
        page.glyphs[0].size = 30.0;
        for n in 0..4 {
            put(&mut page, 90.0, 107.0 + 10.2 * n as f32, "he lines beside it stay in their order");
        }
        let plan = Plan::new(&page);
        let regions = plan.regions();
        assert!(regions.iter().any(|r| r.glyphs == [0] && r.fills == [0]), "the letter stands on its ground");
        assert_eq!(plan.rows.iter().filter(|r| r.letters.len() > 20).count(), 4);
    }

    #[test]
    fn a_mark_on_the_border_is_not_in_the_table_beside_it() {
        let mut page = sheet();
        let (right, bottom) = (page.width - 14.0, page.height - 20.0);
        boxes(&mut page, &[14.0, right], 14.0, bottom);
        for n in 0..4 {
            let top = bottom - 64.0 + 16.0 * n as f32;
            boxes(&mut page, &[right - 200.0, right - 120.0, right], top, top + 16.0);
            put(&mut page, right - 190.0, top + 12.0, "Name");
            put(&mut page, right - 40.0, top + 12.0, "1:12");
        }
        put(&mut page, right + 2.0, bottom - 36.0, "A");
        let rect = Rect { left: right - 160.0, right: right - 130.0, top: bottom - 35.0, bottom: bottom - 10.0 };
        page.art.push(Art { rect, bytes: Vec::new(), format: Format::Png, text: Vec::new(), sure: None });
        let plan = Plan::new(&page);
        let regions = plan.regions();
        let table = regions.iter().find(|r| r.kind == Kind::Table).unwrap();
        assert!(table.glyphs.iter().all(|i| page.glyphs[*i].left < right), "the mark is outside");
        // A signature higher than its row lies over the table and does not stretch it.
        assert!(table.art.is_empty());
        assert!(regions.iter().any(|r| r.kind == Kind::Scene && r.art == [0]));
        assert_eq!(table.glyphs.len(), 4 * 8);
    }

    #[test]
    fn texts_beside_each_other_do_not_push_each_other() {
        let mut page = sheet();
        for n in 0..6 {
            put(&mut page, 50.0, 100.0 + 14.0 * n as f32, "The left column has lines as long as these are");
            put(&mut page, 300.0, 104.0 + 16.0 * n as f32, "and the right one is set with other steps");
        }
        let (floats, own) = crate::pieces::pieces(&page, &Rc::default());
        assert!(floats.is_empty());
        let at: Vec<f32> = own.iter().map(|p| p.rect.left).collect();
        assert_eq!(at, [50.0, 300.0]);
        // A table below them, in the same part of the page, is not cut and does not keep them together.
        boxes(&mut page, &[50.0, 100.0, 400.0], 186.0, 206.0);
        put(&mut page, 60.0, 200.0, "Total");
        let own = crate::pieces::pieces(&page, &Rc::default()).1;
        assert_eq!(own.iter().filter(|p| p.is_table).count(), 1);
        assert!(own.iter().any(|p| p.rect.left == 300.0));
        // Names and sums that stand on the same lines are rows of a table and stay together.
        let mut page = sheet();
        for n in 0..6 {
            put(&mut page, 50.0, 100.0 + 14.0 * n as f32, "Lamp oil");
            put(&mut page, 300.0, 100.0 + 14.0 * n as f32, "12.50");
        }
        assert_eq!(crate::pieces::pieces(&page, &Rc::default()).1.len(), 1);
    }

    #[test]
    fn a_struck_word_at_the_border_of_a_cell_is_no_border() {
        let mut page = sheet();
        put(&mut page, 102.0, 100.0, "struck word");
        let side = Rect { left: 100.0, right: 100.0, top: 80.0, bottom: 120.0 };
        let strike = Rect { left: 102.0, right: 130.0, top: 97.0, bottom: 97.0 };
        assert!(apart(&strike, &page.glyphs, &[side, strike]).left > 103.0);
        let border = Rect { left: 100.0, right: 300.0, top: 110.0, bottom: 110.0 };
        assert_eq!(apart(&border, &page.glyphs, &[side, border]), border);
    }

    #[test]
    fn letters_over_each_other_become_narrower() {
        let mut page = sheet();
        put(&mut page, 100.0, 100.0, "handwriting");
        page.glyphs.iter_mut().for_each(|g| (g.track, g.stretch) = (-1.0, 1.0));
        let own = unsqueezed(page.glyphs);
        assert!(own.iter().all(|g| g.track == 0.0 && (g.stretch - 0.8).abs() < 0.01));
    }

    #[test]
    fn a_block_on_its_head_and_a_comb_are_found() {
        let mut p = sheet();
        boxes(&mut p, &[50.0, 350.0], 500.0, 700.0);
        for n in 0..4 {
            slant(&mut p, [330.0, 520.0 + 14.0 * n as f32], 180.0, "Корешок остаётся у получателя");
        }
        let xs: Vec<f32> = (0..=12).map(|n| 100.0 + 14.0 * n as f32).collect();
        boxes(&mut p, &xs, 100.0, 114.0);
        for (n, ch) in "ЛИСИЦЫН".chars().enumerate() {
            put(&mut p, 104.0 + 14.0 * n as f32, 111.0, &ch.to_string());
        }
        put(&mut p, 40.0, 111.0, "Фамилия");
        let plan = plan(&p).unwrap();
        let of = |kind: Kind| plan.iter().find(|r| r.kind == kind).map(|r| text(&p, r));
        assert_eq!(of(Kind::Comb).as_deref(), Some("ЛИСИЦЫН"));
        assert_eq!(of(Kind::Turned(180)).map(|t| t.chars().count()), Some(4 * 26));
        assert_eq!(of(Kind::Flow).as_deref(), Some("Фамилия"));
    }
}

#[cfg(test)]
mod dump {
    /// Development only: the regions of every page of $HARD_PDF, as lines of numbers without any text.
    #[test]
    #[ignore = "needs PDFium and a file"]
    fn facts() {
        use std::fmt::Write;
        let path = |name: &str| std::path::PathBuf::from(std::env::var(name).unwrap());
        let data = std::fs::read(path("HARD_PDF")).unwrap();
        let pages = crate::pdf::read(&path("SHIRMA_PDFIUM"), &data, |_, _| {}, |_, _| true).unwrap();
        let mut out = String::new();
        for (n, p) in pages.iter().enumerate() {
            let begun = std::time::Instant::now();
            let plan = super::Plan::new(p);
            for l in &plan.lattices {
                let most = l.cells.iter().map(super::area).fold(0.0, f32::max) / (p.width * p.height);
                let (r, count) = (l.rect, l.cells.len());
                let edges = (r.left, r.top, r.right, r.bottom);
                writeln!(out, "lattice {n} {edges:?} rim {:.2} cells {count} largest {most:.2}", l.rim).unwrap();
            }
            let regions = plan.regions();
            let took = begun.elapsed().as_millis();
            let sizes = (p.glyphs.len(), p.loose.len(), p.aside.len(), p.art.len());
            writeln!(out, "gain {n} {} of {sizes:?} {took} ms", super::gain(&regions)).unwrap();
            for x in regions {
                let (name, r) = (format!("{:?}", x.kind).to_lowercase(), x.rect);
                let name = if name.starts_with("turned") { "turned" } else { name.as_str() };
                let count = (x.glyphs.len(), x.loose.len(), x.art.len(), x.lines.len(), x.fills.len());
                writeln!(out, "{name} {n} {} {} {} {} {count:?}", r.left, r.top, r.right, r.bottom).unwrap();
            }
        }
        std::fs::write(path("HARD_OUT"), out).unwrap();
    }
}
