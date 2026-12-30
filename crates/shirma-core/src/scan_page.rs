//! From the rows read on a picture of a page to the blocks of ONE Word page of the same size.
//!
//! A row that was recognised stays whole: rows are put next to each other or one under another, their letters are never
//! mixed. Every paragraph knows where its first line must stand, so a mistake of one line does not push the next.

use crate::blocks::{Align, Block, Cell, Color, Edge, Para, Picture, Pitch, Run, Style, Tab, Table};
use crate::ocr::CLEAR;
use crate::pdf::Rect;
use std::sync::OnceLock;

/// A word on the sheet. All measures are in points.
#[derive(Debug, Clone)]
pub(crate) struct Word {
    pub text: String,
    pub left: f32,
    pub right: f32,
    /// How much ink it takes, in square points.
    pub ink: f32,
}

/// A recognised row of words.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub words: Vec<Word>,
    pub base: f32,
    /// Judged by the height of the letters; the width of the words is more exact.
    pub size: f32,
    pub italic: bool,
    pub color: Option<Color>,
    /// A stamp or a pen went over it, so its measures are not to be trusted.
    pub soiled: bool,
    /// Coloured letters inside a stamp.
    pub stamp: bool,
    /// Letters in it are uncertain or missing. The average of a page does not show one wrong digit, so the paragraph
    /// made of the row is shown to a person.
    pub doubt: bool,
}

/// A rule: thickness is zero in one direction.
pub(crate) type Rule = Rect;

/// Everything seen on the sheet.
#[derive(Clone)]
pub(crate) struct Seen {
    pub width: f32,
    pub height: f32,
    pub rows: Vec<Row>,
    pub grids: Vec<Grid>,
    /// Lines of forms and separators.
    pub rules: Vec<Rule>,
    pub cuts: Vec<Picture>,
    /// Places that the rows left out, seen once more and alone.
    pub fields: Vec<Alone>,
}

/// A place of handwriting, or of a word that was not read in its row.
#[derive(Clone)]
pub(crate) struct Alone {
    pub at: Rect,
    /// What it says. Never surely: a pen is read too easily as something else.
    pub text: Option<String>,
    pub pen: bool,
    /// Where the ink of the text is: a place of handwriting may be as long as its line.
    pub ink: Option<[f32; 4]>,
}

/// Stand in a row for words that were not read, one for about every half of the size, until the text form says them in
/// the language of the document.
pub(crate) const HAND: char = '\u{E0F1}';
/// Stands before a word that was read, but is only believed when the other text of the paper says it too.
pub(crate) const GUESS: char = '\u{E0F3}';
pub(crate) const UNREAD: char = '\u{E0F2}';

/// Is there a rule of a table between these two places of a row?
fn walled(seen: &Seen, from: f32, to: f32, y: f32) -> bool {
    let between = |x: &f32| *x > from.min(to) - 2.0 && *x < to.max(from) + 2.0;
    seen.grids
        .iter()
        .any(|g| y > g.top() && y < g.bottom() && g.xs.iter().any(|x| between(x) && g.wall(true, *x, y, y)))
}

/// A row that runs into a stamp takes letters of its rim along: «по звукуА * ЗАР». Only what a stamp explains goes:
/// capitals inside of it beside a star, or stuck to a word in small letters.
fn without_rim(r: &mut Row, rings: &[[i16; 4]]) {
    let y = r.base - 0.3 * r.size;
    let inside = |w: &Word| {
        rings.iter().any(|s| {
            let [left, top, right, bottom] = s.map(f32::from);
            y > top - 3.0 && y < bottom + 3.0 && w.right > left - 3.0 && w.left < right + 3.0
        })
    };
    let star = |w: &Word| !w.text.is_empty() && w.text.chars().all(|c| "*★☆•·✶".contains(c));
    let rim = |w: &Word| inside(w) && w.text.chars().all(|c| c.is_uppercase() || !c.is_alphanumeric());
    let stars: Vec<usize> = (0..r.words.len()).filter(|&i| star(&r.words[i]) && inside(&r.words[i])).collect();
    let mut gone = vec![false; r.words.len()];
    for i in stars {
        gone[i] = true;
        (i + 1..r.words.len()).take_while(|&n| rim(&r.words[n])).for_each(|n| gone[n] = true);
        (0..i).rev().take_while(|&n| rim(&r.words[n])).for_each(|n| gone[n] = true);
    }
    let mut own = gone.into_iter();
    r.words.retain(|_| !own.next().unwrap_or(false));
    for w in r.words.iter_mut().filter(|w| inside(w)) {
        let small = w.text.trim_end_matches(char::is_uppercase);
        let tail = w.text.chars().count() - small.chars().count();
        if (1..4).contains(&tail) && small.chars().count() > 2 && small.ends_with(char::is_lowercase) {
            w.text.truncate(small.len());
        }
    }
}

/// What was seen as the text form needs it: no rows of a stamp, and the words that were not read stand in their rows,
/// so that the rows keep together. `None` when that changes nothing.
pub(crate) fn for_text(seen: &Seen) -> Option<Seen> {
    let mut out = seen.clone();
    out.rows.retain(|r| !r.stamp);
    let rings: Vec<[i16; 4]> = seen.cuts.iter().filter_map(|c| c.what.stamp).collect();
    out.rows.iter_mut().for_each(|r| without_rim(r, &rings));
    out.rows.retain(|r| !r.words.is_empty());
    // Two readings of one place, where a stamp lies over a part of the row: the one that has more letters stays.
    let letters = |r: &Row| r.words.iter().map(|w| w.text.chars().count()).sum::<usize>();
    let rows = out.rows.clone();
    for (i, r) in out.rows.iter_mut().enumerate() {
        let over = |o: &Row, w: &Word| {
            let common = |v: &Word| v.right.min(w.right) - v.left.max(w.left);
            o.words.iter().any(|v| common(v) > 0.5 * (w.right - w.left))
        };
        let better = |(n, o): (usize, &Row)| (letters(o), i) > (letters(&rows[i]), n);
        let near: Vec<&Row> = rows
            .iter()
            .enumerate()
            .filter(|(n, o)| *n != i && (o.base - r.base).abs() < 0.4 * r.size && better((*n, o)))
            .map(|o| o.1)
            .collect();
        r.words.retain(|w| !near.iter().any(|o| over(o, w)));
    }
    out.rows.retain(|r| !r.words.is_empty());
    // The edge of a stamp cuts a row in two: they are one when no more than a space is between them.
    let mut i = 0;
    while i < out.rows.len() {
        let next = |a: &Row, b: &Row| {
            let gap = b.words[0].left - a.words[a.words.len() - 1].right;
            let same = (a.base - b.base).abs() < 0.3 * a.size && (a.size - b.size).abs() < 0.15 * a.size;
            // A value on its line behind «№» or a label is larger than print and has the colour of a pen.
            let (from, to) = (b.words[0].left, b.words[b.words.len() - 1].right);
            let line = |l: &Rule| {
                let level = l.bottom - l.top < 1.0 && (l.top - b.base).abs() < 0.6 * b.size;
                level && l.left < from + a.size && l.right > to - a.size && l.left > a.words[0].left + a.size
            };
            let value = (a.base - b.base).abs() < 0.45 * a.size
                && (-0.3 * a.size..3.5 * a.size).contains(&gap)
                && (seen.rules.iter().any(line) || a.words[a.words.len() - 1].text.ends_with('№'));
            let torn = same && a.color == b.color && (-0.9 * a.size..0.55 * a.size).contains(&gap);
            (torn || value) && !walled(seen, a.words[a.words.len() - 1].right, from, a.base - 0.3 * a.size)
        };
        let Some(n) = (0..out.rows.len()).find(|n| *n != i && next(&out.rows[i], &out.rows[*n])) else {
            i += 1;
            continue;
        };
        let mut more = out.rows.remove(n);
        let i_now = if n < i { i - 1 } else { i };
        // Without a line under it a value far behind «№» would be taken for a column.
        let end = out.rows[i_now].words.last().map(|w| (w.right, w.text.ends_with('№')));
        if let (Some((end, true)), Some(from)) = (end, more.words.first().map(|w| w.left)) {
            let off = (from - end - 0.3 * out.rows[i_now].size).max(0.0);
            more.words.iter_mut().for_each(|w| (w.left, w.right) = (w.left - off, w.right - off));
        }
        out.rows[i_now].words.extend(more.words);
        out.rows[i_now].doubt |= more.doubt;
        i = i_now;
    }
    let joined = out.rows.len() < seen.rows.iter().filter(|r| !r.stamp).count();
    let count = |rows: &[Row]| rows.iter().map(|r| r.words.len()).sum::<usize>();
    let mut changed = joined || count(&out.rows) < count(&seen.rows);
    let mut put = |rows: &mut Vec<Row>, at: Rect, mark: char| {
        let (middle_x, middle) = (at.left.midpoint(at.right), at.top.midpoint(at.bottom));
        let away = |r: &Row| {
            let (left, right) = (r.words.first()?.left, r.words.last()?.right);
            let level = middle < r.base + 0.1 * r.size && middle > r.base - 0.85 * r.size;
            // Higher strokes may be a signature.
            let word = at.bottom - at.top < 1.7 * r.size && at.right - at.left > 0.4 * r.size;
            let away = (at.left - right).max(left - at.right).max(0.0);
            let (from, to) = if at.left > right { (right, at.left) } else { (at.right, left) };
            let word = word && !walled(seen, from, to, middle);
            (level && word && away < 12.0 * r.size).then_some(away)
        };
        let row = rows.iter_mut().filter_map(|r| Some((away(r)?, r))).min_by(|a, b| a.0.total_cmp(&b.0));
        let same = |a: &Rect| {
            let off = |x: f32, y: f32| (x - y).abs() < 1.5;
            off(a.left, at.left) && off(a.right, at.right) && off(a.top, at.top) && off(a.bottom, at.bottom)
        };
        let alone = seen.fields.iter().find(|f| same(&f.at));
        let Some((_, r)) = row else {
            // A row of its own that was read only when it was seen alone.
            let Some(text) = alone.and_then(|a| a.text.as_deref()) else { return false };
            let ink = alone.and_then(|a| a.ink);
            let at = ink.map_or(at, |[left, top, right, bottom]| Rect { left, top, right, bottom });
            // A signature may look like a few letters.
            let line = |l: &Rule| {
                l.bottom - l.top < 1.0
                    && l.left < at.right
                    && l.right > at.left
                    && (at.top..at.bottom + 4.0).contains(&l.top)
            };
            let cell = seen.grids.iter().any(|g| g.holds(middle_x, middle));
            let least = if cell {
                1
            } else if seen.rules.iter().any(line) {
                6
            } else {
                4
            };
            // The head of the column with the numbers is «№» and nothing else.
            if text.chars().filter(|c| c.is_alphanumeric()).count() < least && !(cell && text == "№") {
                return false;
            }
            let (high, step) = (at.bottom - at.top, (at.right - at.left) / text.chars().count().max(1) as f32);
            let mut left = at.left;
            let mut words = Vec::new();
            // Alone nothing says how high the letters are: in a title they are capitals.
            let mut usual: Vec<f32> = rows.iter().map(|r| r.size).collect();
            usual.sort_by(f32::total_cmp);
            let title = !cell && usual.get(usual.len() / 2).is_some_and(|u| 0.8 * high > 1.5 * u);
            let text = if title && !text.contains(' ') { text.to_uppercase() } else { text.to_string() };
            for w in text.split(' ') {
                let right = left + step * w.chars().count() as f32;
                words.push(Word { text: format!("{GUESS}{w}"), left, right, ink: 0.1 * high * (right - left) });
                left = right + step;
            }
            let row = Row {
                words,
                base: at.bottom - 0.25 * high,
                size: (0.8 * high).clamp(7.0, 20.0),
                italic: false,
                color: None,
                soiled: false,
                stamp: false,
                doubt: false,
            };
            rows.push(row);
            changed = true;
            return true;
        };
        // Nothing may lie over a word that was read.
        let used = |w: &Word| w.left < at.right - 0.3 * r.size && w.right > at.left + 0.3 * r.size;
        if let Some(w) = r.words.iter().find(|w| used(w)) {
            // Two pictures may hold a piece of the same word.
            return w.text.contains([HAND, UNREAD]);
        }
        // Strokes on a line to sign on are left to the text form.
        let side = |after: bool| {
            let level = seen.rows.iter().filter(|o| !o.stamp && (o.base - r.base).abs() < 0.6 * r.size);
            let mut own: Vec<&Word> = level.flat_map(|o| &o.words).filter(|w| (w.left > middle_x) == after).collect();
            own.sort_by(|a, b| a.left.total_cmp(&b.left));
            own.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
        };
        let on_line = seen.rules.iter().any(|l| {
            let flat = l.bottom - l.top < 1.0 && (l.top - r.base).abs() < 0.6 * r.size;
            flat && l.left < at.right && l.right > at.left
        });
        let (before, after) = (side(false), side(true));
        // The line itself may be hidden under a stamp.
        let signed = crate::plain::may_sign(&before, &after);
        if signed && (on_line || crate::plain::may_sign(&before, "") && !after.is_empty()) {
            return false;
        }
        // What stands on a line in a form was written there.
        let mark = if on_line || alone.is_some_and(|a| a.pen) { HAND } else { mark };
        let n = ((at.right - at.left) / (0.5 * r.size)).round().max(1.0);
        let usual = |w: &Word| w.ink / (w.right - w.left).max(1.0);
        let ink = r.words.iter().map(usual).sum::<f32>() / r.words.len() as f32 * (at.right - at.left);
        let place = r.words.iter().position(|w| w.left > at.left).unwrap_or(r.words.len());
        let text = match alone.and_then(|a| a.text.as_deref()) {
            Some(text) => text.split_whitespace().map(|w| format!("{GUESS}{w}")).collect::<Vec<_>>().join(" "),
            None => {
                r.doubt = true;
                std::iter::repeat_n(mark, n as usize).collect()
            }
        };
        r.words.insert(place, Word { text, left: at.left, right: at.right, ink });
        changed = true;
        true
    };
    let rect = |a: &[i16; 4]| {
        let [left, top, right, bottom] = a.map(f32::from);
        Rect { left, top, right, bottom }
    };
    let rows = &mut out.rows;
    out.cuts.retain_mut(|c| {
        c.what.lost.retain(|a| !put(rows, rect(a), UNREAD));
        c.what.hand.retain(|a| !put(rows, rect(a), HAND));
        let mark = match c.what.kind {
            crate::blocks::Shows::Hand => HAND,
            crate::blocks::Shows::Unread => UNREAD,
            _ => return true,
        };
        let crate::blocks::Place::OnPage { left, top, .. } = c.place else { return true };
        !put(rows, Rect { left, top, right: left + c.width, bottom: top + c.height }, mark)
    });
    changed.then_some(out)
}

/// Two halves in two languages, side by side: each is laid out alone, however close their rows come to each other.
/// Lists of labels and values look the same on the sheet, so only the languages decide.
pub(crate) fn spread(seen: &Seen) -> Option<(Vec<Block>, [f32; 4])> {
    let mut rows: Vec<&Row> = seen.rows.iter().filter(|r| !r.words.is_empty()).collect();
    rows.sort_by(|a, b| a.base.total_cmp(&b.base));
    // The longest run of rows that no word crosses.
    let mut best: Option<(usize, f32, f32, usize, usize)> = None;
    let steps = (0.3 * seen.width / 2.0) as usize;
    for x in (0..steps).map(|i| 0.35 * seen.width + 2.0 * i as f32) {
        let free = |r: &&Row| {
            let before = r.words.iter().map(|w| w.right).filter(|v| *v < x + 1.0).fold(f32::MIN, f32::max);
            let after = r.words.iter().map(|w| w.left).filter(|v| *v > x - 1.0).fold(f32::MAX, f32::min);
            // A line to sign on that goes on from the left words into the right half: a row that both halves share.
            let shared = |l: &Rule| {
                let level = l.bottom - l.top < 1.0 && (l.top - r.base).abs() < 0.6 * r.size;
                level && l.right > x && l.left > before - 2.0 && l.left < before + 2.0 * r.size
            };
            if seen.rules.iter().any(shared) {
                return false;
            }
            // Between two words of one row the room is narrower.
            !r.words.iter().any(|w| w.left < x + 1.0 && w.right > x - 1.0) && after - before > 0.6 * r.size
        };
        let mut from = 0;
        // A line across the sheet ends the columns.
        let crossed = |a: &Row, b: &Row| {
            let flat =
                |l: &&Rule| l.bottom - l.top < 1.0 && l.left < x - 0.1 * seen.width && l.right > x + 0.1 * seen.width;
            seen.rules.iter().filter(flat).any(|l| l.top > a.base && l.top < b.base)
        };
        for run in rows.chunk_by(|a, b| free(a) == free(b) && !crossed(a, b)) {
            let to = from + run.len();
            if free(&run[0]) {
                // Of all free places the middle of the widest one.
                let words = run.iter().flat_map(|r| &r.words);
                let room = words.map(|w| (w.left - x).max(x - w.right)).fold(f32::MAX, f32::min);
                if best.is_none_or(|b| (run.len(), room) > (b.0, b.1)) {
                    best = Some((run.len(), room, x, from, to));
                }
            }
            from = to;
        }
    }
    let (_, _, x, from, to) = best?;
    let (top, bottom) = (rows[from].base - rows[from].size, rows[to - 1].base + 0.1 * rows[to - 1].size);
    let text = |right: bool| {
        let words = rows[from..to].iter().flat_map(|r| &r.words).filter(|w| (w.left > x) == right);
        words.map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    };
    let count = |right: bool| rows[from..to].iter().filter(|r| r.words.iter().any(|w| (w.left > x) == right)).count();
    let langs = (crate::twice::tongue(&text(false))?, crate::twice::tongue(&text(true))?);
    // A few labels say too little about their language.
    let words = |right: bool| text(right).split_whitespace().count();
    if langs.0 == langs.1 || count(false).min(count(true)) < 5 || words(false).min(words(true)) < 12 {
        return None;
    }
    // A frame around both halves has no rules between its rows, a table has.
    let grid = |g: &Grid| {
        let table = g.ys.len() > 3 && g.bottom() > top;
        g.xs[0] < x && g.right() > x && g.top() < bottom && (g.top() > top || table)
    };
    if seen.grids.iter().any(grid) {
        return None;
    }
    let part = |own: &dyn Fn(f32, f32) -> bool| {
        let words = |r: &Row| {
            let middle = r.base - 0.3 * r.size;
            let words = r.words.iter().filter(|w| own(w.left.midpoint(w.right), middle)).cloned().collect();
            Row { words, ..r.clone() }
        };
        Seen {
            rows: seen.rows.iter().map(words).filter(|r| !r.words.is_empty()).collect(),
            grids: seen.grids.iter().filter(|g| own(g.xs[0] + 1.0, g.top() + 1.0)).cloned().collect(),
            rules: seen.rules.iter().filter(|r| own(r.left.midpoint(r.right), r.top - 3.0)).copied().collect(),
            cuts: Vec::new(),
            fields: Vec::new(),
            ..*seen
        }
    };
    let above = page(part(&|_, y| y < top)).0;
    let below = page(part(&|_, y| y > bottom)).0;
    // Each half is a sheet of its own, so that a line in its middle is seen to be centred.
    let half = |right: bool| {
        let mut own = part(&|px, y| (px > x) == right && y >= top && y <= bottom);
        let shift = if right { x } else { 0.0 };
        own.width = if right { seen.width - x } else { x };
        own.rows
            .iter_mut()
            .flat_map(|r| &mut r.words)
            .for_each(|w| (w.left, w.right) = (w.left - shift, w.right - shift));
        own.rules
            .iter_mut()
            .for_each(|r| (r.left, r.right) = ((r.left - shift).max(0.0), (r.right - shift).min(own.width)));
        own.grids.iter_mut().for_each(|g| g.shift(-shift));
        let mut blocks = page(own).0;
        moved(&mut blocks, shift, 0.0);
        Cell { span: 1, blocks, ..Cell::default() }
    };
    let table = Table {
        widths: vec![x, seen.width - x],
        rows: vec![vec![half(false), half(true)]],
        heights: vec![bottom - top],
        ..Table::default()
    };
    // Pictures and margins are those of the whole sheet.
    let (all, margins) = page(seen.clone());
    let mut out: Vec<Block> = all.into_iter().filter(|b| matches!(b, Block::Picture(_))).collect();
    out.extend(above);
    out.push(Block::Table(table));
    out.extend(below);
    Some((out, margins))
}

const SERIF: &str = "Times New Roman";
const CLEAN: &str = "Arial";
/// Where the letters stand in a line of an exact height, as Word does it.
const FOOT: f32 = 0.8;

// -------------------------------------------------------------------- letters

/// Widths of a letter in thousandths of its size: upright, slanted, bold; its ink: upright, bold; its widths without
/// serifs: upright and slanted, bold.
type Shape = [f32; 7];

fn shape(c: char) -> Shape {
    static SHAPES: OnceLock<std::collections::HashMap<char, Shape>> = OnceLock::new();
    let shapes = SHAPES.get_or_init(|| {
        let line = |l: &str| {
            let mut parts = l.split(' ');
            let c = parts.next()?.chars().next()?;
            let n: Vec<f32> = parts.filter_map(|p| p.parse().ok()).collect();
            Some((c, [*n.first()?, *n.get(1)?, *n.get(2)?, *n.get(4)?, *n.get(5)?, *n.get(3)?, *n.get(6)?]))
        };
        include_str!("letters.txt").lines().filter_map(line).collect()
    });
    shapes.get(&c).copied().unwrap_or(if c == ' ' {
        [250.0, 250.0, 250.0, 0.0, 0.0, 278.0, 278.0]
    } else {
        [500.0, 500.0, 530.0, 800.0, 1150.0, 556.0, 590.0]
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Look {
    size: f32,
    bold: bool,
    italic: bool,
    /// Without serifs.
    clean: bool,
    color: Option<Color>,
}

/// Which widths of `Shape` belong to such letters.
fn face(bold: bool, italic: bool, clean: bool) -> usize {
    match (clean, bold) {
        (false, false) => usize::from(italic),
        (false, true) => 2,
        (true, false) => 5,
        (true, true) => 6,
    }
}

impl Look {
    fn width(&self, text: &str) -> f32 {
        let face = face(self.bold, self.italic, self.clean);
        text.chars().map(|c| shape(c)[face]).sum::<f32>() * self.size / 1000.0
    }
}

#[derive(Debug, Clone)]
struct Piece {
    text: String,
    left: f32,
    right: f32,
    look: Look,
}

/// Words that stand on one line of the sheet.
#[derive(Debug, Clone)]
struct Line {
    pieces: Vec<Piece>,
    base: f32,
    size: f32,
    /// Rules of a form that belong to this line.
    fields: Vec<(f32, f32)>,
    doubt: bool,
}

impl Line {
    fn left(&self) -> f32 {
        let field = self.fields.iter().map(|f| f.0).fold(f32::MAX, f32::min);
        self.pieces.first().map_or(f32::MAX, |p| p.left).min(field)
    }
    fn right(&self) -> f32 {
        let field = self.fields.iter().map(|f| f.1).fold(0.0, f32::max);
        self.pieces.iter().map(|p| p.right).fold(field, f32::max)
    }
    fn text(&self) -> String {
        self.pieces.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ")
    }
    fn gaps(&self) -> impl Iterator<Item = f32> + '_ {
        self.pieces.windows(2).map(|w| w[1].left - w[0].right)
    }
    /// In a stretched line every space is wide: such a gap must differ from the others.
    fn wide(&self, gap: f32) -> bool {
        let usual = if self.pieces.len() > 4 { median(self.gaps().map(|g| (g, 1.0)).collect()) } else { None };
        gap > (1.9 * self.size).max(14.0).max(usual.unwrap_or(0.0) * 3.0)
    }
    /// A gap too wide for a space between words.
    fn split(&self) -> bool {
        self.gaps().any(|g| self.wide(g))
    }
    fn plain(&self) -> bool {
        self.fields.is_empty() && !self.split() && !self.pieces.is_empty()
    }
}

fn median(values: Vec<(f32, f32)>) -> Option<f32> {
    quantile(values, 0.5)
}

/// Of pairs of a value and its weight.
fn quantile(mut values: Vec<(f32, f32)>, share: f32) -> Option<f32> {
    values.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = values.iter().map(|v| v.1).sum::<f32>() * share;
    let mut sum = 0.0;
    values
        .into_iter()
        .find(|v| {
            sum += v.1;
            sum >= half
        })
        .map(|v| v.0)
}

/// Size and weight of every word: the same for all words that look the same.
fn looks(rows: &[Row]) -> Vec<Vec<Look>> {
    let sum = |w: &Word, n: usize| w.text.chars().map(|c| shape(c)[n]).sum::<f32>();
    // The outer edges of letters are nearer to each other than the places the letters take.
    let own = |w: &Word, n: usize| (w.right - w.left) / ((sum(w, n) - 45.0).max(120.0) / 1000.0);
    let by_width = |r: &Row, n: usize| {
        let good = r.words.iter().filter(|w| w.text.chars().count() > 2);
        median(good.map(|w| (own(w, n), w.text.chars().count() as f32)).collect())
            // A slip in the edges of a short word must not make it twice as large.
            .map(|s| s.clamp(r.size * 0.4, r.size * 1.35))
            .unwrap_or(r.size)
    };
    // In the right font all words of a row turn out to be of one size.
    let uneven = |r: &Row, n: usize| {
        let good = r.words.iter().filter(|w| w.text.chars().count() > 1);
        let sizes: Vec<(f32, f32)> = good.map(|w| (own(w, n).max(0.1).ln(), w.text.chars().count() as f32)).collect();
        let middle = median(sizes.clone()).unwrap_or(0.0);
        sizes.iter().map(|s| (s.0 - middle).abs().min(0.3) * s.1).sum::<f32>()
    };
    let several = || rows.iter().filter(|r| !r.italic && r.words.len() > 2);
    let fit = |a: usize, b: usize| several().map(|r| uneven(r, a).min(uneven(r, b))).sum::<f32>();
    let clean = several().count() > 0 && fit(5, 6) < 0.8 * fit(0, 2);
    let density = |w: &Word, size: f32, n: usize| w.ink / (size * size * sum(w, n).max(1.0) / 10000.0);
    let normal: Vec<(f32, f32, f32)> = rows
        .iter()
        .filter(|r| r.color.is_none())
        .flat_map(|r| {
            let size = by_width(r, face(false, r.italic, clean));
            r.words
                .iter()
                .filter(|w| w.text.chars().count() > 3)
                .map(move |w| (size, density(w, size, 3), w.text.chars().count() as f32))
        })
        .collect();
    let mut out: Vec<Vec<Look>> = Vec::new();
    for r in rows {
        let (plain, heavy) = (by_width(r, face(false, r.italic, clean)), by_width(r, face(true, r.italic, clean)));
        // Small print is paler in a scan, so a word is compared with words of about its size.
        let near = |reach: f32| {
            let same = normal.iter().filter(|n| (n.0 / plain - 1.0).abs() < reach).map(|n| (n.1, n.2));
            let same: Vec<(f32, f32)> = same.collect();
            // Bold headings are in the count too, so the usual weight is looked for a little below the middle.
            (same.iter().map(|s| s.1).sum::<f32>() > 60.0).then(|| quantile(same, 0.4)).flatten()
        };
        let usual =
            near(0.2).or_else(|| near(0.5)).or_else(|| quantile(normal.iter().map(|n| (n.1, n.2)).collect(), 0.4));
        let bold: Vec<f32> = r
            .words
            .iter()
            .map(|w| {
                let Some(usual) = usual else { return 0.0 };
                let (thin, thick) = (density(w, plain, 3) / usual, density(w, heavy, 4) / usual);
                (thin - 1.0).abs() - (thick - 1.0).abs()
            })
            .collect();
        // One word alone is measured badly: it follows the row unless a whole group of words differs.
        let long: Vec<f32> = r.words.iter().map(|w| w.text.chars().count() as f32).collect();
        let mean = |from: usize, to: usize| {
            bold[from..to].iter().zip(&long[from..to]).map(|(b, l)| b * l).sum::<f32>()
                / long[from..to].iter().sum::<f32>().max(1.0)
        };
        let n = r.words.len();
        // A few letters say little, and nobody writes bold with a pen.
        let letters: f32 = long.iter().sum();
        let capitals = !r.words.iter().any(|w| w.text.contains(char::is_lowercase));
        let least = if letters < 5.0 || r.soiled {
            0.3
        } else if capitals {
            0.12
        } else if letters < 11.0 {
            0.2
        } else {
            0.08
        };
        let pen = r.color.is_some_and(|c| c[2] > c[0].saturating_add(12));
        let all = !pen && mean(0, n) > least;
        let mut own = vec![all; n];
        // «Bold label: ordinary text»: the best place to cut the row in two.
        let cut = (1..n)
            .map(|i| (i, mean(0, i) - mean(i, n)))
            .filter(|(i, _)| long[..*i].iter().sum::<f32>() > 5.0 && long[*i..].iter().sum::<f32>() > 5.0)
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
        if let Some((i, d)) = cut.filter(|_| !pen)
            && d.abs() > if r.words[i - 1].text.ends_with([':', '.', ',', ')']) { 0.25 } else { 0.45 }
            && !r.soiled
            && !r.italic
            && (mean(0, i) > 0.08) != (mean(i, n) > 0.08)
            && mean(0, i).abs().min(mean(i, n).abs()) > 0.08
        {
            own[..i].fill(d > 0.0);
            own[i..].fill(d < 0.0);
        }
        let size = if all { heavy } else { plain };
        out.push(own.into_iter().map(|bold| Look { size, bold, italic: r.italic, clean, color: r.color }).collect());
    }
    even(rows, &mut out);
    out
}

/// A document has a few sizes of letters, a measurement has many.
fn even(rows: &[Row], looks: &mut [Vec<Look>]) {
    let measured: Vec<(usize, f32, f32)> = rows
        .iter()
        .zip(looks.iter())
        .enumerate()
        .filter_map(|(i, (r, l))| {
            let long: usize = r.words.iter().map(|w| w.text.chars().count()).sum();
            Some((i, l.first()?.size, long as f32))
        })
        .collect();
    let mut sizes: Vec<f32> = Vec::new();
    let nearest = |sizes: &[f32], size: f32, reach: f32| {
        let known = sizes.iter().copied().filter(|s| (s / size - 1.0).abs() < reach);
        known.min_by(|a, b| (a - size).abs().total_cmp(&(b - size).abs()))
    };
    let half = |v: f32| ((v * 2.0).round() / 2.0).clamp(4.0, 90.0);
    let mut long: Vec<(usize, f32)> = Vec::new();
    let (mut left, short): (Vec<_>, Vec<_>) =
        measured.into_iter().partition(|l| l.2 > 5.0 && !(rows[l.0].soiled && l.2 < 26.0));
    while !left.is_empty() {
        let near = |a: f32, b: f32| (a / b - 1.0).abs() < 0.085;
        let weight = |s: f32| left.iter().filter(|l| near(l.1, s)).map(|l| l.2).sum::<f32>();
        let Some(best) = left.iter().map(|l| l.1).max_by(|a, b| weight(*a).total_cmp(&weight(*b))) else { break };
        let (own, rest): (Vec<_>, Vec<_>) = left.iter().copied().partition(|l| near(l.1, best));
        let size = half(median(own.iter().map(|l| (l.1, l.2)).collect()).unwrap_or(best));
        // One short row does not make a size of its own.
        let few = own.iter().map(|l| l.2).sum::<f32>() < 16.0;
        let size = if few { nearest(&sizes, size, 0.2).unwrap_or(size) } else { size };
        // 11.5 next to a page of 12 is a mistake of measuring.
        let size = nearest(&sizes, size, 0.075).unwrap_or(size);
        if !sizes.contains(&size) {
            sizes.push(size);
        }
        long.extend(own.iter().map(|l| (l.0, size)));
        left = rest;
    }
    for (i, size) in &long {
        looks[*i].iter_mut().for_each(|w| w.size = *size);
    }
    // «No.», «36»: too few letters to measure, so they are like the text beside or above them.
    for l in short {
        let r = &rows[l.0];
        let x = |r: &Row| r.words[0].left.midpoint(r.words[r.words.len() - 1].right);
        let far = |o: &Row| {
            let down = (o.base - r.base).abs();
            (x(o) - x(r)).abs() * 0.2 + if down < 0.4 * r.size { 0.0 } else { down * 2.0 }
        };
        let near = long
            .iter()
            .filter(|&&(i, size)| {
                !rows[i].words.is_empty()
                    && (size / l.1 - 1.0).abs()
                        < if r.soiled || (rows[i].base - r.base).abs() < 0.5 * size { 0.85 } else { 0.4 }
                    && far(&rows[i]) < 150.0
            })
            .min_by(|a, b| {
                let unlike = |c: &(usize, f32)| far(&rows[c.0]) + 80.0 * (c.1 / l.1).ln().abs();
                unlike(a).total_cmp(&unlike(b))
            })
            .map(|l| l.1);
        let usual = sizes.first().copied().filter(|_| r.soiled);
        let size = near.or_else(|| nearest(&sizes, l.1, 0.35)).or(usual).unwrap_or(half(l.1));
        looks[l.0].iter_mut().for_each(|w| w.size = size);
    }
    // What is written into a line is not larger than the line.
    for i in 0..rows.len() {
        let (r, Some(own)) = (&rows[i], looks[i].first().map(|l| l.size)) else { continue };
        if !r.italic || r.words.iter().map(|w| w.text.chars().count()).sum::<usize>() > 14 {
            continue;
        }
        let beside = (0..rows.len())
            .filter(|&n| !rows[n].italic && (rows[n].base - r.base).abs() < 0.4 * own)
            .max_by_key(|&n| rows[n].words.iter().map(|w| w.text.chars().count()).sum::<usize>())
            .and_then(|n| looks[n].first().map(|l| l.size))
            .unwrap_or(0.0);
        let most = if beside > 0.0 { beside } else { sizes.first().copied().unwrap_or(own) };
        if own > most {
            looks[i].iter_mut().for_each(|w| w.size = most);
        }
    }
    // «Пол:», «20 23 г.»: a short piece of a line is as large as the longest one.
    let count = |r: &Row| r.words.iter().map(|w| w.text.chars().count()).sum::<usize>();
    for i in 0..rows.len() {
        let (r, Some(own)) = (&rows[i], looks[i].first().map(|l| l.size)) else { continue };
        if r.italic || count(r) > 6 {
            continue;
        }
        let near = |o: &Row| {
            let gap = (o.words[0].left - r.words[r.words.len() - 1].right)
                .max(r.words[0].left - o.words[o.words.len() - 1].right);
            !o.italic && count(o) > 6 && (o.base - r.base).abs() < 0.3 * own && gap < 200.0
        };
        let longest = (0..rows.len()).filter(|&n| n != i && !rows[n].words.is_empty() && near(&rows[n]));
        let size = longest.max_by_key(|&n| count(&rows[n])).and_then(|n| looks[n].first().map(|l| l.size));
        if let Some(size) = size.filter(|s| (0.7..1.4).contains(&(own / s))) {
            looks[i].iter_mut().for_each(|w| w.size = size);
        }
    }
    // A heading of one word looks like the heading under or above it when their letters are of one height.
    let heading = |r: &Row| !r.words.iter().any(|w| w.text.contains(char::is_lowercase));
    let middle = |r: &Row| r.words[0].left.midpoint(r.words[r.words.len() - 1].right);
    for i in 0..rows.len() {
        let r = &rows[i];
        if r.words.len() != 1 || r.words[0].text.chars().count() < 4 || !heading(r) || r.soiled {
            continue;
        }
        let alike = |o: &Row| {
            o.words.len() > 1
                && heading(o)
                && (middle(o) - middle(r)).abs() < 12.0
                && (o.base - r.base).abs() < 3.0 * r.size
                && (o.size / r.size - 1.0).abs() < 0.12
        };
        let other = (0..rows.len()).find(|&n| n != i && !rows[n].words.is_empty() && alike(&rows[n]));
        if let Some(l) = other.and_then(|n| looks[n].first().copied()) {
            looks[i].iter_mut().for_each(|w| (w.size, w.bold) = (l.size, l.bold));
        }
    }
    // Pieces of one line that stand close to each other are of one size: that of the longest.
    let long = |r: &Row| r.words.iter().map(|w| w.text.chars().count()).sum::<usize>();
    for i in 0..rows.len() {
        let (r, Some(own)) = (&rows[i], looks[i].first().map(|l| l.size)) else { continue };
        let beside = |o: &Row| {
            let gap = (o.words[0].left - r.words[r.words.len() - 1].right)
                .max(r.words[0].left - o.words[o.words.len() - 1].right);
            (o.base - r.base).abs() < 0.3 * own && gap < 2.5 * own && o.italic == r.italic && long(o) > long(r)
        };
        let size = (0..rows.len())
            .filter(|&n| n != i && !rows[n].words.is_empty() && beside(&rows[n]))
            .max_by_key(|&n| long(&rows[n]))
            .and_then(|n| looks[n].first().map(|l| l.size));
        if let Some(size) = size.filter(|s| (own / s - 1.0).abs() > 0.1) {
            looks[i].iter_mut().for_each(|w| w.size = size);
        }
    }
}

// ---------------------------------------------------------------------- lines

fn lines(rows: &[Known], rules: &[Rule]) -> Vec<Line> {
    let mut order: Vec<Line> = rows
        .iter()
        .map(|(r, looks)| Line {
            pieces: r
                .words
                .iter()
                .zip(looks)
                .map(|(w, look)| Piece { text: w.text.clone(), left: w.left, right: w.right, look: *look })
                .collect(),
            base: r.base,
            size: looks.first().map_or(r.size, |l| l.size),
            fields: Vec::new(),
            doubt: r.doubt,
        })
        .collect();
    order.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut out: Vec<Line> = Vec::new();
    for l in order {
        // Next to each other: the same height, and the rows do not run over one another.
        let mate = out.iter_mut().rev().take(6).find(|o| {
            let over = o.right().min(l.right()) - o.left().max(l.left());
            let crossed = o.pieces.iter().any(|p| p.left < l.right() - 1.5 && p.right > l.left() + 1.5);
            (o.base - l.base).abs() < 0.36 * o.size.min(l.size) && (over < 2.0 || !crossed)
        });
        match mate {
            Some(o) => {
                // The longer part tells where the line stands.
                if l.pieces.len() > o.pieces.len() {
                    o.base = l.base;
                }
                o.size = o.size.max(l.size);
                o.doubt |= l.doubt;
                o.pieces.extend(l.pieces);
                o.pieces.sort_by(|a, b| a.left.total_cmp(&b.left));
            }
            None => out.push(l),
        }
    }
    let usual = median(out.iter().map(|l| (l.size, 1.0)).collect()).unwrap_or(11.0);
    let mut alone: Vec<Line> = Vec::new();
    for r in rules {
        let fits = |l: &&mut Line| (-0.12 * l.size..0.48 * l.size + 1.0).contains(&(r.top - l.base));
        let best = out.iter_mut().filter(fits).min_by(|a, b| {
            // A line that the rule touches is meant before one far to the side.
            let far =
                |l: &Line| (l.left() - r.right).max(r.left - l.right()).max(0.0) * 0.02 + (r.top - l.base - 2.0).abs();
            far(a).total_cmp(&far(b))
        });
        match best {
            Some(l) => l.fields.push((r.left, r.right)),
            None => match alone.iter_mut().find(|l| (l.base + 2.0 - r.top).abs() < 2.5) {
                Some(l) => l.fields.push((r.left, r.right)),
                None => alone.push(Line {
                    pieces: Vec::new(),
                    base: r.top - 2.0,
                    size: usual,
                    fields: vec![(r.left, r.right)],
                    doubt: false,
                }),
            },
        }
    }
    out.extend(alone);
    for l in &mut out {
        l.fields.sort_by(|a, b| a.0.total_cmp(&b.0));
        l.fields.dedup_by(|b, a| {
            let same = b.0 <= a.1 + 3.0;
            if same {
                a.1 = a.1.max(b.1);
            }
            same
        });
    }
    out.sort_by(|a, b| a.base.total_cmp(&b.base));
    out
}

// --------------------------------------------------------------------- tables

/// A table with rules: the places of its borders.
#[derive(Debug, Clone)]
pub(crate) struct Grid {
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
    pub lines: Vec<Rule>,
    /// There are only rules between the rows; the columns are known by the text.
    pub open: bool,
    /// The ground of each of `cells`; empty when nothing is painted.
    pub shades: Vec<Option<Color>>,
    /// Pictures that are all there is in their cell, each with a point of the sheet inside that cell.
    pub pictures: Vec<((f32, f32), Picture)>,
}

/// Row and column of a cell, or how many columns and rows it takes.
type Place = (usize, usize);

const TOUCH: f32 = 3.5;

fn cluster(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    let mut out: Vec<(f32, f32)> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some((sum, n)) if v - *sum / *n <= TOUCH => {
                *sum += v;
                *n += 1.0;
            }
            _ => out.push((v, 1.0)),
        }
    }
    out.into_iter().map(|(sum, n)| sum / n).collect()
}

/// Tables made of connected rules, and the horizontal rules left on their own.
///
/// A scan is full of false strokes, so a table must prove itself: every vertical rule stands between two horizontal
/// ones, and there are at least two columns or two rows. A vertical stroke without a table is nobody's.
pub(crate) fn grids(rules: &[Rule], sheet: (f32, f32)) -> (Vec<Grid>, Vec<Rule>) {
    let mut flat = joined(rules.iter().filter(|r| r.right > r.left).copied().collect(), true);
    let mut down = joined(rules.iter().filter(|r| r.bottom > r.top).copied().collect(), false);
    let meets = |v: &Rule, h: &Rule| {
        v.left >= h.left - TOUCH && v.left <= h.right + TOUCH && h.top >= v.top - TOUCH && h.top <= v.bottom + TOUCH
    };
    // A rule holds on to the table at both ends, otherwise it is a letter, a crease or the edge of the sheet.
    loop {
        let before = down.len();
        down.retain(|v| {
            let ends = |y: f32| flat.iter().any(|h| meets(v, h) && (h.top - y).abs() <= TOUCH * 1.5);
            let inside = flat.iter().filter(|h| meets(v, h)).count();
            inside >= 2 && (ends(v.top) || ends(v.bottom))
        });
        if down.len() == before {
            break;
        }
    }
    let mut out = Vec::new();
    let mut taken = vec![false; flat.len()];
    let mut used = vec![false; down.len()];
    for start in 0..down.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut own = vec![start];
        let mut across: Vec<usize> = Vec::new();
        let mut next = 0;
        while next < own.len() {
            let v = down[own[next]];
            next += 1;
            for (i, h) in flat.iter().enumerate() {
                if !across.contains(&i) && meets(&v, h) {
                    across.push(i);
                    for (j, w) in down.iter().enumerate() {
                        if !used[j] && meets(w, h) {
                            used[j] = true;
                            own.push(j);
                        }
                    }
                }
            }
        }
        let xs = cluster(own.iter().map(|&i| down[i].left).collect());
        // A rule that only passes by, like an underline that touches the border, is not a row.
        across.retain(|&i| own.iter().filter(|&&v| meets(&down[v], &flat[i])).count() >= 2);
        let ys = cluster(across.iter().map(|&i| flat[i].top).collect());
        let (wide, high) = (xs.last().unwrap_or(&0.0) - xs[0], ys.last().zip(ys.first()).map_or(0.0, |(a, b)| a - b));
        if xs.len() < 2 || ys.len() < 2 || wide < 40.0 || high < 9.0 || xs.len() + ys.len() < 5 && high < 24.0 {
            continue;
        }
        across.iter().for_each(|&i| taken[i] = true);
        // A frame around the whole sheet is a decoration: it stays a picture under the text.
        if xs.len() == 2 && wide > sheet.0 * 0.6 && high > sheet.1 * 0.6 {
            continue;
        }
        let mut lines: Vec<Rule> = own.iter().map(|&i| down[i]).collect();
        lines.extend(across.iter().map(|&i| flat[i]));
        out.push(Grid { xs, ys, lines, open: false, shades: vec![], pictures: vec![] });
    }
    let mut loose: Vec<Rule> = Vec::new();
    for (h, taken) in flat.drain(..).zip(taken) {
        let inside = |g: &Grid| {
            h.top > g.top() && h.top < g.bottom() && h.left >= g.xs[0] - TOUCH && h.right <= g.right() + TOUCH
        };
        // A short stroke that only crosses a table comes from a stamp.
        // So is a piece of such a frame.
        let frame = h.right - h.left > 0.6 * sheet.0 && (h.top < 32.0 || h.top > sheet.1 - 32.0);
        if !taken && !frame && (h.right - h.left > 22.0 || out.iter().any(inside)) {
            loose.push(h);
        }
    }
    out.sort_by(|a, b| a.top().total_cmp(&b.top()));
    // A frame around tables: its content is laid out as if it were not there, only the inner tables stay.
    let mut kept: Vec<Grid> = Vec::new();
    for g in out {
        match kept.last_mut() {
            Some(k) if g.top() < k.bottom() - TOUCH && g.xs[0] < k.right() && g.right() > k.xs[0] => {
                if (g.right() - g.xs[0]) * (g.bottom() - g.top()) > (k.right() - k.xs[0]) * (k.bottom() - k.top()) {
                    *k = g;
                }
            }
            _ => kept.push(g),
        }
    }
    (kept, loose)
}

/// Pieces of one rule become one: print and noise break it.
fn joined(mut rules: Vec<Rule>, flat: bool) -> Vec<Rule> {
    let at = |r: &Rule| if flat { r.top } else { r.left };
    let from = |r: &Rule| if flat { r.left } else { r.top };
    let to = |r: &Rule| if flat { r.right } else { r.bottom };
    rules.sort_by(|a, b| from(a).total_cmp(&from(b)));
    let mut out: Vec<Rule> = Vec::new();
    for r in rules {
        match out.iter_mut().find(|o| (at(o) - at(&r)).abs() < 1.8 && from(&r) - to(o) < 5.0) {
            Some(o) if flat => o.right = o.right.max(r.right),
            Some(o) => o.bottom = o.bottom.max(r.bottom),
            None => out.push(r),
        }
    }
    out
}

impl Grid {
    fn shift(&mut self, by: f32) {
        self.xs.iter_mut().for_each(|x| *x += by);
        self.lines.iter_mut().for_each(|l| (l.left, l.right) = (l.left + by, l.right + by));
        self.pictures.iter_mut().for_each(|p| p.0.0 += by);
    }

    pub(crate) fn top(&self) -> f32 {
        self.ys[0]
    }
    pub(crate) fn bottom(&self) -> f32 {
        self.ys[self.ys.len() - 1]
    }
    pub(crate) fn right(&self) -> f32 {
        self.xs[self.xs.len() - 1]
    }

    pub(crate) fn holds(&self, x: f32, y: f32) -> bool {
        x > self.xs[0] - 1.0 && x < self.right() + 1.0 && y > self.top() - 1.0 && y < self.bottom() + 1.0
    }

    /// Whether a rule separates neighbouring cells here.
    pub(crate) fn wall(&self, vertical: bool, at: f32, from: f32, to: f32) -> bool {
        let middle = from.midpoint(to);
        self.lines.iter().any(|l| {
            if vertical {
                l.bottom > l.top && (l.left - at).abs() <= TOUCH && l.top <= middle && l.bottom >= middle
            } else {
                l.right > l.left && (l.top - at).abs() <= TOUCH && l.left <= middle && l.right >= middle
            }
        })
    }

    /// Which cell owns each place of the grid, and how many places a cell takes.
    /// The places of the cells.
    pub fn cells(&self) -> Vec<Rect> {
        let cols = self.xs.len() - 1;
        let (owner, size) = self.owners();
        let first = (0..owner.len()).filter(|&i| owner[i] == (i / cols, i % cols));
        first
            .map(|i| {
                let ((r, c), (w, h)) = (owner[i], size[i]);
                Rect { left: self.xs[c], right: self.xs[c + w], top: self.ys[r], bottom: self.ys[r + h] }
            })
            .collect()
    }

    /// Is there a border between two columns, seen or known?
    fn parted(&self, at: f32, from: f32, to: f32) -> bool {
        self.open || self.wall(true, at, from, to)
    }

    fn owners(&self) -> (Vec<Place>, Vec<Place>) {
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
                    && !self.parted(self.xs[c + w], self.ys[r], self.ys[r + 1])
                {
                    w += 1;
                }
                while r + h < rows
                    && (c..c + w).all(|x| {
                        owner[(r + h) * cols + x].is_none()
                            && !self.wall(false, self.ys[r + h], self.xs[x], self.xs[x + 1])
                    })
                    && (c + 1..c + w).all(|x| !self.parted(self.xs[x], self.ys[r + h], self.ys[r + h + 1]))
                {
                    h += 1;
                }
                size[r * cols + c] = (w, h);
                for y in r..r + h {
                    owner[y * cols + c..y * cols + c + w].fill(Some((r, c)));
                }
            }
        }
        let owner = owner.into_iter().enumerate().map(|(i, o)| o.unwrap_or((i / cols, i % cols))).collect();
        (owner, size)
    }

    /// `x0` is the left edge of the text area.
    fn block(&self, inside: Vec<Known>, rules: Vec<Rule>, x0: f32) -> Block {
        let (cols, rows) = (self.xs.len() - 1, self.ys.len() - 1);
        let (owner, size) = self.owners();
        let find = |x: f32, y: f32| {
            let c = self.xs[1..cols].iter().filter(|v| **v <= x).count();
            let r = self.ys[1..rows].iter().filter(|v| **v <= y).count();
            let (r, c) = owner[r * cols + c];
            r * cols + c
        };
        let mut content: Vec<(Vec<Known>, Vec<Rule>)> = vec![Default::default(); cols * rows];
        for row in inside {
            let (left, right) = (row.0.words[0].left, row.0.words[row.0.words.len() - 1].right);
            content[find(left.midpoint(right), row.0.base - row.0.size * 0.3)].0.push(row);
        }
        for r in rules {
            content[find(r.left.midpoint(r.right), r.top - 1.0)].1.push(r);
        }
        let mut pictures: Vec<Option<Block>> = vec![None; cols * rows];
        for ((x, y), p) in &self.pictures {
            pictures[find(*x, *y)] = Some(Block::Picture(p.clone()));
        }
        for row in content.chunks_mut(cols) {
            one_weight(row);
        }
        // The grounds come in the order of `cells`.
        let mut shades = self.shades.iter().copied();
        let mut out = Vec::new();
        for r in 0..rows {
            let mut row = Vec::new();
            let mut c = 0;
            while c < cols {
                let (top, left) = owner[r * cols + c];
                let (w, h) = size[top * cols + left];
                let shade = if (top, left) == (r, c) { shades.next().flatten() } else { None };
                let blocks = if top == r {
                    let (own, rules) = std::mem::take(&mut content[r * cols + c]);
                    let mut cursor = self.ys[r];
                    let mut blocks = flow(own, vec![], rules, self.xs[c], self.xs[c + w], &mut cursor);
                    blocks.extend(pictures[r * cols + c].take());
                    blocks
                } else {
                    Vec::new()
                };
                let edge = |on: bool| on.then_some(Edge::THIN);
                let end = |i: usize, all: usize| !self.open && (i == 0 || i == all);
                let borders = [
                    edge(self.wall(false, self.ys[r], self.xs[c], self.xs[c + w]) || end(r, rows)),
                    edge(self.wall(true, self.xs[c + w], self.ys[r], self.ys[r + 1])),
                    edge(self.wall(false, self.ys[r + 1], self.xs[c], self.xs[c + w])),
                    edge(self.wall(true, self.xs[c], self.ys[r], self.ys[r + 1])),
                ];
                row.push(Cell {
                    span: w,
                    merge: (h > 1).then_some(top == r),
                    blocks,
                    borders,
                    shade,
                    ..Cell::default()
                });
                c += w;
            }
            out.push(row);
        }
        let steps = |v: &[f32]| v.windows(2).map(|w| w[1] - w[0]).collect::<Vec<f32>>();
        // The border itself takes room too.
        let heights = steps(&self.ys).iter().map(|h| (h - 0.5).max(1.0)).collect();
        let at = Some([self.xs[0], self.ys[0]]);
        Block::Table(Table {
            widths: steps(&self.xs),
            rows: out,
            heights,
            left: self.xs[0] - x0,
            at,
            ..Table::default()
        })
    }
}

/// The head of a table is bold as a whole; one number in an ordinary row is not.
fn one_weight(cells: &mut [(Vec<Known>, Vec<Rule>)]) {
    let long = |r: &Row| r.words.iter().map(|w| w.text.chars().count()).sum::<usize>();
    let (mut bold, mut all) = (0, 0);
    for (r, looks) in cells.iter().flat_map(|c| &c.0) {
        all += long(r);
        bold += if looks.first().is_some_and(|l| l.bold) { long(r) } else { 0 };
    }
    for (r, looks) in cells.iter_mut().flat_map(|c| &mut c.0) {
        if bold * 10 > all * 6 && r.color.is_none() {
            looks.iter_mut().for_each(|l| l.bold = true);
        } else if bold * 10 < all * 4 && long(r) < 6 {
            looks.iter_mut().for_each(|l| l.bold = false);
        }
    }
}

// ----------------------------------------------------------------------- flow

type Known = (Row, Vec<Look>);

/// Two pages of a booklet on one sheet: an empty strip near the middle and enough text on both sides.
fn halves(rows: &[Known], grids: &[Grid], rules: &[Rule], x0: f32, x1: f32) -> Option<f32> {
    let width = x1 - x0;
    if width < 420.0 {
        return None;
    }
    let ends = |r: &Known| (r.0.words[0].left, r.0.words[r.0.words.len() - 1].right);
    let mut spans: Vec<(f32, f32)> = rows.iter().map(ends).collect();
    spans.extend(grids.iter().map(|g| (g.xs[0], g.right())));
    spans.extend(rules.iter().map(|r| (r.left, r.right)));
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut gaps = Vec::new();
    let mut end = x0;
    for (a, b) in spans {
        if a - end > 1.5 && (0.38..0.62).contains(&((a.midpoint(end) - x0) / width)) {
            gaps.push((a - end, a.midpoint(end)));
        }
        end = end.max(b);
    }
    let cut = gaps.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?.1;
    // The hours and marks of a list are short: such a list is one page.
    let text = |left: bool| {
        let own = rows.iter().filter(|r| (ends(r).0 < cut) == left);
        let own: Vec<usize> = own.map(|r| r.0.words.iter().map(|w| w.text.chars().count() + 1).sum()).collect();
        own.len() >= 4 && own.iter().sum::<usize>() >= 10 * own.len()
    };
    let table = |left: bool| grids.iter().any(|g| (g.xs[0] < cut) == left);
    ((text(true) || table(true)) && (text(false) || table(false))).then_some(cut)
}

/// Everything that is to be laid out in one text area.
struct Papers {
    rows: Vec<Known>,
    grids: Vec<Grid>,
    rules: Vec<Rule>,
}

impl Papers {
    fn top(&self) -> f32 {
        let rows = self.rows.iter().map(|r| r.0.base - r.0.size);
        let rules = self.rules.iter().map(|r| r.top - 2.0);
        rows.chain(self.grids.iter().map(Grid::top)).chain(rules).fold(f32::MAX, f32::min)
    }

    /// Cuts out the band where two texts run side by side: what is above it, the band, what is below, and the place of
    /// the cut. Without such a band everything comes back.
    fn columns(self, x0: f32, x1: f32) -> Result<(Self, Self, Self, f32), Self> {
        let width = x1 - x0;
        let ends = |r: &Known| (r.0.words[0].left, r.0.words[r.0.words.len() - 1].right);
        // Left, right, top, bottom, and how many letters it holds.
        let mut all: Vec<([f32; 4], usize)> = Vec::new();
        for r in &self.rows {
            let middle = ends(r).0.midpoint(ends(r).1);
            if self.grids.iter().any(|g| g.holds(middle, r.0.base - 0.3 * r.0.size)) {
                continue;
            }
            let long = r.0.words.iter().map(|w| w.text.chars().count() + 1).sum();
            all.push(([ends(r).0, ends(r).1, r.0.base - 0.7 * r.0.size, r.0.base], long));
        }
        all.extend(self.grids.iter().map(|g| ([g.xs[0], g.right(), g.top(), g.bottom()], 0)));
        all.extend(self.rules.iter().map(|r| ([r.left, r.right, r.top, r.top], 0)));
        let mut best: Option<(usize, f32, f32, f32)> = None;
        if width > 300.0 && self.rows.len() >= 8 {
            for step in 0..=160 {
                let x = x0 + width * (0.3 + 0.0025 * step as f32);
                let over = all.iter().filter(|(b, _)| b[0] < x + 0.8 && b[1] > x - 0.8);
                let mut walls: Vec<(f32, f32)> = over.map(|(b, _)| (b[2], b[3])).collect();
                walls.extend([(f32::MIN, f32::MIN), (f32::MAX, f32::MAX)]);
                walls.sort_by(|a, b| a.0.total_cmp(&b.0));
                for w in walls.windows(2) {
                    let (top, bottom) = (w[0].1, w[1].0);
                    let inside = || all.iter().filter(move |(b, _)| b[2] >= top && b[3] <= bottom);
                    let side = |left: bool| {
                        let own = inside().filter(move |(b, n)| *n > 0 && (b[0] < x) == left);
                        own.collect::<Vec<_>>()
                    };
                    let (a, b) = (side(true), side(false));
                    if a.len().min(b.len()) < 5 {
                        continue;
                    }
                    // A list of names and values stands in common rows, two texts do not. Lines that fill their column
                    // are a text too.
                    let mates = a.iter().filter(|a| b.iter().any(|b| (a.0[3] - b.0[3]).abs() < 2.0)).count();
                    let full = |side: &[&([f32; 4], usize)]| {
                        let wide = side.iter().map(|s| s.0[1] - s.0[0]).fold(0.0, f32::max);
                        let long = side.iter().filter(|s| s.0[1] - s.0[0] > 0.85 * wide && s.1 > 25).count();
                        long * 2 > side.len()
                    };
                    let mean = |side: &[&([f32; 4], usize)]| side.iter().map(|s| s.1).sum::<usize>() / side.len();
                    let apart = mates * 10 < a.len().min(b.len()) * 6;
                    let text = mean(&a) >= 12 && mean(&b) >= 12 && (apart || full(&a) && full(&b));
                    if text && best.is_none_or(|b_| b_.0 < a.len() + b.len()) {
                        best = Some((a.len() + b.len(), x, top, bottom));
                    }
                }
            }
        }
        let Some((_, x, top, bottom)) = best else { return Err(self) };
        // The cut goes to the middle of the free strip.
        let inside = || all.iter().filter(|(b, _)| b[2] >= top && b[3] <= bottom).map(|a| a.0);
        let left = inside().filter(|b| b[0] < x).map(|b| b[1]).fold(x0, f32::max);
        let right = inside().filter(|b| b[0] >= x).map(|b| b[0]).fold(x1, f32::min);
        let place = |y0: f32, y1: f32| {
            if y1 <= top {
                0
            } else if y0 >= bottom {
                2
            } else {
                1
            }
        };
        let mut parts = [(); 3].map(|()| Self { rows: vec![], grids: vec![], rules: vec![] });
        for r in self.rows {
            parts[place(r.0.base - 0.7 * r.0.size, r.0.base)].rows.push(r);
        }
        for g in self.grids {
            parts[place(g.top(), g.bottom())].grids.push(g);
        }
        for r in self.rules {
            parts[place(r.top, r.top)].rules.push(r);
        }
        let [above, band, below] = parts;
        Ok((above, band, below, left.midpoint(right)))
    }
}

/// Tables that have rules only between their rows.
fn open_grids(free: &mut Vec<Known>, loose: &mut Vec<Rule>) -> Vec<Grid> {
    let mut out = Vec::new();
    let mut rules: Vec<Rule> = loose.clone();
    rules.sort_by(|a, b| a.top.total_cmp(&b.top));
    while let Some(first) = rules.first().copied() {
        let same = |r: &Rule| (r.left - first.left).abs() < 9.0 && (r.right - first.right).abs() < 9.0;
        let (mut own, others): (Vec<Rule>, Vec<Rule>) = rules.into_iter().partition(same);
        // A gap much larger than the others ends the table.
        let end = own.windows(2).position(|w| w[1].top - w[0].top > 70.0).map_or(own.len(), |i| i + 1);
        rules = own.split_off(end);
        rules.extend(others);
        rules.sort_by(|a, b| a.top.total_cmp(&b.top));
        if own.len() >= 4
            && let Some(g) = open_grid(free, &own)
        {
            loose.retain(|r| !own.iter().any(|o| o.top == r.top && o.left == r.left));
            out.push(g);
        }
    }
    out
}

fn open_grid(free: &mut Vec<Known>, rules: &[Rule]) -> Option<Grid> {
    let left = rules.iter().map(|r| r.left).fold(f32::MAX, f32::min);
    let right = rules.iter().map(|r| r.right).fold(0.0, f32::max);
    let (top, bottom) = (rules[0].top, rules[rules.len() - 1].top);
    let across = |r: &Known| r.0.words[0].left > left - 6.0 && r.0.words[r.0.words.len() - 1].right < right + 6.0;
    let inside = |r: &&Known| across(r) && r.0.base > top + 2.0 && r.0.base < bottom + 2.0;
    // Words that stand close are one text, a wide gap is a border of columns.
    let spans = |r: &Known| -> Vec<(f32, f32)> {
        let close = |a: &Word, b: &Word| b.left - a.right < (1.2 * r.0.size).max(8.0);
        r.0.words.chunk_by(close).map(|w| (w[0].left, w[w.len() - 1].right)).collect()
    };
    let all: Vec<(f32, f32)> = free.iter().filter(inside).flat_map(spans).collect();
    let step = 1.0;
    let over = |x: f32| all.iter().filter(|s| s.0 < x + 1.0 && s.1 > x - 1.0).count();
    let mut cuts: Vec<f32> = Vec::new();
    let mut from: Option<f32> = None;
    let mut x = all.iter().map(|s| s.0).fold(right, f32::min) + 1.0;
    let last = all.iter().map(|s| s.1).fold(left, f32::max);
    while x < last {
        let open = over(x) * 25 <= rules.len();
        match (open, from) {
            (true, None) => from = Some(x),
            (false, Some(start)) => {
                if x - start > 5.0 {
                    cuts.push(start.midpoint(x));
                }
                from = None;
            }
            _ => {}
        }
        x += step;
    }
    // Most rows must fill more than one column, otherwise these are lines to write on.
    let filled = rules.windows(2).filter(|w| {
        let own = free.iter().filter(|r| across(r) && r.0.base > w[0].top + 2.0 && r.0.base < w[1].top + 2.0);
        let mut columns: Vec<usize> =
            own.flat_map(spans).map(|s| cuts.iter().filter(|c| **c < s.0.midpoint(s.1)).count()).collect();
        columns.sort_unstable();
        columns.dedup();
        columns.len() > 1
    });
    if cuts.is_empty() || filled.count() * 10 < (rules.len() - 1) * 7 {
        return None;
    }
    // The names of the columns stand above the first rule.
    let mut head = top;
    let mut above: Vec<&Known> = free.iter().filter(|r| across(r) && r.0.base <= top + 2.0).collect();
    above.sort_by(|a, b| b.0.base.total_cmp(&a.0.base));
    let mut line = top;
    for r in above {
        let crosses = spans(r).iter().any(|s| cuts.iter().any(|c| s.0 < c - 2.0 && s.1 > c + 2.0));
        if crosses || line - r.0.base > 1.7 * r.0.size {
            break;
        }
        line = r.0.base;
        head = head.min(r.0.base - r.0.size);
    }
    let mut xs = vec![left];
    xs.extend(&cuts);
    xs.push(right);
    let mut ys: Vec<f32> = rules.iter().map(|r| r.top).collect();
    if head < top - 4.0 {
        ys.insert(0, head);
    }
    // A row that the finder joined over a border falls apart again.
    let whole = std::mem::take(free);
    for (r, looks) in whole {
        if !across(&(r.clone(), Vec::new())) || r.base < head || r.base > bottom + 2.0 {
            free.push((r, looks));
            continue;
        }
        let column = |w: &Word| cuts.iter().filter(|c| **c < w.left.midpoint(w.right)).count();
        let (row, mut looks) = (r, looks.into_iter());
        let one = spans(&(row.clone(), Vec::new())).len() == 1;
        for part in row.words.chunk_by(|a, b| one || column(a) == column(b)) {
            let own: Vec<Look> = looks.by_ref().take(part.len()).collect();
            free.push((Row { words: part.to_vec(), ..row.clone() }, own));
        }
    }
    Some(Grid { xs, ys, lines: rules.to_vec(), open: true, shades: vec![], pictures: vec![] })
}

/// Each of the two pages is laid out by itself.
fn two(rows: Vec<Known>, grids: Vec<Grid>, rules: Vec<Rule>, edges: [f32; 3], cursor: &mut f32) -> Block {
    let [x0, cut, x1] = edges;
    let (left, right): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.0.words[0].left < cut);
    let (left_grids, right_grids): (Vec<_>, Vec<_>) = grids.into_iter().partition(|g| g.xs[0] < cut);
    let (left_rules, right_rules): (Vec<_>, Vec<_>) = rules.into_iter().partition(|r| r.left < cut);
    let top = *cursor;
    let mut row = Vec::new();
    let sides = [(left, left_grids, left_rules, x0, cut), (right, right_grids, right_rules, cut, x1)];
    for (rows, grids, rules, x0, x1) in sides {
        let spans = || {
            let text = rows.iter().map(|r| (r.0.words[0].left, r.0.words[r.0.words.len() - 1].right));
            let rules = rules.iter().map(|r| (r.left, r.right));
            text.chain(rules).chain(grids.iter().map(|g| (g.xs[0], g.right())))
        };
        let from = spans().map(|s| s.0).fold(x1, f32::min).max(x0);
        let to = spans().map(|s| s.1).fold(x0, f32::max).min(x1);
        let mut own = top;
        let mut blocks = flow(rows, grids, rules, from.min(to), to.max(from), &mut own);
        shift(&mut blocks, from.min(to) - x0, x1 - to.max(from));
        *cursor = cursor.max(own);
        row.push(Cell { span: 1, blocks, ..Cell::default() });
    }
    Block::Table(Table {
        widths: vec![cut - x0, x1 - cut],
        rows: vec![row],
        heights: vec![*cursor - top],
        ..Table::default()
    })
}

/// One thing after another from top to bottom.
enum Item {
    Line(Line),
    Grid(Grid, Vec<Known>, Vec<Rule>),
}

impl Item {
    fn spans(&self) -> Vec<(f32, f32)> {
        match self {
            Item::Line(l) => l.pieces.iter().map(|p| (p.left, p.right)).chain(l.fields.iter().copied()).collect(),
            Item::Grid(g, ..) => vec![(g.xs[0], g.right())],
        }
    }
    fn left(&self) -> f32 {
        self.spans().iter().map(|s| s.0).fold(f32::MAX, f32::min)
    }
    fn right(&self) -> f32 {
        self.spans().iter().map(|s| s.1).fold(0.0, f32::max)
    }
    fn top(&self) -> f32 {
        match self {
            Item::Line(l) => l.base - l.size * 0.9,
            Item::Grid(g, ..) => g.top(),
        }
    }
    fn bottom(&self) -> f32 {
        match self {
            Item::Line(l) => l.base + l.size * 0.25,
            Item::Grid(g, ..) => g.bottom(),
        }
    }
    fn size(&self) -> f32 {
        if let Item::Line(l) = self { l.size } else { 10.0 }
    }
    fn line(&self) -> Option<&Line> {
        if let Item::Line(l) = self { Some(l) } else { None }
    }
}

/// Lays out rows and tables between `x0` and `x1`. `cursor` is where Word has got to on the sheet.
fn flow(rows: Vec<Known>, grids: Vec<Grid>, rules: Vec<Rule>, x0: f32, x1: f32, cursor: &mut f32) -> Vec<Block> {
    let (mut rows, mut grids, mut rules) = (rows, grids, rules);
    grids.extend(open_grids(&mut rows, &mut rules));
    if let Some(cut) = halves(&rows, &grids, &rules, x0, x1) {
        return vec![two(rows, grids, rules, [x0, cut, x1], cursor)];
    }
    let own = Papers { rows, grids, rules };
    let own = match own.columns(x0, x1) {
        Ok((above, band, below, cut)) => {
            let mut out = flow(above.rows, above.grids, above.rules, x0, x1, cursor);
            room(&mut out, band.top(), cursor);
            out.push(two(band.rows, band.grids, band.rules, [x0, cut, x1], cursor));
            out.extend(flow(below.rows, below.grids, below.rules, x0, x1, cursor));
            return out;
        }
        Err(own) => own,
    };
    let Papers { rows, grids, rules } = own;
    let (mut free, mut loose) = (rows, rules);
    let mut items: Vec<Item> = Vec::new();
    for g in grids {
        let middle = |r: &Known| {
            let words = &r.0.words;
            (words[0].left.midpoint(words[words.len() - 1].right), r.0.base - r.0.size * 0.3)
        };
        let (inside, outside) = free.into_iter().partition(|r| g.holds(middle(r).0, middle(r).1));
        let (own, others) = loose.into_iter().partition(|r| g.holds(r.left.midpoint(r.right), r.top));
        (free, loose) = (outside, others);
        items.push(Item::Grid(g, inside, own));
    }
    items.extend(lines(&free, &loose).into_iter().map(Item::Line));
    items.sort_by(|a, b| a.bottom().total_cmp(&b.bottom()));
    pile(items, x0, x1, cursor)
}

/// Empty vertical strips that run through all these items: `(from, to)`.
fn gutters(items: &[Item]) -> Vec<(f32, f32)> {
    let least = (1.0 * items.iter().map(Item::size).fold(0.0, f32::max)).clamp(9.0, 16.0);
    let mut spans: Vec<(f32, f32)> = items.iter().flat_map(Item::spans).collect();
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

fn pile(items: Vec<Item>, x0: f32, x1: f32, cursor: &mut f32) -> Vec<Block> {
    let mut out = Vec::new();
    let mut waiting: Vec<Line> = Vec::new();
    let mut rest: std::collections::VecDeque<Item> = items.into();
    while !rest.is_empty() {
        if let Some((own, gaps)) = neighbours(&mut rest) {
            out.extend(paragraphs(std::mem::take(&mut waiting), x0, x1, cursor));
            room(&mut out, own.iter().map(Item::top).fold(f32::MAX, f32::min), cursor);
            out.push(beside(own, &gaps, x0, x1, cursor));
            continue;
        }
        rest.make_contiguous();
        let (n, way) = band(rest.as_slices().0, x1 - x0);
        if let Some(gaps) = way {
            out.extend(paragraphs(std::mem::take(&mut waiting), x0, x1, cursor));
            let own: Vec<Item> = rest.drain(..n).collect();
            if gaps.len() == 1 && independent(&own, gaps[0]) {
                room(&mut out, own.iter().map(Item::top).fold(f32::MAX, f32::min), cursor);
                out.push(beside(own, &gaps, x0, x1, cursor));
            } else {
                let list = listed(own, &gaps, x0, x1, &mut out, cursor);
                out.push(list);
            }
            continue;
        }
        match rest.pop_front() {
            Some(Item::Line(l)) => waiting.push(l),
            Some(Item::Grid(g, own, rules)) => {
                out.extend(paragraphs(std::mem::take(&mut waiting), x0, x1, cursor));
                room(&mut out, g.top(), cursor);
                *cursor = cursor.max(g.top()) + g.bottom() - g.top();
                out.push(g.block(own, rules, x0));
            }
            None => {}
        }
    }
    out.extend(paragraphs(waiting, x0, x1, cursor));
    out
}

/// The left and the right edge of a free strip between columns.
type Gap = (f32, f32);

/// Tables next to each other, or text next to a table, when the first of these things is the next one to lay out.
fn neighbours(rest: &mut std::collections::VecDeque<Item>) -> Option<(Vec<Item>, Vec<Gap>)> {
    let first = rest.iter().position(|i| i.line().is_none())?;
    let (mut top, mut bottom) = (rest[first].top(), rest[first].bottom());
    let mut own = vec![false; rest.len()];
    own[first] = true;
    loop {
        let more = (0..rest.len()).find(|&i| !own[i] && rest[i].top() < bottom - 3.0 && rest[i].bottom() > top + 3.0);
        let Some(i) = more else { break };
        own[i] = true;
        (top, bottom) = (top.min(rest[i].top()), bottom.max(rest[i].bottom()));
    }
    if !own[0] || own.iter().filter(|o| **o).count() < 2 {
        return None;
    }
    let (cluster, others): (Vec<_>, Vec<_>) = std::mem::take(rest).into_iter().zip(own).partition(|(_, own)| *own);
    let mut cluster: Vec<Item> = cluster.into_iter().map(|c| c.0).collect();
    let mut others: Vec<Item> = others.into_iter().map(|c| c.0).collect();
    let gaps = gutters(&cluster);
    if gaps.is_empty() {
        cluster.append(&mut others);
        cluster.sort_by(|a, b| a.bottom().total_cmp(&b.bottom()));
        *rest = cluster.into();
        return None;
    }
    *rest = others.into();
    Some((cluster, gaps))
}

/// Moves down to `top`: a table cannot keep a distance itself.
fn room(out: &mut Vec<Block>, top: f32, cursor: &mut f32) {
    let gap = top - *cursor;
    if matches!(out.last(), Some(Block::Table(_))) || gap > 1.0 {
        // Letters of a usual height, so that a person can type here too.
        let size = (gap * 0.8).clamp(1.0, 10.0).floor();
        let runs = vec![Run { text: String::new(), style: Style { size, ..Style::default() } }];
        out.push(Block::Para(Para { runs, pitch: Pitch::Exact(gap.max(1.0)), ..Para::default() }));
        *cursor += gap.max(1.0);
    }
}

/// How many of the first items stand in common columns, and the gaps between those. `None`: they do not.
fn band(items: &[Item], width: f32) -> (usize, Option<Vec<(f32, f32)>>) {
    let both = |i: &Item, gaps: &[(f32, f32)]| gaps.iter().any(|g| i.left() < g.0 + 1.0 && i.right() > g.1 - 1.0);
    if items[0].line().is_none() {
        return (1, None);
    }
    let mut end = 1;
    let mut gaps = gutters(&items[..1]);
    // The first line of a cell may stand alone: «Topographic anatomy and / operative surgery    564».
    let tight = |a: &Item, b: &Item| b.bottom() - a.bottom() < 1.3 * a.size().max(b.size());
    if gaps.is_empty() {
        let next = items.get(1).filter(|n| n.line().is_some() && tight(&items[0], n));
        let first = gutters(&items[..items.len().min(2)]);
        if next.is_none_or(|n| !both(n, &first)) || items[0].left() > first[0].0 {
            return (1, None);
        }
        gaps = first;
        end = 2;
    }
    while end < items.len() && items[end].line().is_some() {
        let wider = gutters(&items[..=end]);
        // A gap that is gone was only a wide space, but a band lives as long as its main columns.
        if wider.is_empty() || wider.len() * 2 < gaps.len() {
            break;
        }
        gaps = wider;
        end += 1;
    }
    // Lines on one side only at the end are already the text below, unless they go on with a cell.
    while end > 1 && !both(&items[end - 1], &gaps) && !tight(&items[end - 2], &items[end - 1]) {
        end -= 1;
    }
    let gaps = gutters(&items[..end]);
    let full = items[..end].iter().filter(|i| both(i, &gaps)).count();
    let form = items[..end].iter().filter(|i| i.line().is_some_and(|l| !l.fields.is_empty())).count();
    let alone = gaps.len() == 1 && independent(&items[..end], gaps[0]);
    let wide = gaps.iter().any(|g| g.1 - g.0 > 0.03 * width);
    let good = !gaps.is_empty() && wide && if alone { end >= 2 } else { full >= 3 && form == 0 };
    if good { (end, Some(gaps)) } else { (1, None) }
}

/// Two texts next to each other, not the rows of a list.
fn independent(items: &[Item], gap: (f32, f32)) -> bool {
    let side = |left: bool| {
        let mut texts: Vec<usize> = Vec::new();
        for l in items.iter().filter_map(Item::line) {
            let own = l.pieces.iter().filter(|p| (p.left < gap.0) == left);
            let long: usize = own.map(|p| p.text.chars().count() + 1).sum();
            // A field to fill in is as good as a text.
            let field = l.fields.iter().filter(|f| (f.0 < gap.0) == left);
            let long = long + field.map(|f| (f.1 - f.0) as usize / 6).sum::<usize>();
            if long > 0 {
                texts.push(long);
            }
        }
        (texts.len(), texts.iter().sum::<usize>() as f32 / texts.len().max(1) as f32)
    };
    let (a, b) = (side(true), side(false));
    a.0 >= 2 && b.0 >= 2 && a.1 >= 10.0 && b.1 >= 12.0
}

/// Everything left of a gap goes into one cell, everything right of it into another.
fn beside(items: Vec<Item>, gaps: &[(f32, f32)], x0: f32, x1: f32, cursor: &mut f32) -> Block {
    let bottom = items.iter().map(Item::bottom).fold(*cursor, f32::max);
    let cuts: Vec<f32> = gaps.iter().map(|g| g.0.midpoint(g.1)).collect();
    let mut parts: Vec<Vec<Item>> = (0..=cuts.len()).map(|_| Vec::new()).collect();
    for item in items {
        match item {
            Item::Grid(g, own, rules) => {
                let n = cuts.iter().filter(|c| **c < g.xs[0]).count();
                parts[n].push(Item::Grid(g, own, rules));
            }
            Item::Line(l) => {
                for (n, part) in parts.iter_mut().enumerate() {
                    let here = |x: f32| cuts.iter().filter(|c| **c < x).count() == n;
                    let own = Line {
                        pieces: l.pieces.iter().filter(|p| here(p.left)).cloned().collect(),
                        fields: l.fields.iter().filter(|f| here(f.0)).copied().collect(),
                        ..l.clone()
                    };
                    if !own.pieces.is_empty() || !own.fields.is_empty() {
                        part.push(Item::Line(own));
                    }
                }
            }
        }
    }
    let edges: Vec<f32> = std::iter::once(x0).chain(cuts.iter().copied()).chain([x1]).collect();
    let top = *cursor;
    let mut end = bottom;
    let mut row = Vec::new();
    for (n, part) in parts.into_iter().enumerate() {
        // The text area of a column is what its text takes: centred lines are centred there.
        let left = part.iter().map(Item::left).fold(edges[n + 1], f32::min).max(edges[n]);
        let right = part.iter().map(Item::right).fold(edges[n], f32::max).min(edges[n + 1]);
        let mut own = top;
        let mut blocks = pile(part, left.min(right), right.max(left), &mut own);
        shift(&mut blocks, left.min(right) - edges[n], edges[n + 1] - right.max(left));
        end = end.max(own);
        row.push(Cell { span: 1, blocks, ..Cell::default() });
    }
    *cursor = end;
    let widths = edges.windows(2).map(|w| w[1] - w[0]).collect();
    Block::Table(Table { widths, rows: vec![row], heights: vec![end - top], ..Table::default() })
}

/// The blocks were laid out for a narrower place inside a cell.
fn shift(blocks: &mut [Block], left: f32, right: f32) {
    for b in blocks {
        match b {
            Block::Para(p) => {
                p.left += left;
                p.right += right;
                p.tabs.iter_mut().for_each(|t| t.at += left);
            }
            Block::Table(t) => t.left += left,
            Block::Picture(_) => {}
        }
    }
}

/// A list in columns without rules: a row of the table for every row of the list.
fn listed(items: Vec<Item>, gaps: &[(f32, f32)], x0: f32, x1: f32, out: &mut Vec<Block>, cursor: &mut f32) -> Block {
    let all: Vec<Line> = items.into_iter().filter_map(|i| if let Item::Line(l) = i { Some(l) } else { None }).collect();
    let edges: Vec<f32> = std::iter::once(x0).chain(gaps.iter().map(|g| g.0.midpoint(g.1))).chain([x1]).collect();
    let cols = edges.len() - 1;
    let part = |l: &Line, n: usize| -> Vec<Piece> {
        let here = |p: &&Piece| (n == 0 || p.left >= edges[n]) && (n + 1 == cols || p.left < edges[n + 1]);
        l.pieces.iter().filter(here).cloned().collect()
    };
    // Lines of one row stand closer together than the rows do.
    let steps: Vec<f32> = all.windows(2).map(|w| w[1].base - w[0].base).collect();
    let closest = steps.iter().copied().fold(f32::MAX, f32::min);
    let usual = median(steps.iter().map(|s| (*s, 1.0)).collect()).unwrap_or(0.0);
    let mut starts = vec![0];
    for i in 1..all.len() {
        let filled = |l: &Line| (0..cols).filter(|n| !part(l, *n).is_empty()).count();
        let near = steps[i - 1] < 1.35 * all[i].size && (steps[i - 1] < closest * 1.12 || steps[i - 1] < usual * 0.88);
        let partial = filled(&all[i]) < cols.min(2) || filled(&all[i - 1]) < cols.min(2) || part(&all[i], 0).is_empty();
        let uneven = usual > closest * 1.12 || partial && filled(&all[i]) < cols;
        // Heads of columns stand at heights of their own.
        let level = steps[i - 1] < 0.85 * all[i].size;
        if !level && !(near && partial && uneven) {
            starts.push(i);
        }
    }
    starts.push(all.len());
    room(out, all[0].base - all[0].size, cursor);
    let sides: Vec<Side> = (0..cols)
        .map(|n| side(&all.iter().filter_map(|l| ends(&part(l, n))).collect::<Vec<_>>(), edges[n], edges[n + 1]))
        .collect();
    let (mut rows, mut heights) = (Vec::new(), Vec::new());
    for w in starts.windows(2) {
        let own = &all[w[0]..w[1]];
        let top = *cursor;
        let next = all.get(w[1]).map_or(own[own.len() - 1].base + own[0].size * 0.25, |l| l.base - l.size);
        let mut end = next.max(top + 1.0);
        let mut row = Vec::new();
        for n in 0..cols {
            let lines: Vec<Line> = own
                .iter()
                .filter_map(|l| {
                    let pieces = part(l, n);
                    (!pieces.is_empty()).then(|| Line { pieces, fields: vec![], ..l.clone() })
                })
                .collect();
            let mut at = top;
            // In a column the edge of the text says nothing: lines that stand close are one text.
            let blocks = cell_text(lines, edges[n], edges[n + 1], &sides[n], &mut at);
            end = end.max(at);
            row.push(Cell { span: 1, blocks, ..Cell::default() });
        }
        rows.push(row);
        heights.push(end - top);
        *cursor = end;
    }
    let widths = edges.windows(2).map(|w| w[1] - w[0]).collect();
    Block::Table(Table { widths, rows, heights, ..Table::default() })
}

fn ends(pieces: &[Piece]) -> Option<(f32, f32)> {
    Some((pieces.first()?.left, pieces.last()?.right))
}

/// How a column of a list is aligned: `(left indent, right indent)`.
#[derive(Debug, Clone, Copy)]
struct Side {
    align: Align,
    left: f32,
    right: f32,
}

fn side(lines: &[(f32, f32)], x0: f32, x1: f32) -> Side {
    let range = |f: fn(&(f32, f32)) -> f32| {
        let mut v: Vec<f32> = lines.iter().map(f).collect();
        v.sort_by(f32::total_cmp);
        // One line may stand apart.
        let cut = v.len() / 6;
        v.get(v.len().saturating_sub(1 + cut)).zip(v.get(cut)).map_or(0.0, |(a, b)| a - b)
    };
    let (l, c, r) = (range(|s| s.0), range(|s| s.0.midpoint(s.1)), range(|s| s.1));
    let left = lines.iter().map(|s| s.0).fold(x1, f32::min);
    let right = lines.iter().map(|s| s.1).fold(x0, f32::max);
    if l <= 2.5 || l <= c * 1.3 && l <= r * 1.3 {
        Side { align: Align::Left, left: left - x0, right: 0.0 }
    } else if c < r {
        let middle = median(lines.iter().map(|s| (s.0.midpoint(s.1), 1.0)).collect()).unwrap_or(left);
        let half = (middle - x0).min(x1 - middle);
        Side { align: Align::Center, left: middle - half - x0, right: x1 - middle - half }
    } else {
        Side { align: Align::Right, left: 0.0, right: x1 - right }
    }
}

fn cell_text(lines: Vec<Line>, x0: f32, x1: f32, side: &Side, cursor: &mut f32) -> Vec<Block> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut p = Para { align: side.align, left: side.left, right: side.right, ..Para::default() };
    let mut runs = Vec::new();
    for l in &lines {
        join(&mut runs, line_runs(l));
    }
    let (n, size) = (lines.len(), lines[0].size);
    if side.align == Align::Left {
        // A line must not wrap only because the sheet was measured with an error.
        let longest = lines.iter().map(Line::right).fold(0.0, f32::max);
        p.right = if n > 1 { (x1 - longest - 3.0).max(-2.0) } else { -2.0 };
        p.right += snug(&mut runs, x1 - x0 - p.left - p.right, 0.0, &breaks(&lines));
    }
    p.runs = runs;
    p.origin.doubt = lines.iter().any(|l| l.doubt);
    p.origin.at = place_of(&lines);
    let pitch = if n > 1 { (lines[n - 1].base - lines[0].base) / (n - 1) as f32 } else { size * 1.15 };
    stand(&mut p, lines[0].base, pitch, n, cursor);
    vec![Block::Para(p)]
}

// ----------------------------------------------------------------- paragraphs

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

fn centred(l: &Line, x0: f32, x1: f32) -> bool {
    let (a, b) = (l.left() - x0, x1 - l.right());
    a > (x1 - x0) * 0.045 && (a - b).abs() < ((x1 - x0) * 0.035).max(4.0)
}

fn paragraphs(lines: Vec<Line>, x0: f32, x1: f32, cursor: &mut f32) -> Vec<Block> {
    let width = (x1 - x0).max(1.0);
    let mut steps: Vec<f32> = lines
        .windows(2)
        .filter(|w| w[0].plain() && w[1].plain() && (w[0].size - w[1].size).abs() < 1.0)
        .map(|w| (w[1].base - w[0].base) / w[0].size.max(1.0))
        .collect();
    steps.sort_by(f32::total_cmp);
    let usual = steps.get(steps.len() / 4).copied().unwrap_or(1.2).clamp(0.95, 2.1);
    // How far to the right the lines around this one reach: those that begin at the same place, evenly spaced.
    let mut reach: Vec<f32> = Vec::new();
    let even = |a: &Line, b: &Line| {
        (a.left() - b.left()).abs() < 0.5 * a.size && b.base - a.base < usual * 1.22 * a.size.max(1.0)
    };
    for run in lines.chunk_by(even) {
        let most = run.iter().map(Line::right).fold(0.0, f32::max);
        reach.extend(run.iter().map(|_| most));
    }
    let mut groups: Vec<Vec<Line>> = Vec::new();
    for (l, reach) in lines.into_iter().zip(reach) {
        let goes_on = groups.last().is_some_and(|g| {
            let (first, prev) = (&g[0], &g[g.len() - 1]);
            let step = (l.base - prev.base) / prev.size.max(1.0);
            let shape = l.plain() && prev.plain() && (l.size - prev.size).abs() < 1.0 && step < usual * 1.22;
            if !shape {
                return false;
            }
            let text: String = g.iter().map(|l| l.text() + " ").collect();
            // «ul.», «tel./fax» begin a new line of an address, not the rest of a sentence.
            let start = l.pieces[0].text.as_str();
            let short = start.ends_with(['.', ':']) || start.contains('/') || start.contains('@');
            let low = start.starts_with(char::is_lowercase) && !short;
            let open = text.matches('«').count() > text.matches('»').count() || text.trim_end().ends_with([',', '-']);
            let word = l.pieces[0].right - l.pieces[0].left;
            let filled = prev.right() + 0.25 * l.size + word > x1 - width * 0.025;
            let middle = |l: &Line| l.left().midpoint(l.right());
            let same_middle = (middle(&l) - middle(prev)).abs() < 3.0_f32.max(l.size * 0.3);
            // Lines set around one middle, as in the head of a letter.
            if same_middle && (l.left() - prev.left()).abs() > 3.0 && centred(prev, x0, x1) {
                return low || open;
            }
            let shift = l.left() - prev.left();
            if marker(&l.text()) && !low {
                return false;
            }
            let hangs = g.len() == 1 && shift.abs() < 45.0;
            let level = shift.abs() < 0.5 * l.size;
            // The next word had room on the line before, so the writer began a new line.
            let first_word =
                start.chars().take_while(|c| *c != ' ').count() as f32 / start.chars().count().max(1) as f32;
            if level && !open && prev.right() + 0.25 * l.size + first_word * word < reach - 1.5 * l.size {
                return false;
            }
            // Two lines set against the right edge, neither of which begins at the left one.
            let right = (l.right() - prev.right()).abs() < 0.3 * l.size && l.left() - x0 > 1.5 * l.size;
            if right && !level && !low && !open && g.len() == 1 && x1 - l.right() < l.size {
                return false;
            }
            if !(level || hangs && (shift < 0.0 || marker(&prev.text()))) {
                return false;
            }
            let filled = filled && !(short && width < 300.0);
            filled || level && (low || open) && first.left() >= l.left() - 1.0
        });
        match groups.last_mut() {
            Some(g) if goes_on => g.push(l),
            _ => groups.push(vec![l]),
        }
    }
    let full = |g: &Vec<Line>| g.len() > 1 && g[..g.len() - 1].iter().all(|l| x1 - l.right() < 4.0);
    let justified = groups.iter().filter(|g| full(g)).map(|g| g.len() - 1).sum::<usize>() >= 2;
    groups.into_iter().map(|g| Block::Para(one(&g, x0, x1, justified && full(&g), cursor))).collect()
}

/// Where these lines stand on the sheet, with their fields.
fn place_of(lines: &[Line]) -> Option<[i16; 4]> {
    let one =
        |l: &Line| Rect { left: l.left(), top: l.base - 0.8 * l.size, right: l.right(), bottom: l.base + 0.2 * l.size };
    lines.iter().map(one).reduce(|a, b| a.union(&b)).map(|r| crate::blocks::spot(&r))
}

/// One paragraph from its lines.
fn one(g: &[Line], x0: f32, x1: f32, justified: bool, cursor: &mut f32) -> Para {
    let (first, n) = (&g[0], g.len());
    let mut p = Para::default();
    p.origin.doubt = g.iter().any(|l| l.doubt);
    p.origin.at = place_of(g);
    let mut lines = n;
    if n == 1 && first.pieces.is_empty() && first.fields.len() == 1 {
        // A rule across the page or an empty line of a form: the lower border of an empty paragraph.
        let (from, to) = first.fields[0];
        let y = first.base + 2.0;
        let high = (y - *cursor).clamp(2.0, first.size);
        let style = Style { size: (high * 0.7).max(1.0).floor(), ..Style::default() };
        p.runs = vec![Run { text: String::new(), style }];
        (p.left, p.right) = (from - x0, x1 - to);
        p.rule_below = Some(Edge::THIN);
        p.before = (y - high - *cursor).max(0.0);
        p.pitch = Pitch::Exact(high);
        *cursor += p.before + high + 0.5;
        return p;
    }
    if !first.plain() {
        form(&mut p, first, x0, x1);
    } else {
        let mut runs = Vec::new();
        for l in g {
            join(&mut runs, line_runs(l));
        }
        let left = g.iter().map(Line::left).fold(f32::MAX, f32::min);
        let right = g.iter().map(Line::right).fold(0.0, f32::max);
        if g.iter().all(|l| centred(l, x0, x1)) && !justified {
            p.align = Align::Center;
            // The lines break where they did: the paragraph is as wide as its longest line.
            let middle = left.midpoint(right);
            let half = ((right - left) / 2.0 + 3.0).min(middle - x0).min(x1 - middle);
            if n > 1 {
                (p.left, p.right) = (middle - half - x0, x1 - middle - half);
                if wrapped(&runs, half * 2.0, 0.0) != breaks(g) {
                    runs.clear();
                    for l in g {
                        if let Some(r) = runs.last_mut() {
                            r.text.push('\n');
                        }
                        runs.extend(line_runs(l));
                    }
                }
            } else {
                // The middle of the text area is not always the middle of the line.
                let off = left.midpoint(right) - x0.midpoint(x1);
                (p.left, p.right) = ((off * 2.0).max(0.0), (-off * 2.0).max(0.0));
                let spare = (x1 - x0 - (right - left)) / 2.0 - off.abs();
                let extra = if spare < 6.0 { -6.0 } else { 0.0 };
                (p.left, p.right) = (p.left + extra, p.right + extra);
            }
        } else if n == 1 && x1 - right < 3.0 && left - x0 > (x1 - x0) * 0.35 {
            p.align = Align::Right;
        } else {
            let body = if n > 1 { g[1..].iter().map(Line::left).fold(f32::MAX, f32::min) } else { first.left() };
            // A single line with a small indent is the first line of a paragraph.
            let body = if n == 1 && (10.0..50.0).contains(&(body - x0)) { x0 } else { body };
            p.left = (body - x0).max(0.0);
            p.first = first.left() - body.max(x0);
            if justified {
                p.align = Align::Both;
            }
            p.right = -2.0;
            let edge = if n > 1 { right.max(if justified { x1 } else { 0.0 }) } else { x1 };
            p.right = x1 - edge - 1.0;
            let more = snug(&mut runs, edge + 1.0 - body.max(x0), p.first, &breaks(g));
            p.right += more;
            lines = wrapped(&runs, edge + 1.0 - body.max(x0) - more, p.first).len() + 1;
        }
        p.runs = runs;
    }
    let pitch = if n > 1 { (g[n - 1].base - first.base) / (n - 1) as f32 } else { first.size * 1.15 };
    stand(&mut p, first.base, pitch, lines.max(n).min(n + 1), cursor);
    p
}

/// Puts the first line of the paragraph at its height on the sheet.
fn stand(p: &mut Para, base: f32, pitch: f32, lines: usize, cursor: &mut f32) {
    let mut pitch = pitch;
    p.before = base - FOOT * pitch - *cursor;
    if p.before < 0.0 {
        if lines == 1 {
            // Small print under a rule stands closer than its letters would like.
            let least = p.runs.iter().map(|r| r.style.size).fold(0.0, f32::max) * 0.86;
            pitch = ((base - *cursor) / FOOT).clamp(least.min(pitch), pitch);
        }
        p.before = 0.0;
    }
    p.pitch = Pitch::Exact(pitch);
    *cursor += p.before + pitch * lines as f32;
}

/// A line with fields to fill in or with parts set apart: every part keeps its place by a tab.
fn form(p: &mut Para, l: &Line, x0: f32, x1: f32) {
    // What stands where: words, and the places where a field begins or ends.
    let mut spots: Vec<f32> = l.fields.iter().flat_map(|f| [f.0, f.1]).collect();
    spots.sort_by(f32::total_cmp);
    let under = |x: f32| l.fields.iter().any(|f| x > f.0 && x < f.1);
    let look = l.pieces.first().map_or(Look { size: l.size, ..Look::default() }, |p| p.look);
    let mut at = x0;
    let mut runs: Vec<Run> = Vec::new();
    let push = |runs: &mut Vec<Run>, text: &str, look: &Look, underline: bool| {
        let style = Style { underline, ..style(look) };
        match runs.last_mut() {
            Some(r) if r.style == style => r.text.push_str(text),
            _ => runs.push(Run { text: text.to_string(), style }),
        }
    };
    let start = l.left();
    // The first thing on the line is the indent.
    p.left = (start - x0).max(0.0);
    at = at.max(start);
    let go = |runs: &mut Vec<Run>, p: &mut Para, at: &mut f32, to: f32, look: &Look, line: bool| {
        if to - *at > 0.7 {
            p.tabs.push(Tab { at: to - x0, ..Tab::default() });
            push(runs, "\t", look, line);
            *at = to;
        }
    };
    for (i, w) in l.pieces.iter().enumerate() {
        let gap = w.left - at;
        let inner: Vec<f32> = spots.iter().copied().filter(|s| *s > at + 0.7 && *s < w.left - 0.7).collect();
        let close = i > 0 && !l.wide(gap) && gap > -5.0;
        let lined = under(w.left.midpoint(w.right));
        // Inside a field, or outside of fields, words are separated by ordinary spaces.
        if close && inner.iter().all(|s| w.left - s < l.size && s - at < l.size) {
            let before = under(l.pieces[i - 1].left.midpoint(l.pieces[i - 1].right));
            push(&mut runs, " ", &w.look, lined && before);
        } else {
            for s in inner {
                let line = under(at.midpoint(s));
                go(&mut runs, p, &mut at, s, &w.look, line);
            }
            let line = under(at.midpoint(w.left));
            go(&mut runs, p, &mut at, w.left, &w.look, line);
        }
        push(&mut runs, &w.text, &w.look, lined);
        // Word goes on from where its own letters end, and that must not be beyond the next tab.
        at = at.max(w.right);
    }
    let last = l.pieces.last().map_or(look, |w| w.look);
    for s in spots.into_iter().filter(|s| *s > at + 0.7).collect::<Vec<_>>() {
        let line = under(at.midpoint(s));
        go(&mut runs, p, &mut at, s, &last, line);
    }
    // A tab must stay reachable when the letters before it came out a little wider.
    p.right = (x1 - at).min(0.0) - 6.0;
    p.runs = runs;
}

fn style(look: &Look) -> Style {
    Style {
        size: look.size,
        bold: look.bold,
        italic: look.italic,
        color: look.color,
        font: if look.clean { CLEAN } else { SERIF },
        ..Style::default()
    }
}

fn line_runs(l: &Line) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for (i, w) in l.pieces.iter().enumerate() {
        let style = style(&w.look);
        let space = if i > 0 { " " } else { "" };
        match out.last_mut() {
            Some(r) if r.style == style => {
                r.text.push_str(space);
                r.text.push_str(&w.text);
            }
            last => {
                if let Some(r) = last {
                    r.text.push_str(space);
                }
                out.push(Run { text: w.text.clone(), style });
            }
        }
    }
    out
}

/// «зачётно-/экзаменационной» keeps its hyphen, «дого-/ворной» does not.
fn compound(before: &str, next: &[Run]) -> bool {
    let first = before.trim_end_matches('-').rsplit(|c: char| !c.is_alphabetic()).next().unwrap_or_default();
    let second = next.first().map_or("", |r| r.text.split(|c: char| !c.is_alphabetic()).next().unwrap_or_default());
    let ends = |w: &str, list: &[&str]| list.iter().any(|e| w.ends_with(e));
    first.chars().count() >= 6
        && ends(first, &["но", "ко", "во", "сто"])
        && second.chars().count() >= 6
        && ends(
            second,
            &["ый", "ий", "ой", "ая", "ое", "ые", "ых", "ого", "ому", "ыми", "ую", "ом", "ым", "ий", "ие", "их", "ими"],
        )
}

/// Joins the lines of a paragraph; a word cut by a hyphen becomes whole.
fn join(to: &mut Vec<Run>, from: Vec<Run>) {
    let next = from.first().and_then(|r| r.text.chars().next());
    let before = to.iter().rev().flat_map(|r| r.text.chars().rev()).nth(1);
    if let Some(last) = to.last_mut() {
        let hyphen = last.text.ends_with('-');
        let inside = |f: fn(char) -> bool| before.is_some_and(f) && next.is_some_and(f);
        if hyphen && inside(char::is_lowercase) && !compound(&last.text, &from) {
            last.text.pop();
        } else if !(hyphen && inside(char::is_alphanumeric)) {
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

/// How many words stand before each end of a line, as Word would break them. Parts around a hyphen count apart.
fn wrapped(runs: &[Run], room: f32, first: f32) -> Vec<usize> {
    let mut words: Vec<f32> = vec![0.0];
    let mut spaces: Vec<f32> = Vec::new();
    let mut before = ' ';
    for r in runs {
        let (bold, italic, clean) = (r.style.bold, r.style.italic, r.style.font == CLEAN);
        let look = Look { size: r.style.size, bold, italic, clean, color: None };
        for c in r.text.chars() {
            let wide = look.width(c.encode_utf8(&mut [0; 4])) + r.style.spacing;
            if c == ' ' {
                spaces.push(wide);
                words.push(0.0);
                before = c;
            } else if before == '-' && c.is_alphabetic() {
                // Word may break a line after a hyphen; such a place has no space.
                spaces.push(0.0);
                words.push(wide);
                before = c;
            } else if let Some(w) = words.last_mut() {
                *w += wide;
                before = c;
            }
        }
    }
    let mut out = Vec::new();
    let mut at = first;
    for (i, w) in words.iter().enumerate() {
        let space = if i == 0 { 0.0 } else { spaces[i - 1] };
        if i > 0 && at + space + w > room {
            out.push(i);
            at = *w;
        } else {
            at += space + w;
        }
    }
    out
}

/// The same as `wrapped`, taken from the sheet.
fn breaks(g: &[Line]) -> Vec<usize> {
    let mut n = 0;
    let mut out = Vec::new();
    for (i, l) in g[..g.len() - 1].iter().enumerate() {
        let text = l.text();
        let inner: Vec<char> = text.chars().collect();
        n += text.split(' ').count();
        n += inner.windows(2).filter(|w| w[0] == '-' && w[1].is_alphabetic()).count();
        // A word cut by a hyphen is whole again and goes to the line where its second half was, or stays.
        let next = g[i + 1].text();
        let cut = text.ends_with('-') && next.starts_with(char::is_lowercase);
        if cut && !compound(&text, &[Run { text: next, style: Style::default() }]) {
            n -= 1;
        }
        out.push(n);
    }
    out
}

/// Makes the text break its lines as on the sheet, or at least take no more of them: first a little more room, then
/// letters a little closer, then a smaller size. Returns how much the right indent changes.
fn snug(runs: &mut [Run], room: f32, first: f32, wanted: &[usize]) -> f32 {
    let more = (room * 0.025).clamp(2.5, 9.0);
    let plain = runs.to_vec();
    for same in [true, false] {
        for step in 0..10 {
            for (r, was) in runs.iter_mut().zip(&plain) {
                // Up to 0.2 points closer; when that is not enough, the letters were measured too large.
                let (less, closer) = if step > 5 { (0.5 * (step - 5) as f32, 2) } else { (0.0, step.max(1) - 1) };
                r.style.size = (was.style.size - less).max(4.0);
                r.style.spacing = -0.05 * closer as f32;
            }
            let extra = if step == 0 { 0.0 } else { more };
            let found = wrapped(runs, room + extra, first);
            if if same { found == wanted } else { found.len() <= wanted.len() } {
                return -extra;
            }
        }
    }
    -more
}

// ---------------------------------------------------------------------- sheet

/// The page: its blocks and margins (left, right, top, bottom).
/// One digit in a cell says little about where its line stands: the longer text beside it knows better.
fn level(rows: &mut [Known]) {
    let long = |r: &Row| r.words.iter().map(|w| w.text.chars().count()).sum::<usize>();
    let x = |r: &Row| r.words[0].left.midpoint(r.words[r.words.len() - 1].right);
    let firm: Vec<(f32, f32)> = rows.iter().filter(|r| long(&r.0) > 7).map(|r| (x(&r.0), r.0.base)).collect();
    for (r, look) in rows.iter_mut().filter(|r| long(&r.0) < 7) {
        let near = firm.iter().filter(|f| (f.1 - r.base).abs() < if long(r) < 3 { 0.6 } else { 0.38 } * look[0].size);
        if let Some(f) = near.min_by(|a, b| (a.0 - x(r)).abs().total_cmp(&(b.0 - x(r)).abs())) {
            r.base = f.1;
        }
    }
}

/// A short piece of a line leans like the longer one beside it.
fn one_slant(rows: &mut [Row]) {
    let long = |r: &Row| r.words.iter().map(|w| w.text.chars().count()).sum::<usize>();
    for i in 0..rows.len() {
        if rows[i].words.is_empty() || long(&rows[i]) > 9 {
            continue;
        }
        let r = &rows[i];
        let beside = |o: &&Row| {
            !o.words.is_empty() && long(o) > 2 * long(r) && (o.base - r.base).abs() < 0.3 * r.size && {
                let gap = (o.words[0].left - r.words[r.words.len() - 1].right)
                    .max(r.words[0].left - o.words[o.words.len() - 1].right);
                gap < 0.6 * r.size
            }
        };
        if let Some(italic) = rows.iter().find(beside).map(|o| o.italic) {
            rows[i].italic = italic;
        }
    }
}

pub(crate) fn page(mut seen: Seen) -> (Vec<Block>, [f32; 4]) {
    one_slant(&mut seen.rows);
    let looks = looks(&seen.rows);
    let mut rows: Vec<Known> = seen.rows.into_iter().zip(looks).filter(|(r, _)| !r.words.is_empty()).collect();
    level(&mut rows);
    // Cyrillic capitals look like large small letters: nobody writes a heading of one word without a capital.
    let usual = median(rows.iter().map(|r| (r.1[0].size, r.0.words.len() as f32)).collect()).unwrap_or(11.0);
    for (r, look) in &mut rows {
        if let [w] = &mut r.words[..]
            && w.text.chars().count() > 2
            && w.text.chars().all(char::is_lowercase)
            && look[0].size > 1.4 * usual
        {
            w.text = w.text.to_uppercase();
        }
    }
    let mut left = seen.width * 0.5 - 20.0;
    let mut right = seen.width * 0.5 + 20.0;
    let spans = rows
        .iter()
        .map(|(r, _)| (r.words[0].left, r.words[r.words.len() - 1].right))
        .chain(seen.rules.iter().map(|r| (r.left, r.right)))
        .chain(seen.grids.iter().map(|g| (g.xs[0], g.right())));
    for (a, b) in spans {
        (left, right) = (left.min(a), right.max(b));
    }
    let (left, right) = (left.clamp(4.0, seen.width / 2.0), right.clamp(seen.width / 2.0, seen.width - 4.0));
    let top = rows.iter().map(|(r, _)| r.base - r.size * 1.1);
    let top = top.chain(seen.grids.iter().map(Grid::top)).chain(seen.rules.iter().map(|r| r.top - 3.0));
    let top = top.fold(60.0, f32::min).clamp(6.0, 60.0);
    let bottom = 8.0;
    let mut cursor = top;
    let cuts = into_cells(&rows, &mut seen.grids, seen.cuts);
    let mut blocks: Vec<Block> = cuts.into_iter().map(Block::Picture).collect();
    let text = flow(rows, seen.grids, seen.rules, left, right, &mut cursor);
    blocks.extend(text);
    squeeze(&mut blocks, cursor - (seen.height - bottom - 2.0));
    (blocks, [left, seen.width - right, top, bottom])
}

/// A picture with text that lies at `place` of a page: its blocks for a text area as wide as the picture, the first
/// line counted from its top. `None` when there is too little text to prefer it to the picture.
pub(crate) fn inset(mut seen: Seen, place: &Rect) -> Option<Vec<Block>> {
    let letters: usize = seen.rows.iter().flat_map(|r| &r.words).map(|w| w.text.chars().count()).sum();
    if letters < 25 {
        return None;
    }
    one_slant(&mut seen.rows);
    let looks = looks(&seen.rows);
    let mut rows: Vec<Known> = seen.rows.into_iter().zip(looks).filter(|(r, _)| !r.words.is_empty()).collect();
    // Cyrillic capitals look like large small letters: nobody writes a heading of one word without a capital.
    let usual = median(rows.iter().map(|r| (r.1[0].size, r.0.words.len() as f32)).collect()).unwrap_or(11.0);
    for (r, look) in &mut rows {
        if let [w] = &mut r.words[..]
            && w.text.chars().count() > 2
            && w.text.chars().all(char::is_lowercase)
            && look[0].size > 1.4 * usual
        {
            w.text = w.text.to_uppercase();
        }
    }
    let mut blocks: Vec<Block> = Vec::new();
    for mut cut in seen.cuts {
        if let crate::blocks::Place::OnPage { left, top, .. } = &mut cut.place {
            *left += place.left;
            *top += place.top;
        }
        blocks.push(Block::Picture(cut));
    }
    let mut cursor = 0.0;
    let mut text = flow(rows, seen.grids, seen.rules, 0.0, seen.width, &mut cursor);
    moved(&mut text, place.left, place.top);
    blocks.extend(text);
    Some(blocks)
}

/// What was read inside a picture stands where the picture does.
fn moved(blocks: &mut [Block], x: f32, y: f32) {
    let (dx, dy) = (x.round() as i16, y.round() as i16);
    for b in blocks {
        match b {
            Block::Para(p) => {
                if let Some([l, t, r, b]) = &mut p.origin.at {
                    for (v, d) in [(l, dx), (t, dy), (r, dx), (b, dy)] {
                        *v = v.saturating_add(d);
                    }
                }
            }
            Block::Table(t) => {
                t.at = t.at.map(|at| [at[0] + x, at[1] + y]);
                t.rows.iter_mut().flatten().for_each(|c| moved(&mut c.blocks, x, y));
            }
            Block::Picture(_) => {}
        }
    }
}

/// How sure the whole page is, `mean` being the average of its letters. When most of the text stands in doubtful
/// paragraphs, marking them tells a person nothing: the page as a whole was read poorly. A few of them, however long,
/// are still a mark.
pub(crate) fn sure(blocks: &mut [Block], mean: f32) -> f32 {
    let (mut all, mut doubtful, mut marks) = (0, 0, 0);
    crate::blocks::each_paragraph(blocks, &mut |p| {
        let own: usize = p.runs.iter().map(|r| r.text.chars().filter(|c| c.is_alphanumeric()).count()).sum();
        all += own;
        if p.origin.doubt && own > 0 {
            doubtful += own;
            marks += 1;
        }
    });
    if marks > 3 && doubtful * 2 > all { mean.min(CLEAR - 0.01) } else { mean }
}

/// A digit that could not be read must stay in its row of the table. Tied to the sheet it would slip against another
/// name, because rows in Word are never exactly as high as on paper. The pictures of other places are returned.
fn into_cells(rows: &[Known], grids: &mut [Grid], cuts: Vec<Picture>) -> Vec<Picture> {
    let middle = |r: &Row| (r.words[0].left.midpoint(r.words[r.words.len() - 1].right), r.base - r.size * 0.3);
    let centre = |p: &Picture| match p.place {
        crate::blocks::Place::OnPage { left, top, .. } => Some((left + p.width / 2.0, top + p.height / 2.0)),
        crate::blocks::Place::Inline { .. } => None,
    };
    let inside = |c: &Rule, (x, y): (f32, f32)| x > c.left && x < c.right && y > c.top && y < c.bottom;
    let points: Vec<_> = cuts.iter().filter_map(centre).collect();
    let mut out = Vec::new();
    for mut p in cuts {
        let place = centre(&p).and_then(|at| {
            let (g, cell) = grids.iter_mut().find_map(|g| {
                let cell = g.cells().into_iter().find(|c| inside(c, at))?;
                Some((g, cell))
            })?;
            let crate::blocks::Place::OnPage { left, top, .. } = p.place else { return None };
            let fits = left > cell.left - 3.0
                && top > cell.top - 3.0
                && left + p.width < cell.right + 3.0
                && top + p.height < cell.bottom + 3.0;
            let alone = !rows.iter().any(|(r, _)| inside(&cell, middle(r)))
                && points.iter().filter(|q| inside(&cell, **q)).count() == 1;
            (fits && alone).then_some((g, cell, at, left, top))
        });
        let Some((g, cell, at, left, top)) = place else {
            out.push(p);
            continue;
        };
        // The row must not grow: a line of text keeps some room under a picture.
        let room = (cell.bottom - cell.top - 4.5).max(4.0);
        let k = (room / p.height).min(1.0);
        (p.width, p.height) = (p.width * k, p.height * k);
        let before = (top - cell.top).min(room - p.height).max(0.0);
        p.place = crate::blocks::Place::Inline { align: Align::Left, left: (left - cell.left).max(0.0), before };
        g.pictures.push((at, p));
    }
    out
}

/// One sheet is one page: what does not fit is taken from the empty places.
fn squeeze(blocks: &mut [Block], over: f32) {
    if over <= 0.0 {
        return;
    }
    let free = |b: &Block| if let Block::Para(p) = b { p.before } else { 0.0 };
    let all: f32 = blocks.iter().map(free).sum();
    let k = 1.0 - (over / all.max(1.0)).min(1.0);
    for b in blocks {
        if let Block::Para(p) = b {
            p.before *= k;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row as the recogniser gives it: words where Times New Roman of this size would put them.
    fn row(x: f32, base: f32, size: f32, text: &str) -> Row {
        let look = Look { size, ..Look::default() };
        let mut at = x;
        let words = text.split(' ').map(|w| {
            let (left, right) = (at, at + look.width(w));
            at = right + 0.25 * size;
            let ink = w.chars().map(|c| shape(c)[3]).sum::<f32>() * size * size / 10000.0;
            Word { text: w.to_string(), left, right, ink }
        });
        Row {
            words: words.collect(),
            base,
            size,
            italic: false,
            color: None,
            soiled: false,
            stamp: false,
            doubt: false,
        }
    }

    fn sheet(rows: Vec<Row>, rules: &[Rule]) -> (Vec<Block>, [f32; 4]) {
        let (grids, rules) = grids(rules, (595.0, 842.0));
        page(Seen { width: 595.0, height: 842.0, rows, grids, rules, cuts: Vec::new(), fields: vec![] })
    }

    #[test]
    fn a_table_of_names_and_values_is_not_two_halves() {
        let left = ["Имя и фамилия", "Дата рождения", "Место рождения", "Гражданство", "Номер паспорта", "Отец и мать"];
        let right =
            ["Chiara Bertolazzi", "The ninth of March", "In the town of Bergamo", "Italian", "None", "Both known"];
        let mut rows: Vec<Row> = Vec::new();
        for (i, (a, b)) in left.iter().zip(right).enumerate() {
            let mut whole = row(65.0, 211.0 + 18.0 * i as f32, 11.0, a);
            whole.words.extend(row(330.0, 0.0, 11.0, b).words);
            rows.push(whole);
        }
        let flat = |y: f32| Rule { left: 60.0, right: 545.0, top: y, bottom: y + 0.5 };
        let down = |x: f32, to: f32| Rule { left: x, right: x + 0.5, top: 197.0, bottom: to };
        let made = |rules: Vec<Rule>| {
            let (grids, rules) = grids(&rules, (595.0, 842.0));
            spread(&Seen {
                width: 595.0,
                height: 842.0,
                rows: rows.clone(),
                grids,
                rules,
                cuts: vec![],
                fields: vec![],
            })
        };
        assert!(made(Vec::new()).is_some());
        let mut rules: Vec<Rule> = (0..7).map(|i| flat(197.0 + 18.0 * i as f32)).collect();
        rules.extend([60.0, 300.0, 545.0].map(|x| down(x, 305.0)));
        assert!(made(rules).is_none());
    }

    #[test]
    fn letters_of_a_rim_leave_the_row_and_its_own_words_stay() {
        let words = |list: &[(&str, f32)]| -> Vec<Word> {
            let word = |(t, left): &(&str, f32)| Word { text: (*t).into(), left: *left, right: left + 30.0, ink: 1.0 };
            list.iter().map(word).collect()
        };
        let row = |list: &[(&str, f32)]| Row {
            words: words(list),
            base: 100.0,
            size: 11.0,
            italic: false,
            color: None,
            soiled: false,
            stamp: false,
            doubt: false,
        };
        let left = |list: &[(&str, f32)], ring: [i16; 4]| {
            let mut r = row(list);
            without_rim(&mut r, &[ring]);
            r.words.into_iter().map(|w| w.text).collect::<Vec<_>>().join(" ")
        };
        let torn = [("по", 40.0), ("звукуА", 80.0), ("*", 120.0), ("ЗАР", 160.0)];
        assert_eq!(left(&torn, [100, 50, 220, 170]), "по звуку");
        // Without a stamp there nothing is taken, and a sum in capitals under a stamp stays.
        assert_eq!(left(&torn, [300, 50, 400, 170]), "по звукуА * ЗАР");
        assert_eq!(left(&[("УНП", 110.0), ("ОАО", 150.0)], [100, 50, 220, 170]), "УНП ОАО");
    }

    #[test]
    fn a_line_broken_early_is_a_new_paragraph() {
        let text = |lines: &[&str]| {
            let rows = lines.iter().enumerate().map(|(i, t)| row(60.0, 100.0 + 14.0 * i as f32, 10.0, t)).collect();
            texts(&sheet(rows, &[]).0).len()
        };
        let form = [
            "Citizen Andrew Brown",
            "born on the fourteenth of March in the town of Millbrook near the river",
            "and citizen Helen Grey",
            "born on the second of November in the village of Rossington by the cold northern sea",
        ];
        assert_eq!(text(&form), 4);
        // Ordinary text: the next word had no room.
        let prose = [
            "The boat stays at the lower pier until the end of the season and then goes",
            "to the workshop, where the engine is taken apart and every worn part of it",
            "is replaced by a new one.",
        ];
        assert_eq!(text(&prose), 1);
        assert_eq!(text(&["About the boat", "and the repair", "of the pier"]), 1);
    }

    #[test]
    fn an_unread_digit_stays_in_its_cell() {
        let mut rules: Vec<Rule> = (0..4).map(|i| flat(100.0 + 14.0 * i as f32, 50.0, 300.0)).collect();
        rules.extend([50.0, 200.0, 300.0].map(|x| down(x, 100.0, 142.0)));
        let (grids, rules) = grids(&rules, (595.0, 842.0));
        let cut = |left: f32, top: f32| Picture {
            bytes: vec![],
            format: crate::blocks::Format::Png,
            width: 6.0,
            height: 11.0,
            place: crate::blocks::Place::OnPage { left, top, behind: true },
            what: crate::blocks::Content::default(),
        };
        // The second has a neighbour in its cell, the third lies under the table.
        let cuts = vec![cut(248.0, 115.5), cut(180.0, 129.5), cut(100.0, 300.0)];
        let rows = (0..3).map(|i| row(55.0, 111.0 + 14.0 * i as f32, 10.0, "Physics")).collect();
        let (blocks, _) = page(Seen { width: 595.0, height: 842.0, rows, grids, rules, cuts, fields: vec![] });
        assert_eq!(blocks.iter().filter(|b| matches!(b, Block::Picture(_))).count(), 2);
        let Some(Block::Table(t)) = blocks.iter().find(|b| matches!(b, Block::Table(_))) else { panic!() };
        let own = |r: usize| t.rows[r][1].blocks.iter().filter(|b| matches!(b, Block::Picture(_))).count();
        assert_eq!([own(0), own(1), own(2)], [0, 1, 0]);
    }

    fn flat(y: f32, left: f32, right: f32) -> Rule {
        Rect { left, right, top: y, bottom: y }
    }

    fn down(x: f32, top: f32, bottom: f32) -> Rule {
        Rect { left: x, right: x, top, bottom }
    }

    /// Texts in reading order; `|` stands between the cells of a row.
    fn texts(blocks: &[Block]) -> Vec<String> {
        let mut out = Vec::new();
        for b in blocks {
            match b {
                Block::Para(p) => out.push(p.runs.iter().map(|r| r.text.as_str()).collect::<String>()),
                Block::Table(t) => {
                    for r in &t.rows {
                        let cells: Vec<String> = r.iter().map(|c| texts(&c.blocks).join("/")).collect();
                        out.push(cells.join("|"));
                    }
                }
                Block::Picture(_) => {}
            }
        }
        out.retain(|t| !t.is_empty());
        out
    }

    fn sizes(blocks: &[Block], out: &mut Vec<f32>) {
        for b in blocks {
            match b {
                Block::Para(p) => out.extend(p.runs.iter().filter(|r| !r.text.is_empty()).map(|r| r.style.size)),
                Block::Table(t) => t.rows.iter().flatten().for_each(|c| sizes(&c.blocks, out)),
                Block::Picture(_) => {}
            }
        }
    }

    #[test]
    fn close_rows_never_mix_their_letters() {
        // The height of the letters is measured far too large, and the rows stand 8 points apart.
        let mut rows = vec![row(50.0, 100.0, 11.0, "О предоставлении"), row(50.0, 108.0, 11.0, "документов")];
        rows.iter_mut().for_each(|r| r.size = 26.0);
        let all = texts(&sheet(rows, &[]).0).join(" ");
        assert!(all.contains("О предоставлении") && all.contains("документов"), "{all}");
    }

    #[test]
    fn sizes_measured_with_an_error_become_a_few() {
        let rows = (0..12).map(|i| {
            let noise = [0.0, 0.4, -0.3, 0.2][i % 4];
            row(50.0, 100.0 + i as f32 * 14.0, 12.0 + noise, "Погода весной меняется быстро и без предупреждения")
        });
        let (blocks, _) = sheet(rows.collect(), &[]);
        let mut found = Vec::new();
        sizes(&blocks, &mut found);
        assert!(found.iter().all(|s| *s == found[0]) && (found[0] - 12.0).abs() <= 0.5, "{found:?}");
    }

    #[test]
    fn a_stroke_of_a_stamp_is_not_a_table() {
        let (tables, loose) = grids(&[flat(100.0, 50.0, 300.0), down(120.0, 90.0, 140.0)], (595.0, 842.0));
        assert!(tables.is_empty() && loose.len() == 1);
        // Neither is an underline crossed by a long letter, nor the frame of the whole sheet.
        let frame =
            [flat(20.0, 20.0, 575.0), flat(820.0, 20.0, 575.0), down(20.0, 20.0, 820.0), down(575.0, 20.0, 820.0)];
        let (tables, loose) = grids(&frame, (595.0, 842.0));
        assert!(tables.is_empty() && loose.is_empty());
    }

    #[test]
    fn a_table_keeps_its_merged_cells() {
        let mut rules = vec![flat(100.0, 50.0, 350.0), flat(120.0, 50.0, 350.0), flat(140.0, 150.0, 350.0)];
        rules.push(flat(160.0, 50.0, 200.0));
        // One border broken by dirt.
        rules.push(flat(160.0, 203.0, 350.0));
        rules.extend([
            down(50.0, 100.0, 160.0),
            down(150.0, 120.0, 160.0),
            down(250.0, 120.0, 160.0),
            down(350.0, 100.0, 160.0),
        ]);
        let put = [
            (160.0, 113.0, "Всего"),
            (55.0, 133.0, "Код"),
            (155.0, 133.0, "10"),
            (255.0, 133.0, "20"),
            (155.0, 153.0, "30"),
            (255.0, 153.0, "40"),
        ];
        let (blocks, _) = sheet(put.into_iter().map(|(x, y, t)| row(x, y, 11.0, t)).collect(), &rules);
        assert_eq!(texts(&blocks), ["Всего", "Код|10|20", "|30|40"]);
        let table = blocks.iter().find_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).unwrap();
        assert_eq!(
            (table.rows[0][0].span, table.rows[1][0].merge, table.rows[2][0].merge),
            (3, Some(true), Some(false))
        );
    }

    #[test]
    fn a_field_is_an_underlined_tab() {
        let rows = vec![row(50.0, 100.0, 11.0, "по специальности"), row(180.0, 100.0, 11.0, "Лечебное дело")];
        let (blocks, _) = sheet(rows, &[flat(102.0, 160.0, 400.0)]);
        assert_eq!(texts(&blocks), ["по специальности\t\tЛечебное дело\t"]);
        let Some(Block::Para(p)) = blocks.first() else { panic!() };
        let lined: Vec<(&str, bool)> = p.runs.iter().map(|r| (r.text.as_str(), r.style.underline)).collect();
        assert_eq!(lined, [("по специальности\t", false), ("\tЛечебное дело\t", true)]);
        assert!(!texts(&blocks).concat().contains('_'));
    }

    /// The texts of the paragraphs that a person is asked to read.
    fn doubted(blocks: &mut [Block]) -> Vec<String> {
        let mut out = Vec::new();
        crate::blocks::each_paragraph(blocks, &mut |p| {
            if p.origin.doubt {
                out.push(p.runs.iter().map(|r| r.text.as_str()).collect());
            }
        });
        out
    }

    #[test]
    fn a_doubt_stays_with_its_paragraph() {
        let doubt = |r: Row| Row { doubt: true, ..r };
        let long = "The buyer pays the whole sum of this contract within ten days of the day on which it";
        let mut blocks = sheet(
            vec![
                row(72.0, 100.0, 11.0, "Contract"),
                row(72.0, 140.0, 11.0, long),
                doubt(row(72.0, 153.0, 11.0, "was signed, that is 05.07.2024.")),
                row(72.0, 200.0, 11.0, "Signed by both sides"),
            ],
            &[],
        )
        .0;
        assert_eq!(doubted(&mut blocks), [format!("{long} was signed, that is 05.07.2024.")]);

        let mut lines: Vec<Rule> = [100.0, 130.0, 160.0].map(|y| flat(y, 72.0, 500.0)).to_vec();
        lines.extend([72.0, 280.0, 500.0].map(|x| down(x, 100.0, 160.0)));
        let cell = |x, y, text| row(x, y, 11.0, text);
        let rows = vec![
            cell(80.0, 118.0, "Number"),
            doubt(cell(290.0, 118.0, "1234567")),
            cell(80.0, 148.0, "Date"),
            cell(290.0, 148.0, "05.07.2024"),
        ];
        assert_eq!(doubted(&mut sheet(rows, &lines).0), ["1234567"], "the cell beside it is clear");
    }

    #[test]
    fn a_page_full_of_doubts_is_poor_as_a_whole() {
        let page = |doubts: usize| {
            let rows = (0..8).map(|n| {
                let r = row(72.0, 100.0 + 40.0 * n as f32, 11.0, "Number 1234567");
                Row { doubt: n < doubts, ..r }
            });
            sheet(rows.collect(), &[]).0
        };
        assert!(sure(&mut page(1), 0.97) > CLEAR && sure(&mut page(4), 0.97) > CLEAR);
        assert!(sure(&mut page(5), 0.97) < CLEAR);
        assert!(sure(&mut page(0), 0.85) < CLEAR, "many weak letters");
        let long = sheet(vec![Row { doubt: true, ..row(72.0, 100.0, 11.0, "Number 1234567") }], &[]).0;
        assert!(sure(&mut { long }, 0.97) > CLEAR, "one paragraph is marked by itself");
    }

    #[test]
    fn the_text_stands_where_it_stood() {
        let rows = vec![
            row(50.0, 100.0, 12.0, "Министерство"),
            row(50.0, 300.0, 12.0, "Директор"),
            row(50.0, 700.0, 12.0, "Исполнитель"),
        ];
        let (blocks, margins) = sheet(rows, &[]);
        let mut at = margins[2];
        let mut bases = Vec::new();
        for b in &blocks {
            let Block::Para(p) = b else { panic!() };
            let Pitch::Exact(pitch) = p.pitch else { panic!() };
            bases.push((at + p.before + FOOT * pitch).round());
            at += p.before + pitch;
        }
        assert_eq!(bases, [100.0, 300.0, 700.0]);
    }

    #[test]
    fn two_pages_on_one_sheet_stay_apart() {
        let mut rows = Vec::new();
        for i in 0..6 {
            let y = 100.0 + i as f32 * 14.0;
            rows.push(row(50.0, y, 11.0, "Левая сторона бланка"));
            rows.push(row(480.0, y, 11.0, "Правая сторона бланка"));
        }
        let (blocks, _) = page(Seen {
            width: 842.0,
            height: 595.0,
            rows,
            grids: vec![],
            rules: vec![],
            cuts: vec![],
            fields: vec![],
        });
        let all = texts(&blocks);
        assert_eq!(all.len(), 1, "{all:?}");
        let (left, right) = all[0].split_once('|').unwrap();
        assert!(!left.contains("Правая") && !right.contains("Левая"));
    }

    #[test]
    fn a_list_without_rules_is_a_table_with_a_row_for_each_line() {
        let mut rows = Vec::new();
        for (i, name) in
            ["Анатомия человека", "Биологическая химия", "Гистология и цитология", "Философия"].iter().enumerate()
        {
            let y = 100.0 + i as f32 * 15.0;
            rows.push(row(50.0, y, 10.0, name));
            rows.push(row(300.0, y, 10.0, "348/9,7"));
            rows.push(row(420.0, y, 10.0, "зачтено"));
        }
        let all = texts(&sheet(rows, &[]).0);
        assert_eq!(all.len(), 4, "{all:?}");
        assert_eq!(all[1], "Биологическая химия|348/9,7|зачтено");
    }

    #[test]
    fn two_columns_beside_a_table_stay_apart() {
        let mut rows = vec![row(150.0, 60.0, 14.0, "Большой заголовок журнала")];
        for i in 0..10 {
            let y = 100.0 + i as f32 * 14.0;
            rows.push(row(50.0, y, 10.0, "слева идёт свой рассказ о птицах"));
            if i > 3 {
                rows.push(row(320.0, y + 5.0, 10.0, "справа совсем другой текст о реке"));
            }
        }
        let (blocks, _) = page(Seen {
            width: 595.0,
            height: 842.0,
            rows,
            grids: vec![],
            rules: vec![],
            cuts: vec![],
            fields: vec![],
        });
        let sides = blocks.iter().find_map(|b| match b {
            Block::Table(t) => Some(t.rows[0].iter().map(|c| texts(&c.blocks).join(" ")).collect::<Vec<_>>()),
            _ => None,
        });
        let sides = sides.expect("two columns");
        assert!(sides[0].contains("слева") && !sides[0].contains("справа"), "{sides:?}");
        assert!(sides[1].contains("справа") && !sides[1].contains("слева"), "{sides:?}");
    }

    #[test]
    fn rules_under_rows_alone_make_a_table() {
        let mut rows = Vec::new();
        let mut rules = vec![flat(90.0, 50.0, 500.0)];
        for i in 0..6 {
            let y = 104.0 + i as f32 * 18.0;
            rows.push(row(52.0, y, 11.0, "Алгебра"));
            rows.push(row(300.0, y, 11.0, "120"));
            rows.push(row(420.0, y, 11.0, "зачёт"));
            rules.push(flat(y + 4.0, 50.0, 500.0));
        }
        let (blocks, _) = sheet(rows, &rules);
        let Some(Block::Table(t)) = blocks.iter().find(|b| matches!(b, Block::Table(_))) else { panic!() };
        assert_eq!((t.rows.len(), t.rows[0].len()), (6, 3));
    }

    #[test]
    fn a_paragraph_breaks_its_lines_as_on_the_sheet() {
        let mut rows =
            vec![row(85.0, 100.0, 12.0, "Садоводы нашего посёлка собрались утром у старого колодца на поляне")];
        rows.push(row(50.0, 114.0, 12.0, "и решили посадить вдоль дороги яблони, груши, вишни, сливы и липы"));
        rows.push(row(50.0, 128.0, 12.0, "до первых сильных холодов."));
        let (blocks, _) = sheet(rows, &[]);
        assert_eq!(texts(&blocks).len(), 1, "{:?}", texts(&blocks));
        let Some(Block::Para(p)) = blocks.first() else { panic!() };
        assert!(p.first > 30.0 && p.left < 1.0);
    }
}
