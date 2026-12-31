//! A translation is often longer than the original. On a hard page every text has its own place, so what grows would
//! run over its neighbours. Here the letters of such a box are set narrower and smaller until nothing is touched.
//!
//! Only boxes and tables that the program placed by itself are changed (`blocks::PLACED`), and only where the text is
//! no longer the text of the original. One question decides: do the new lines stand on something on which the old lines
//! did not stand? For this every page gets a map of its ink: lines of text, tables, and what is drawn in pictures.

use crate::blocks::PLACED;
use crate::docx::{DocxError, Package, attribute};
use crate::fonts;
use crate::xml::{self, Scanner, TokenKind};
use std::collections::BTreeMap;
use std::ops::Range;

const PART: &str = "word/document.xml";
/// Width and size of the letters, in hundredths: first narrower, then smaller, then a little narrower again.
const STEPS: [[u32; 2]; 13] = [
    [100, 100],
    [97, 100],
    [94, 100],
    [91, 100],
    [88, 100],
    [85, 100],
    [85, 96],
    [85, 92],
    [85, 88],
    [85, 84],
    [85, 80],
    [82, 80],
    [80, 80],
];
/// Half points: nothing is made smaller than 6 points.
const SMALLEST: f32 = 12.0;
/// Nothing grows into this strip along the edge of the sheet.
const EDGE: f32 = 8.0;
const EMU: f32 = 12700.0;
/// Differences of colour, of 255. Below the first a ground is even. Up to the second something is pale: it is not in
/// the way of a text that stood on such a pattern already.
const EVEN: i32 = 40;
const PALE: i32 = 90;
/// So many squares may be touched: a corner of a letter on the corner of a line is seen by nobody.
const CORNER: usize = 6;

/// A text that has no room even with the smallest letters. It is all there, but it stands over something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tight {
    /// From 1.
    pub page: usize,
    pub text: String,
}

// ------------------------------------------------------------ reading

#[derive(Debug, Default)]
struct Node<'a> {
    name: &'a str,
    open: Range<usize>,
    /// Text between the tags; only for a node without other nodes.
    inner: Range<usize>,
    kids: Vec<Node<'a>>,
}

impl<'a> Node<'a> {
    fn kid(&self, name: &str) -> Option<&Self> {
        self.kids.iter().find(|k| k.name == name)
    }

    fn path(&self, names: &[&str]) -> Option<&Self> {
        names.iter().try_fold(self, |n, name| n.kid(name))
    }

    /// The first one inside, however deep.
    fn find(&self, name: &str) -> Option<&Self> {
        self.kids.iter().find_map(|k| if k.name == name { Some(k) } else { k.find(name) })
    }

    fn all<'n>(&'n self, name: &str, out: &mut Vec<&'n Self>) {
        for k in &self.kids {
            if k.name == name {
                out.push(k);
            }
            k.all(name, out);
        }
    }

    fn number(&self, src: &str, key: &str) -> Option<f32> {
        attribute(src, &self.open, key)?.parse().ok()
    }

    /// The value of a property such as `<w:sz w:val="14"/>`.
    fn value(&self, src: &str, name: &str) -> Option<f32> {
        self.kid(name)?.number(src, "val")
    }

    fn is_on(&self, src: &str, name: &str) -> bool {
        self.kid(name).is_some_and(|k| !matches!(attribute(src, &k.open, "val"), Some("0" | "false" | "none")))
    }
}

fn tree(src: &str) -> Result<Node<'_>, DocxError> {
    let mut open: Vec<Node> = vec![Node::default()];
    for t in Scanner::new(src) {
        let t = t.map_err(|e| DocxError::BadXml { part: PART.to_string(), offset: e.offset })?;
        let node = || Node { name: t.name, open: t.range.clone(), inner: t.range.end..t.range.end, kids: vec![] };
        match t.kind {
            TokenKind::Open => open.push(node()),
            TokenKind::Empty => {
                if let Some(up) = open.last_mut() {
                    up.kids.push(node());
                }
            }
            TokenKind::Close if open.len() > 1 => {
                let mut done = open.pop().unwrap_or_default();
                done.inner.end = t.range.start;
                if let Some(up) = open.last_mut() {
                    up.kids.push(done);
                }
            }
            _ => {}
        }
    }
    Ok(open.into_iter().next().unwrap_or_default())
}

/// How a letter looks. Sizes are in half points, as in the file.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    font: String,
    bold: bool,
    size: f32,
    /// In hundredths.
    wide: f32,
    /// Added after every letter, in points.
    gap: f32,
    raised: bool,
}

impl Look {
    fn read(p: Option<&Node>, src: &str) -> Self {
        let p = p.unwrap_or(&NOTHING);
        let font = p.kid("w:rFonts").and_then(|f| attribute(src, &f.open, "ascii")).unwrap_or("Times New Roman");
        Self {
            font: xml::unescape(font),
            bold: p.is_on(src, "w:b"),
            size: p.value(src, "w:sz").unwrap_or(20.0),
            wide: p.value(src, "w:w").unwrap_or(100.0),
            gap: p.value(src, "w:spacing").unwrap_or(0.0) / 20.0,
            raised: p.kid("w:vertAlign").is_some(),
        }
    }

    fn with(&self, [wide, size]: [u32; 2]) -> Self {
        Self { size: smaller(self.size, size), wide: (self.wide * wide as f32 / 100.0).round(), ..self.clone() }
    }

    fn width(&self, c: char) -> f32 {
        let size = self.size / 2.0 * if self.raised { 0.65 } else { 1.0 };
        letter(&self.font, self.bold, c) * size * self.wide / 100.0 + self.gap
    }

    fn high(&self) -> f32 {
        fonts::line(&self.font).0 * self.size / 2.0
    }
}

static NOTHING: Node<'static> = Node { name: "", open: 0..0, inner: 0..0, kids: Vec::new() };

fn smaller(size: f32, to: u32) -> f32 {
    (size * to as f32 / 100.0).floor().max(size.min(SMALLEST))
}

/// The width of a letter for size 1. Letters that the tables do not have are as wide as the one they look like.
fn letter(font: &str, bold: bool, c: char) -> f32 {
    let like = match c {
        ' ' | '\u{a0}' => {
            return fonts::width(font, bold, '.').map_or(0.25, |w| if font == "Verdana" { 0.35 } else { w });
        }
        '\u{2009}' | '\u{202f}' => return 0.2,
        '—' | '№' | '…' | '→' | '←' => return 1.0,
        '–' | '«' | '»' | '“' | '”' | '„' => return 0.55,
        '’' | '‘' | '·' | '•' => return 0.33,
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'ą' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'ę' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'і' | 'ї' => 'i',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ў' => {
            if c == 'ў' {
                'у'
            } else {
                'u'
            }
        }
        'ç' => 'c',
        'ñ' => 'n',
        'ё' => 'е',
        'є' => 'э',
        'ґ' => 'г',
        'À' | 'Á' | 'Â' | 'Ä' => 'A',
        'È' | 'É' | 'Ê' | 'Ë' => 'E',
        'Ì' | 'Í' | 'І' | 'Ї' => 'I',
        'Ò' | 'Ó' | 'Ö' => 'O',
        'Ù' | 'Ú' | 'Ü' => 'U',
        'Ё' => 'Е',
        'Є' => 'Э',
        'Ґ' => 'Г',
        'Ў' => 'У',
        c => c,
    };
    fonts::width(font, bold, like).unwrap_or(if c.is_uppercase() { 0.75 } else { 0.6 })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Side {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone)]
struct Para {
    letters: Vec<(char, usize)>,
    looks: Vec<Look>,
    side: Side,
    /// Room at the left, at the right and before the first line, in points.
    room: [f32; 3],
    around: [f32; 2],
    /// The distance of the lines: times the font, or in points.
    pitch: f32,
    exact: bool,
    stops: Vec<f32>,
}

/// One line of text: from where, how wide, from where, how high.
type Line = [f32; 4];

#[derive(Debug, Default, Clone)]
struct Laid {
    lines: Vec<Line>,
    wide: f32,
    high: f32,
    /// Where the tables begin.
    tables: Vec<f32>,
    /// For every paragraph the words that were too long for a line, and for every turned cell whether it is too narrow.
    broken: Vec<usize>,
}

impl Para {
    fn read(p: &Node, src: &str) -> Self {
        let own = p.kid("w:pPr").unwrap_or(&NOTHING);
        let twips = |n: &str, key: &str| own.kid(n).and_then(|k| k.number(src, key)).unwrap_or(0.0) / 20.0;
        let exact = own.kid("w:spacing").and_then(|s| attribute(src, &s.open, "lineRule")) == Some("exact");
        let line = own.kid("w:spacing").and_then(|s| s.number(src, "line"));
        let mut out = Self {
            letters: vec![],
            looks: vec![Look::read(own.kid("w:rPr"), src)],
            side: match own.kid("w:jc").and_then(|k| attribute(src, &k.open, "val")) {
                Some("center") => Side::Middle,
                Some("right" | "end") => Side::Right,
                _ => Side::Left,
            },
            room: [
                twips("w:ind", "left"),
                twips("w:ind", "right"),
                twips("w:ind", "firstLine") - twips("w:ind", "hanging"),
            ],
            around: [twips("w:spacing", "before"), twips("w:spacing", "after")],
            pitch: line.map_or(1.0, |l| if exact { l / 20.0 } else { l / 240.0 }),
            exact,
            stops: own
                .kid("w:tabs")
                .map_or(vec![], |t| t.kids.iter().filter_map(|k| Some(k.number(src, "pos")? / 20.0)).collect()),
        };
        let mut runs = Vec::new();
        p.all("w:r", &mut runs);
        for r in runs {
            let n = out.looks.len();
            out.looks.push(Look::read(r.kid("w:rPr"), src));
            for k in &r.kids {
                match k.name {
                    "w:t" => out.letters.extend(xml::unescape(&src[k.inner.clone()]).chars().map(|c| (c, n))),
                    "w:br" => out.letters.push(('\n', n)),
                    "w:tab" => out.letters.push(('\t', n)),
                    _ => {}
                }
            }
        }
        out
    }

    fn text(&self) -> String {
        self.letters.iter().map(|l| l.0).collect()
    }

    /// Without a width every line is as long as it is written.
    fn lay(&self, width: Option<f32>, step: [u32; 2], out: &mut Laid) {
        let looks: Vec<Look> = self.looks.iter().map(|l| l.with(step)).collect();
        out.high += self.around[0];
        let room = width.map(|w| (w - self.room[0] - self.room[1]).max(1.0));
        let mut from = 0;
        let mut broken = 0;
        let mut first = self.room[2];
        loop {
            // Up to where this line goes, and the last place where it may end.
            let (mut at, mut wide, mut cut, mut full) = (from, first, None, false);
            while let Some((c, n)) = self.letters.get(at).copied() {
                if c == '\n' {
                    break;
                }
                let own = if c == '\t' {
                    self.stops.iter().find(|s| **s > wide + self.room[0]).map_or(4.0, |s| s - wide - self.room[0])
                } else {
                    looks[n].width(c)
                };
                if c == ' ' || c == '\t' {
                    cut = Some((at + 1, wide));
                } else if room.is_some_and(|r| wide + own > r + 0.3) && at > from {
                    full = true;
                    break;
                }
                wide += own;
                at += 1;
                if matches!(c, '-' | '–' | '—' | '/') && c != '/' {
                    cut = Some((at, wide));
                }
            }
            let next = match (full, cut) {
                (true, Some((next, end))) => {
                    wide = end;
                    next
                }
                (true, None) => {
                    broken += 1;
                    at
                }
                _ => at + 1,
            };
            let used = &self.letters[from..at.min(self.letters.len())];
            let high = used.iter().map(|l| looks[l.1].high()).fold(0.0, f32::max);
            let high = if high > 0.0 { high } else { looks[0].high() };
            let high = if self.exact { self.pitch * step[1] as f32 / 100.0 } else { high * self.pitch };
            let free = room.unwrap_or(wide) - wide;
            let shift = match self.side {
                Side::Left => 0.0,
                Side::Middle => free / 2.0,
                Side::Right => free,
            };
            if used.iter().any(|l| !l.0.is_whitespace()) {
                out.lines.push([self.room[0] + shift, out.high, wide, high]);
                out.wide = out.wide.max(wide + self.room[0]);
            }
            out.high += high;
            from = next;
            first = 0.0;
            if from >= self.letters.len() {
                break;
            }
        }
        out.high += self.around[1];
        out.broken.push(broken);
    }
}

#[derive(Debug, Clone)]
struct Cell {
    blocks: Vec<Block>,
    /// Columns.
    from: usize,
    span: usize,
    /// Continues the cell above.
    merged: bool,
    turned: bool,
}

#[derive(Debug, Clone)]
struct Table {
    widths: Vec<f32>,
    /// Both margins of a cell together.
    pad: f32,
    rows: Vec<(f32, Vec<Cell>)>,
}

#[derive(Debug, Clone)]
enum Block {
    Para(Para),
    Table(Table),
}

fn blocks(n: &Node, src: &str) -> Vec<Block> {
    n.kids
        .iter()
        .filter_map(|k| match k.name {
            "w:p" => Some(Block::Para(Para::read(k, src))),
            "w:tbl" => Some(Block::Table(Table::read(k, src))),
            _ => None,
        })
        .collect()
}

fn text(blocks: &[Block], out: &mut Vec<String>) {
    for b in blocks {
        match b {
            Block::Para(p) => out.push(p.text()),
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.1).for_each(|c| text(&c.blocks, out)),
        }
    }
}

fn lay(blocks: &[Block], width: Option<f32>, step: [u32; 2]) -> Laid {
    let mut out = Laid::default();
    for b in blocks {
        match b {
            Block::Para(p) => p.lay(width, step, &mut out),
            Block::Table(t) => {
                let (rows, broken) = t.lay(step);
                let wide = t.widths.iter().sum();
                out.broken.extend(broken);
                out.tables.push(out.high);
                // All of a table counts as ink.
                out.lines.push([0.0, out.high, wide, rows.iter().sum()]);
                out.high += rows.iter().sum::<f32>();
                out.wide = out.wide.max(wide);
            }
        }
    }
    out
}

impl Table {
    fn read(t: &Node, src: &str) -> Self {
        let widths = t
            .kid("w:tblGrid")
            .map_or(vec![], |g| g.kids.iter().filter_map(|c| Some(c.number(src, "w")? / 20.0)).collect());
        let row = |r: &Node| {
            let high = r.path(&["w:trPr", "w:trHeight"]).and_then(|h| h.number(src, "val")).unwrap_or(0.0) / 20.0;
            let mut from = 0;
            let cells = r.kids.iter().filter(|k| k.name == "w:tc").map(|c| {
                let own = c.kid("w:tcPr").unwrap_or(&NOTHING);
                let span = own.value(src, "w:gridSpan").unwrap_or(1.0) as usize;
                let merge = own.kid("w:vMerge");
                from += span;
                Cell {
                    blocks: blocks(c, src),
                    from: from - span,
                    span,
                    merged: merge.is_some_and(|m| attribute(src, &m.open, "val") != Some("restart")),
                    turned: own.kid("w:textDirection").is_some(),
                }
            });
            (high, cells.collect())
        };
        let margins = t.path(&["w:tblPr", "w:tblCellMar"]).unwrap_or(&NOTHING);
        let margin = |name| margins.kid(name).and_then(|m| m.number(src, "w")).unwrap_or(0.0) / 20.0;
        let pad = margin("w:left") + margin("w:right");
        Self { widths, pad, rows: t.kids.iter().filter(|k| k.name == "w:tr").map(row).collect() }
    }

    /// Heights of the rows, and how many words or turned lines have no room in their cells.
    fn lay(&self, step: [u32; 2]) -> (Vec<f32>, Vec<usize>) {
        let mut heights: Vec<f32> = self.rows.iter().map(|r| r.0).collect();
        let mut broken = Vec::new();
        for (n, (_, cells)) in self.rows.iter().enumerate() {
            for c in cells.iter().filter(|c| !c.merged) {
                let more = self.rows[n + 1..].iter();
                let more = more.take_while(|r| r.1.iter().any(|x| x.merged && x.from == c.from)).count();
                let wide: f32 = self.widths.iter().skip(c.from).take(c.span).sum();
                if c.turned {
                    let long: f32 = self.rows[n..=n + more].iter().map(|r| r.0).sum();
                    let laid = lay(&c.blocks, Some(long.max(1.0)), step);
                    broken.extend(laid.broken);
                    broken.push(usize::from(laid.high > wide + 1.0));
                    continue;
                }
                let laid = lay(&c.blocks, Some((wide - self.pad).max(1.0)), step);
                broken.extend(laid.broken);
                let above: f32 = heights[n..n + more].iter().sum();
                heights[n + more] = heights[n + more].max(laid.high - above);
            }
        }
        (heights, broken)
    }
}

/// Text along a circle: the middle of the text and half of its angle, clockwise from the right, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Arc {
    middle: f32,
    half: f32,
}

#[derive(Debug, Clone)]
struct Item {
    page: usize,
    /// Left, top, width and height on the sheet, before it is turned around its middle.
    place: [f32; 4],
    /// How the text runs: degrees clockwise.
    angle: f32,
    /// Written along the height of the box.
    upright: bool,
    inset: [f32; 2],
    wrap: bool,
    middle: bool,
    arc: Option<Arc>,
    /// The letters are stretched to the box, whatever their size is: so many times longer is the text now.
    filled: Option<f32>,
    /// A table on the sheet and not in a box.
    table: bool,
    blocks: Vec<Block>,
    range: Range<usize>,
}

impl Item {
    /// Length along the text and height across it.
    fn own(&self) -> [f32; 2] {
        let [_, _, w, h] = self.place;
        if self.upright { [h, w] } else { [w, h] }
    }

    fn text(&self) -> Vec<String> {
        let mut out = Vec::new();
        text(&self.blocks, &mut out);
        out
    }

    /// Handwriting in letter boxes: every letter stands in a square that is drawn, so its width must not change.
    fn squared(&self) -> bool {
        let wide = |p: &Para| p.looks.iter().any(|l| l.gap > 0.15 * l.size);
        self.blocks.iter().any(|b| matches!(b, Block::Para(p) if wide(p)))
    }

    fn side(&self) -> Side {
        match self.blocks.first() {
            Some(Block::Para(p)) => p.side,
            _ => Side::Left,
        }
    }

    /// The step, and whether the text may take a longer line than the box has.
    fn lay(&self, step: [u32; 2], long: bool) -> (Laid, [f32; 2]) {
        let own = self.own();
        if self.arc.is_some() {
            return (lay(&self.blocks, None, step), own);
        }
        if let Some(longer) = self.filled {
            let size = [own[0] * if long { longer.max(1.0) } else { 1.0 }, own[1]];
            let laid =
                Laid { lines: vec![[0.0, 0.0, size[0], size[1]]], wide: size[0], high: size[1], ..Laid::default() };
            return (laid, size);
        }
        let room = own[0] - 2.0 * self.inset[0];
        let mut laid = lay(&self.blocks, Some(room), step);
        let mut size = own;
        if !self.wrap || long {
            let free = lay(&self.blocks, None, step);
            if free.wide > room {
                size[0] = free.wide + 0.5 + 2.0 * self.inset[0];
            }
            laid = lay(&self.blocks, Some(size[0].max(room) - 2.0 * self.inset[0] + 1.0), step);
        }
        size[1] = size[1].max(laid.high + 2.0 * self.inset[1]);
        (laid, size)
    }

    /// The middle of the box when it has this size: the beginning of the text stays where it was.
    fn centre(&self, size: [f32; 2]) -> [f32; 2] {
        let [x, y, w, h] = self.place;
        let own = self.own();
        let (more, down) = (size[0] - own[0], size[1] - own[1]);
        let along = match self.side() {
            Side::Left => more / 2.0,
            Side::Middle => 0.0,
            Side::Right => -more / 2.0,
        };
        let across = if self.middle { 0.0 } else { down / 2.0 };
        let (sin, cos) = self.angle.to_radians().sin_cos();
        [x + w / 2.0 + along * cos - across * sin, y + h / 2.0 + along * sin + across * cos]
    }

    /// Calls `act` for every point of the sheet, one a point apart, on which the text stands. Accents and the room
    /// between two lines are not counted.
    fn points(&self, laid: &Laid, size: [f32; 2], act: &mut dyn FnMut(f32, f32)) {
        let [cx, cy] = self.centre(size);
        if let Some(arc) = self.arc {
            let (r, high) = (size[0] / 2.0, laid.lines.first().map_or(8.0, |l| l[3]));
            let half = arc.half.min((laid.wide / r.max(1.0) / 2.0).to_degrees());
            let steps = (half.to_radians() * 2.0 * r).ceil().max(1.0) as usize;
            for n in 0..=steps {
                let a = (arc.middle - half + 2.0 * half * n as f32 / steps as f32).to_radians();
                for d in 0..(high * 0.7) as usize {
                    act(cx + (r + d as f32) * a.cos(), cy + (r + d as f32) * a.sin());
                }
            }
            return;
        }
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let above = if self.middle { (size[1] - laid.high) / 2.0 } else { self.inset[1] };
        for (n, [x, y, w, h]) in laid.lines.iter().enumerate() {
            // Between two lines all counts: the edge of a ground could hide there, and the next line stands behind it.
            let (first, last) = (n == 0 && !self.table, n + 1 == laid.lines.len() && !self.table);
            let (top, bottom) = (y + if first { 0.2 * h } else { 0.0 }, y + if last { 0.88 * h } else { *h });
            for m in 0..=(bottom - top).max(0.0) as usize {
                for n in 0..=w.max(0.0) as usize {
                    let u = self.inset[0] + x + n as f32 - size[0] / 2.0;
                    let v = above + top + m as f32 - size[1] / 2.0;
                    act(cx + u * cos - v * sin, cy + u * sin + v * cos);
                }
            }
        }
    }
}

/// A picture on the sheet: its place and the name of its file.
type Picture = (usize, [f32; 4], String);

struct Pages<'a> {
    items: Vec<Item>,
    pictures: Vec<Picture>,
    /// Width and height of every section.
    sheets: Vec<[f32; 2]>,
    root: Node<'a>,
}

fn read<'a>(src: &'a str, pkg: &Package) -> Result<Pages<'a>, DocxError> {
    let root = tree(src)?;
    let links = pkg.get("word/_rels/document.xml.rels").map(|b| String::from_utf8_lossy(b).into_owned());
    let links = links.unwrap_or_default();
    let mut targets = BTreeMap::new();
    if let Ok(t) = tree(&links) {
        let mut all = Vec::new();
        t.all("Relationship", &mut all);
        for l in all {
            if let (Some(id), Some(to)) = (attribute(&links, &l.open, "Id"), attribute(&links, &l.open, "Target")) {
                targets.insert(id.to_string(), format!("word/{to}"));
            }
        }
    }
    let mut out = Pages { items: vec![], pictures: vec![], sheets: vec![], root: Node::default() };
    walk(&root, src, &targets, &mut out);
    out.root = root;
    Ok(out)
}

fn walk(n: &Node, src: &str, targets: &BTreeMap<String, String>, out: &mut Pages) {
    n.kids.iter().for_each(|k| visit(k, src, targets, out));
}

fn visit(k: &Node, src: &str, targets: &BTreeMap<String, String>, out: &mut Pages) {
    match k.name {
        "w:sectPr" => {
            let size = |key| k.kid("w:pgSz").and_then(|s| s.number(src, key)).unwrap_or(0.0) / 20.0;
            out.sheets.push([size("w"), size("h")]);
        }
        "wp:anchor" => anchor(k, src, targets, out),
        "w:tbl" => {
            if let Some(item) = placed(k, src, out.sheets.len()) {
                out.items.push(item);
            }
            walk(k, src, targets, out);
        }
        // The end of a section stands in the properties of its last paragraph, before the drawings of this paragraph.
        "w:p" => {
            let (own, rest): (Vec<&Node>, Vec<&Node>) = k.kids.iter().partition(|x| x.name == "w:pPr");
            rest.into_iter().chain(own).for_each(|x| visit(x, src, targets, out));
        }
        _ => walk(k, src, targets, out),
    }
}

fn placed(t: &Node, src: &str, page: usize) -> Option<Item> {
    let own = t.kid("w:tblPr")?;
    let mark = own.kid("w:tblDescription")?;
    if !attribute(src, &mark.open, "val")?.starts_with(PLACED) {
        return None;
    }
    let at = own.kid("w:tblpPr")?;
    let (x, y) = (at.number(src, "tblpX")? / 20.0, at.number(src, "tblpY")? / 20.0);
    let table = Table::read(t, src);
    let size = [table.widths.iter().sum(), table.lay(STEPS[0]).0.iter().sum()];
    Some(Item {
        page,
        place: [x, y, size[0], size[1]],
        angle: 0.0,
        upright: false,
        inset: [0.0; 2],
        wrap: true,
        middle: false,
        arc: None,
        filled: None,
        table: true,
        blocks: vec![Block::Table(table)],
        range: t.open.start..t.inner.end,
    })
}

fn anchor(a: &Node, src: &str, targets: &BTreeMap<String, String>, out: &mut Pages) {
    let page = out.sheets.len();
    let offset = |n| {
        let at = a.path(&[n, "wp:posOffset"])?;
        Some(src[at.inner.clone()].parse::<f32>().ok()? / EMU)
    };
    let size = |key| Some(a.kid("wp:extent")?.number(src, key)? / EMU);
    let place = (offset("wp:positionH"), offset("wp:positionV"), size("cx"), size("cy"));
    let (Some(x), Some(y), Some(w), Some(h)) = place else { return };
    let place = [x, y, w, h];
    if let Some(id) = a.find("a:blip").and_then(|b| attribute(src, &b.open, "embed")) {
        out.pictures.extend(targets.get(id).map(|t| (page, place, t.clone())));
        return;
    }
    let mark = a.kid("wp:docPr").and_then(|p| attribute(src, &p.open, "descr")).unwrap_or("");
    let (Some(text), Some(body)) = (a.find("w:txbxContent"), a.find("wps:bodyPr")) else { return };
    if !mark.starts_with(PLACED) {
        return;
    }
    let turned = a.find("a:xfrm").and_then(|t| t.number(src, "rot")).unwrap_or(0.0) / 60000.0;
    let (upright, more) = match attribute(src, &body.open, "vert") {
        Some("vert") => (true, 90.0),
        Some("vert270") => (true, 270.0),
        _ => (false, 0.0),
    };
    let inset = |key| body.number(src, key).unwrap_or(0.0) / EMU;
    let filled = body.kid("a:prstTxWarp").and_then(|w| attribute(src, &w.open, "prst")) == Some("textPlain");
    let arc = body.kid("a:prstTxWarp").filter(|_| !filled).and_then(|w| {
        let begin = w.find("a:gd").and_then(|g| attribute(src, &g.open, "fmla"))?;
        let begin = begin.trim_start_matches("val ").parse::<f32>().ok()? / 60000.0;
        // The other way round of `blocks::shape`.
        Some(match attribute(src, &w.open, "prst")? {
            "textArchUp" => Arc { middle: 270.0 + turned, half: (270.0 - begin).rem_euclid(360.0) },
            "textArchDown" => Arc { middle: 90.0 + turned, half: (90.0 - begin).rem_euclid(360.0) },
            _ => Arc { middle: turned, half: 180.0 },
        })
    });
    out.items.push(Item {
        page,
        place,
        angle: turned + more,
        upright,
        inset: [inset("lIns"), inset("tIns")],
        wrap: attribute(src, &body.open, "wrap") != Some("none"),
        middle: attribute(src, &body.open, "anchor") == Some("ctr"),
        arc,
        filled: filled.then_some(1.0),
        table: false,
        blocks: blocks(text, src),
        range: a.open.start..a.inner.end,
    });
}

// ------------------------------------------------------------ the map of a page

/// How many things stand on every square of one point.
struct Map {
    wide: usize,
    high: usize,
    ink: Vec<u16>,
    /// Something pale is drawn here.
    pale: Vec<bool>,
}

impl Map {
    fn new([w, h]: [f32; 2]) -> Self {
        let (wide, high) = (w.clamp(1.0, 4000.0) as usize, h.clamp(1.0, 4000.0) as usize);
        Self { wide, high, ink: vec![0; wide * high], pale: vec![false; wide * high] }
    }

    fn square(&self, x: f32, y: f32) -> Option<usize> {
        let inside = x >= 0.0 && y >= 0.0 && (x as usize) < self.wide && (y as usize) < self.high;
        inside.then(|| y as usize * self.wide + x as usize)
    }

    fn squares(&self, item: &Item, laid: &Laid, size: [f32; 2]) -> Vec<usize> {
        let mut out = Vec::new();
        item.points(laid, size, &mut |x, y| out.extend(self.square(x, y)));
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Where something is drawn: a square in which the colour changes. An even ground is free.
    fn picture(&mut self, place: [f32; 4], bytes: &[u8]) {
        let Ok(image) = image::load_from_memory(bytes) else { return };
        let image = image.into_rgba8();
        let [x, y, w, h] = place;
        let (iw, ih) = image.dimensions();
        if w <= 0.0 || h <= 0.0 || iw == 0 || ih == 0 {
            return;
        }
        let shown = |px: u32, py: u32| {
            let p = image.get_pixel(px.min(iw - 1), py.min(ih - 1)).0;
            let a = i32::from(p[3]);
            [0, 1, 2].map(|i| (i32::from(p[i]) * a + 255 * (255 - a)) / 255)
        };
        let across = |at: f32| ((at - x) / w * iw as f32).max(0.0) as u32;
        let down = |at: f32| ((at - y) / h * ih as f32).max(0.0) as u32;
        for sy in y.max(0.0) as usize..((y + h).max(0.0).ceil() as usize).min(self.high) {
            for sx in x.max(0.0) as usize..((x + w).max(0.0).ceil() as usize).min(self.wide) {
                let (left, right) = (across(sx as f32), across(sx as f32 + 1.0).max(across(sx as f32) + 1));
                let (top, bottom) = (down(sy as f32), down(sy as f32 + 1.0).max(down(sy as f32) + 1));
                let first = shown(left, top);
                let far = |c: [i32; 3]| (0..3).map(|i| (c[i] - first[i]).abs()).max().unwrap_or(0);
                let most = (top..=bottom).flat_map(|py| (left..=right).map(move |px| (px, py)));
                let most = most.map(|(px, py)| far(shown(px, py))).max().unwrap_or(0);
                let at = sy * self.wide + sx;
                self.ink[at] += u16::from(most > PALE);
                self.pale[at] |= (EVEN..=PALE).contains(&most);
            }
        }
    }
}

// ------------------------------------------------------------ choosing

/// One box of the finished document while its letters are chosen.
struct Choice {
    before: Item,
    after: Item,
    changed: bool,
    /// Squares of the old text: they were never free, and nobody minds.
    old: Vec<usize>,
    /// Pictures or boxes stand on this table: its rows must keep their places.
    covered: bool,
    /// The old text stood on a pale pattern.
    on_pattern: bool,
    /// The words that were broken already in the original.
    broken: Vec<usize>,
    /// Where the tables in this box begin.
    tables: Vec<f32>,
    /// What is on the map now.
    now: Vec<usize>,
    step: usize,
    size: [f32; 2],
    fits: bool,
}

/// A box at one step.
struct Attempt {
    step: usize,
    size: [f32; 2],
    squares: Vec<usize>,
    lines: usize,
    /// How much is wrong: 0 when nothing is touched.
    cost: usize,
}

/// So many times longer a text may be than the box that it fills.
const SQUEEZED: f32 = 1.5;

impl Choice {
    fn attempt(&self, map: &Map, step: usize, long: bool) -> Attempt {
        let item = &self.after;
        let (laid, size) = item.lay(STEPS[step], long);
        let squares = map.squares(item, &laid, size);
        if let Some(arc) = item.arc {
            let line = arc.half.to_radians() * item.own()[0];
            let was = lay(&self.before.blocks, None, STEPS[0]).wide;
            let over = (laid.wide - line.max(was)).max(0.0).ceil() as usize;
            return Attempt { step, size, squares, lines: 1, cost: over };
        }
        let sheet = [map.wide as f32 - EDGE, map.high as f32 - EDGE];
        let on = |s: &&usize| {
            let (x, y) = ((**s % map.wide) as f32, (**s / map.wide) as f32);
            map.ink[**s] > 0
                || map.pale[**s] && !self.on_pattern
                || x < EDGE
                || y < EDGE
                || x > sheet[0]
                || y > sheet[1]
        };
        let touched = squares.iter().filter(|s| self.old.binary_search(s).is_err()).filter(on).count();
        let touched = if touched <= CORNER { 0 } else { touched };
        let old = self.broken.iter().copied().chain(std::iter::repeat(0));
        let broken: usize = laid.broken.iter().zip(old).map(|(n, o)| n.saturating_sub(o)).sum();
        // Pictures and boxes that stand on a table would no longer be on their row.
        let mut moved = 0.0;
        if self.covered {
            moved = laid.tables.iter().zip(&self.tables).map(|(n, o)| (n - o).abs()).fold(0.0, f32::max);
            if item.table {
                moved = f32::max(moved, size[1] - item.own()[1]);
            }
        }
        // Letters squeezed more than this are hard to read.
        let squeezed = item.filled.is_some_and(|longer| !long && longer > SQUEEZED);
        let moved = if squeezed { f32::max(moved, size[0]) } else { moved };
        let moved = if moved > 1.5 { (moved * 20.0) as usize } else { 0 };
        Attempt { step, size, squares, lines: laid.lines.len(), cost: touched + 100 * broken + moved }
    }

    fn choose(&mut self, map: &mut Map, steps: &[usize]) {
        self.now.iter().for_each(|s| map.ink[*s] = map.ink[*s].saturating_sub(1));
        // What stood on one line stays on one line when a little narrower letters are enough.
        let lines = self.before.lay(STEPS[0], false).0.lines.len();
        let written = self.before.blocks.iter().filter(|b| matches!(b, Block::Para(p) if !p.text().trim().is_empty()));
        let each = self.after.wrap && self.after.arc.is_none() && lines == written.count();
        let narrow = steps.iter().filter(|n| each && STEPS[**n][0] >= 88).map(|n| self.attempt(map, *n, lines == 1));
        let mut best = narrow.into_iter().find(|a| a.cost == 0 && a.lines <= lines);
        for n in steps {
            if best.as_ref().is_some_and(|b| b.cost == 0) {
                break;
            }
            // When nothing fits, smaller letters must be worth it.
            let new = self.attempt(map, *n, false);
            if best.as_ref().is_none_or(|b| new.cost * 10 < b.cost * 9) {
                best = Some(new);
            }
        }
        if let Some(found) = best {
            self.fits = found.cost == 0;
            (self.step, self.size, self.now) = (found.step, found.size, found.squares);
        }
        self.now.iter().for_each(|s| map.ink[*s] += 1);
    }

    /// Titles of one level look the same: font, weight and size.
    fn level(&self, usual: f32) -> Option<(String, bool, u32)> {
        let [Block::Para(p)] = self.before.blocks.as_slice() else { return None };
        let mut own = p.letters.iter().filter(|l| l.0.is_alphabetic()).map(|l| &p.looks[l.1]);
        let first = own.next()?;
        let title = first.size >= 1.25 * usual && self.before.angle == 0.0 && self.before.arc.is_none();
        let title = title && self.before.filled.is_none();
        (title && own.all(|l| (l.size, l.bold) == (first.size, first.bold)))
            .then(|| (first.font.clone(), first.bold, first.size as u32))
    }
}

/// The size of most letters in the boxes.
fn usual(items: &[Item]) -> f32 {
    fn count(blocks: &[Block], out: &mut BTreeMap<u32, usize>) {
        for b in blocks {
            match b {
                Block::Para(p) => p.letters.iter().for_each(|l| *out.entry(p.looks[l.1].size as u32).or_default() += 1),
                Block::Table(t) => t.rows.iter().flat_map(|r| &r.1).for_each(|c| count(&c.blocks, out)),
            }
        }
    }
    let mut all = BTreeMap::new();
    items.iter().for_each(|i| count(&i.blocks, &mut all));
    all.into_iter().max_by_key(|a| a.1).map_or(20.0, |a| a.0 as f32)
}

/// Makes the grown texts of `out` fit; `source` is the document before it was translated. What still has no room is
/// returned.
pub(crate) fn fit(out: &mut Package, source: &Package) -> Result<Vec<Tight>, DocxError> {
    let (Ok(old), Ok(new)) = (source.part_str(PART), out.part_str(PART)) else { return Ok(vec![]) };
    if !old.contains(PLACED) || old == new {
        return Ok(vec![]);
    }
    let (before, after) = (read(old, source)?, read(new, out)?);
    // The translator's paragraphs never bring a box of the program with them, so both have the same boxes.
    if before.items.len() != after.items.len() {
        return Ok(vec![]);
    }
    let usual = usual(&before.items);
    let mut tight = Vec::new();
    let mut edits = Vec::new();
    let mut all: Vec<Choice> = before
        .items
        .iter()
        .zip(&after.items)
        .map(|(b, a)| {
            let mut a = a.clone();
            if a.filled.is_some() {
                let long = |i: &Item| lay(&i.blocks, None, STEPS[0]).wide.max(1.0);
                a.filled = Some(long(&a) / long(b));
            }
            let (laid, size) = b.lay(STEPS[0], false);
            Choice {
                changed: b.text() != a.text(),
                before: b.clone(),
                after: a,
                old: vec![],
                covered: false,
                on_pattern: false,
                tables: laid.tables,
                broken: laid.broken,
                now: vec![],
                step: 0,
                size,
                fits: true,
            }
        })
        .collect();
    let mut maps: Vec<Option<Map>> = before.sheets.iter().map(|_| None).collect();
    for (page, map) in maps.iter_mut().enumerate() {
        if !all.iter().any(|c| c.changed && c.before.page == page) {
            continue;
        }
        let mut own = Map::new(before.sheets[page]);
        for (_, place, file) in before.pictures.iter().filter(|p| p.0 == page) {
            if let Some(bytes) = source.get(file) {
                own.picture(*place, bytes);
            }
        }
        for c in all.iter_mut().filter(|c| c.before.page == page) {
            let (laid, size) = c.before.lay(STEPS[0], false);
            c.old = own.squares(&c.before, &laid, size);
            c.on_pattern = c.old.iter().filter(|s| own.pale[**s]).count() * 50 > c.old.len();
            c.now.clone_from(&c.old);
            c.now.iter().for_each(|s| own.ink[*s] += 1);
        }
        // The middle of every picture and of every text, with the box that it belongs to.
        let drawn = before.pictures.iter().filter(|p| p.0 == page);
        let mut middles: Vec<(Option<usize>, usize)> =
            drawn.filter_map(|(_, [x, y, w, h], _)| Some((None, own.square(x + w / 2.0, y + h / 2.0)?))).collect();
        middles.extend(all.iter().enumerate().filter(|(_, c)| c.before.page == page).filter_map(|(n, c)| {
            let sum = |part: fn(usize, usize) -> usize| c.old.iter().map(|s| part(*s, own.wide)).sum::<usize>();
            let count = c.old.len();
            let (x, y) = (sum(|s, w| s % w).checked_div(count)?, sum(|s, w| s / w).checked_div(count)?);
            Some((Some(n), y * own.wide + x))
        }));
        for (n, c) in all.iter_mut().enumerate().filter(|(_, c)| c.before.page == page) {
            let holds = c.before.blocks.iter().any(|b| matches!(b, Block::Table(_)));
            c.covered = holds && middles.iter().any(|m| m.0 != Some(n) && c.old.binary_search(&m.1).is_ok());
        }
        *map = Some(own);
    }
    let every: Vec<usize> = (0..STEPS.len()).collect();
    for c in all.iter_mut().filter(|c| c.changed) {
        if let Some(Some(map)) = maps.get_mut(c.before.page) {
            let steps = if c.before.squared() || c.before.filled.is_some() { &every[..1] } else { &every[..] };
            c.choose(map, steps);
        }
    }
    let mut levels: BTreeMap<(String, bool, u32), u32> = BTreeMap::new();
    for c in all.iter().filter(|c| c.changed) {
        if let Some(level) = c.level(usual) {
            let size = levels.entry(level).or_insert(100);
            *size = (*size).min(STEPS[c.step][1]);
        }
    }
    for c in &mut all {
        let Some(size) = c.level(usual).and_then(|l| levels.get(&l).copied()) else { continue };
        // The narrower letters of the last steps are for the smallest size only.
        let steps: Vec<usize> = every.iter().copied().filter(|n| STEPS[*n][1] == size).collect();
        if let (true, Some(Some(map))) = (STEPS[c.step][1] != size, maps.get_mut(c.before.page)) {
            c.choose(map, &steps);
        }
    }
    let mut spots = Vec::new();
    boxes(&after.root, &mut spots);
    for c in &all {
        if !c.fits {
            tight.push(Tight { page: page(old, &c.before), text: c.after.text().join(" ") });
        }
        if c.step > 0 || c.changed {
            let Some(node) = spots.iter().find(|n| n.open.start == c.after.range.start) else { continue };
            write(node, new, c, &mut edits);
        }
    }
    if !edits.is_empty() {
        let new = xml::splice(new, edits);
        out.set(PART, new.into_bytes());
    }
    tight.sort_by_key(|t| t.page);
    Ok(tight)
}

/// A text outside its box is not seen, and nobody misses it. So no box is smaller than its text, whatever counted wrong
/// before.
pub(crate) fn hold(out: &mut Package) {
    let edited = || {
        let src = out.part_str(PART).ok().filter(|s| s.contains(PLACED))?;
        let pages = read(src, out).ok()?;
        let mut spots = Vec::new();
        boxes(&pages.root, &mut spots);
        let mut edits = Vec::new();
        for item in pages.items.iter().filter(|i| !i.table) {
            let (_, size) = item.lay(STEPS[0], false);
            let node = spots.iter().find(|n| n.open.start == item.range.start);
            node.into_iter().for_each(|n| resize(n, src, item, size, &mut edits));
        }
        (!edits.is_empty()).then(|| xml::splice(src, edits))
    };
    if let Some(new) = edited() {
        out.set(PART, new.into_bytes());
    }
}

/// The page of the PDF stands in the mark; a section may have more than one page, so its number says less.
fn page(src: &str, item: &Item) -> usize {
    let own = &src[item.range.clone()];
    let number = own.find(PLACED).map(|at| &own[at + PLACED.len()..]);
    let digits = number.map(|n| n.chars().take_while(char::is_ascii_digit).collect::<String>());
    digits.and_then(|d| d.parse().ok()).unwrap_or(item.page + 1)
}

fn boxes<'n, 'a>(n: &'n Node<'a>, out: &mut Vec<&'n Node<'a>>) {
    for k in &n.kids {
        if matches!(k.name, "wp:anchor" | "w:tbl") {
            out.push(k);
        }
        boxes(k, out);
    }
}

fn write(n: &Node, src: &str, c: &Choice, edits: &mut Vec<(Range<usize>, String)>) {
    let mut set = |tag: &Node, key: &str, to: String| {
        let found = xml::attributes(src, tag.open.clone()).into_iter().find(|a| a.0 == key);
        if let Some((_, place)) = found.filter(|(_, p)| src[p.clone()] != *to) {
            edits.push((place, to));
        }
    };
    let step = STEPS[c.step];
    let mut wider = Vec::new();
    if c.step > 0 {
        let mut looks = Vec::new();
        n.all("w:rPr", &mut looks);
        for l in looks {
            let now = Look::read(Some(l), src).with(step);
            for name in ["w:sz", "w:szCs"] {
                if let Some(k) = l.kid(name) {
                    set(k, "w:val", format!("{}", now.size));
                }
            }
            match (l.kid("w:w"), l.kid("w:sz")) {
                (Some(k), _) => set(k, "w:val", format!("{}", now.wide)),
                (None, Some(size)) => {
                    wider.push((size.open.start..size.open.start, format!("<w:w w:val=\"{}\"/>", now.wide)));
                }
                _ => {}
            }
        }
        let mut lines = Vec::new();
        n.all("w:pPr", &mut lines);
        for s in lines.iter().filter_map(|l| l.kid("w:spacing")) {
            let exact = attribute(src, &s.open, "lineRule") == Some("exact");
            if let Some(line) = s.number(src, "line").filter(|_| exact) {
                set(s, "w:line", format!("{}", (line * step[1] as f32 / 100.0).round()));
            }
        }
    }
    edits.extend(wider);
    resize(n, src, &c.after, c.size, edits);
}

/// What does not fit a box is cut off, so the box grows with its text. A table grows by itself.
fn resize(n: &Node, src: &str, item: &Item, size: [f32; 2], edits: &mut Vec<(Range<usize>, String)>) {
    let own = item.own();
    let grown = size[0] > own[0] + 0.1 || size[1] > own[1] + 0.1;
    if !grown || item.table || item.arc.is_some() {
        return;
    }
    let [x, y] = item.centre(size);
    let [w, h] = if item.upright { [size[1], size[0]] } else { size };
    let emu = |v: f32| format!("{}", (f64::from(v) * f64::from(EMU)).round() as i64);
    for tag in [n.kid("wp:extent"), n.find("a:ext")].into_iter().flatten() {
        for (key, to) in [("cx", emu(w)), ("cy", emu(h))] {
            let found = xml::attributes(src, tag.open.clone()).into_iter().find(|a| a.0 == key);
            edits.extend(found.filter(|(_, p)| src[p.clone()] != *to).map(|(_, place)| (place, to)));
        }
    }
    for (name, at) in [("wp:positionH", x - w / 2.0), ("wp:positionV", y - h / 2.0)] {
        if let Some(k) = n.path(&[name, "wp:posOffset"]) {
            edits.push((k.inner.clone(), emu(at)));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::blocks::{self, Block, Frame, Origin, Para, Path, Run, Section, Style};
    use crate::pdf::Rect;

    const LONG: &str = "a caption that became very much longer than it was";

    fn para(text: &str, size: f32) -> Block {
        let style = Style { font: "Arial", size, ..Style::default() };
        let origin = Origin { pages: Some((6, 6)), ..Origin::default() };
        Block::Para(Para { runs: vec![Run { text: text.into(), style }], origin, ..Para::default() })
    }

    fn at([left, top, w, h]: [f32; 4], text: &str, size: f32) -> Frame {
        let rect = Rect { left, top, right: left + w, bottom: top + h };
        Frame { rect, blocks: vec![para(text, size)], ..Frame::default() }
    }

    fn sheet(frames: Vec<Frame>) -> Package {
        let blocks = frames.into_iter().map(Block::Frame).chain([para("the body", 10.0)]).collect();
        let s = Section { blocks, width: 595.0, height: 842.0, margins: [40.0; 4], ..Section::default() };
        blocks::write(&[s]).0
    }

    /// A page with these texts in boxes, one below another, and one line outside them.
    pub(crate) fn placed(texts: &[&str]) -> Package {
        sheet((0u8..).zip(texts).map(|(n, t)| at([50.0, 50.0 + 60.0 * f32::from(n), 300.0, 14.0], t, 10.0)).collect())
    }

    /// The document with other texts, made to fit.
    fn done(source: &Package, new: &[(&str, &str)]) -> (String, Vec<Tight>) {
        let mut out = source.clone();
        let mut text = out.part_str(PART).unwrap().to_string();
        for (from, to) in new {
            assert!(text.contains(&format!(">{from}<")), "{from}");
            text = text.replace(&format!(">{from}<"), &format!(">{to}<"));
        }
        out.set(PART, text.into_bytes());
        let tight = fit(&mut out, source).unwrap();
        (out.part_str(PART).unwrap().to_string(), tight)
    }

    /// Size, width of the letters and width of the box that holds this text.
    fn look(xml: &str, text: &str) -> (f32, f32, f32) {
        let end = xml.find(&format!(">{text}<")).unwrap();
        let last = |key: &str| {
            let from = xml[..end].rfind(key)? + key.len();
            xml[from..].split('"').next()?.parse::<f32>().ok()
        };
        let run = xml[..end].rfind("<w:r>").unwrap();
        let wide = if xml[run..end].contains("<w:w ") { last("<w:w w:val=\"").unwrap() } else { 100.0 };
        (last("<w:sz w:val=\"").unwrap() / 2.0, wide, last("<wp:extent cx=\"").unwrap() / EMU)
    }

    /// The boxes whose text is not seen as a whole.
    fn hidden(p: &Package) -> usize {
        let src = p.part_str(PART).unwrap();
        let pages = read(src, p).unwrap();
        let cut = |i: &&super::Item| {
            let ([w, h], (_, size)) = (i.own(), i.lay(super::STEPS[0], false));
            !i.table && (size[0] > w + 0.2 || size[1] > h + 0.2)
        };
        pages.items.iter().filter(cut).count()
    }

    #[test]
    fn every_text_is_seen_in_its_box() {
        let turned = |f: Frame, angle, turn| Frame { angle, turn, ..f };
        let small = [100.0, 100.0, 40.0, 8.0];
        let lines = "one\ntwo\nthree";
        let mut p = sheet(vec![
            at(small, LONG, 10.0),
            at(small, lines, 10.0),
            Frame { wrap: true, ..at([100.0, 200.0, 80.0, 8.0], LONG, 10.0) },
            turned(at(small, LONG, 10.0), 12.0, blocks::Turn::None),
            turned(at([300.0, 300.0, 8.0, 40.0], lines, 10.0), 0.0, blocks::Turn::Up),
            at([300.0, 500.0, 100.0, 40.0], "short", 10.0),
        ]);
        assert_eq!(hidden(&p), 5);
        let before = p.part_str(PART).unwrap().to_string();
        super::hold(&mut p);
        assert_eq!(hidden(&p), 0);
        // The beginning stays where it was, and what fits is not touched.
        let place = |s: &str| read(s, &p).unwrap().items.iter().map(|i| i.place).collect::<Vec<_>>();
        let (old, new) = (place(&before), place(p.part_str(PART).unwrap()));
        assert_eq!(old[5], new[5]);
        assert!((old[0][0] - new[0][0]).abs() < 0.1 && (old[1][1] - new[1][1]).abs() < 0.1);
    }

    #[test]
    fn what_nobody_changed_stays_byte_for_byte() {
        // The two captions stand over each other already in the original.
        let source =
            sheet(vec![at([50.0, 100.0, 60.0, 12.0], "one", 10.0), at([52.0, 103.0, 60.0, 12.0], "two", 10.0)]);
        let (text, tight) = done(&source, &[]);
        assert_eq!(text, source.part_str(PART).unwrap());
        assert!(tight.is_empty());
        // The body is not in a box, and the boxes are as they were.
        let (text, tight) = done(&source, &[("the body", LONG)]);
        assert_eq!(text, source.part_str(PART).unwrap().replace("the body", LONG));
        assert!(tight.is_empty());
    }

    #[test]
    fn a_document_of_the_person_is_not_touched() {
        let own = sheet(vec![at([50.0, 100.0, 30.0, 12.0], "one", 10.0), at([82.0, 100.0, 60.0, 12.0], "two", 10.0)]);
        let theirs = own.part_str(PART).unwrap().replace(PLACED, "Text Box ");
        let mut source = own.clone();
        source.set(PART, theirs.clone().into_bytes());
        let (text, tight) = done(&source, &[("one", LONG)]);
        assert_eq!(text, theirs.replace(">one<", &format!(">{LONG}<")));
        assert!(tight.is_empty());
    }

    #[test]
    fn boxes_of_the_last_paragraph_belong_to_its_own_page() {
        let sheet = |text: &str| Section {
            blocks: vec![Block::Frame(at([50.0, 100.0, 30.0, 12.0], text, 10.0)), para("the body", 10.0)],
            width: 595.0,
            height: 842.0,
            ..Section::default()
        };
        let source = blocks::write(&[sheet("one"), sheet("two")]).0;
        let pages = read(source.part_str(PART).unwrap(), &source).unwrap();
        assert_eq!(pages.items.iter().map(|i| i.page).collect::<Vec<_>>(), [0, 1]);
    }

    #[test]
    fn a_title_becomes_a_little_narrower_before_it_takes_a_second_line() {
        let wide = lay(&[super::Block::Para(sample(LONG))], None, STEPS[0]).wide;
        let title = Frame { wrap: true, ..at([50.0, 100.0, wide * 0.93, 700.0], "one", 10.0) };
        let source = sheet(vec![title, at([50.0 + wide * 0.93, 100.0, 60.0, 12.0], "two", 10.0)]);
        let (text, tight) = done(&source, &[("one", LONG)]);
        let (size, wide, _) = look(&text, LONG);
        assert!(size == 10.0 && (88.0..95.0).contains(&wide) && tight.is_empty(), "{size} {wide}");
    }

    #[test]
    fn a_long_text_never_goes_behind_the_box_below_it() {
        let long = [LONG; 9].join(", ");
        let note = Frame { wrap: true, ..at([50.0, 100.0, 200.0, 700.0], &[LONG; 8].join(", "), 10.0) };
        let high = lay(&note_blocks(&long), Some(200.0), STEPS[0]).high;
        // Only the last line would not fit.
        let below = at([50.0, 100.0 + high - 11.0, 200.0, 12.0], "a box of its own below the text", 10.0);
        let (text, tight) = done(&sheet(vec![note, below]), &[(&[LONG; 8].join(", "), &long)]);
        let (size, wide, _) = look(&text, &long);
        assert!((size < 10.0 || wide < 100.0) && tight.is_empty(), "{size} {wide}");
    }

    fn note_blocks(text: &str) -> Vec<super::Block> {
        vec![super::Block::Para(sample(text))]
    }

    #[test]
    fn a_pale_pattern_is_not_in_the_way() {
        let mut image = image::RgbaImage::from_pixel(10, 10, image::Rgba([252, 248, 232, 255]));
        (0..10).for_each(|x| image.put_pixel(x, 5, image::Rgba([205, 210, 190, 255])));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let mut map = Map::new([10.0, 10.0]);
        map.picture([0.0, 0.0, 10.0, 10.0], png.get_ref());
        assert!(map.ink.iter().all(|i| *i == 0) && map.pale.iter().any(|p| *p));
    }

    #[test]
    fn letters_in_squares_keep_their_width() {
        let mut comb = at([50.0, 100.0, 60.0, 14.0], "ABC", 10.0);
        if let Block::Para(p) = &mut comb.blocks[0] {
            p.runs[0].style.spacing = 6.0;
        }
        let source = sheet(vec![comb, at([95.0, 100.0, 60.0, 12.0], "two", 10.0)]);
        let (text, tight) = done(&source, &[("ABC", "ABCDEF")]);
        let (size, wide, _) = look(&text, "ABCDEF");
        assert_eq!((size, wide, tight.len()), (10.0, 100.0, 1));
    }

    #[test]
    fn a_box_grows_into_free_space_first() {
        let source = sheet(vec![at([50.0, 100.0, 30.0, 12.0], "one", 10.0)]);
        let (text, tight) = done(&source, &[("one", LONG)]);
        let (size, wide, room) = look(&text, LONG);
        assert_eq!((size, wide), (10.0, 100.0));
        assert!(room > 200.0 && tight.is_empty(), "{room}");
    }

    #[test]
    fn letters_become_narrower_and_then_smaller_beside_a_neighbour() {
        let wide = lay(&[super::Block::Para(sample(LONG))], None, STEPS[0]).wide;
        let beside = |part: f32| {
            let near = at([50.0 + wide * part, 100.0, 60.0, 12.0], "two", 10.0);
            let source = sheet(vec![at([50.0, 100.0, 30.0, 12.0], "one", 10.0), near]);
            let (text, tight) = done(&source, &[("one", LONG)]);
            let two = look(&text, "two");
            assert_eq!((two.0, two.1), (10.0, 100.0));
            (look(&text, LONG), tight)
        };
        let ((size, wide, _), tight) = beside(0.93);
        assert!(size == 10.0 && (85.0..95.0).contains(&wide) && tight.is_empty(), "{size} {wide}");
        let ((size, wide, _), tight) = beside(0.75);
        assert!((8.0..10.0).contains(&size) && wide <= 85.0 && tight.is_empty(), "{size} {wide}");
        // No room at all: whole, smaller only as long as this frees something, and reported with the page of the PDF.
        let ((size, wide, _), tight) = beside(0.4);
        assert!((8.0..=9.0).contains(&size) && (80.0..=85.0).contains(&wide), "{size} {wide}");
        assert_eq!(tight, [Tight { page: 7, text: LONG.into() }]);
    }

    fn sample(text: &str) -> super::Para {
        let source = sheet(vec![at([50.0, 100.0, 30.0, 12.0], text, 10.0)]);
        let pages = read(source.part_str(PART).unwrap(), &source).unwrap();
        match &pages.items[0].blocks[0] {
            super::Block::Para(p) => p.clone(),
            super::Block::Table(_) => panic!("a table"),
        }
    }

    #[test]
    fn nothing_becomes_smaller_than_six_points() {
        assert_eq!([smaller(20.0, 80), smaller(13.0, 80), smaller(10.0, 80)], [16.0, 12.0, 10.0]);
    }

    #[test]
    fn a_long_text_is_broken_into_lines_and_stops_before_what_is_below() {
        let low = |top: f32| {
            let note = Frame { wrap: true, ..at([50.0, 100.0, 120.0, 700.0], "a note of one line", 10.0) };
            let aside = at([180.0, 100.0, 60.0, 12.0], "aside", 10.0);
            let source = sheet(vec![note, aside, at([50.0, top, 80.0, 12.0], "below", 10.0)]);
            let (text, tight) = done(&source, &[("a note of one line", &format!("{LONG}, {LONG}"))]);
            (look(&text, &format!("{LONG}, {LONG}")), tight)
        };
        let ((size, wide, _), tight) = low(300.0);
        assert_eq!((size, wide, tight.len()), (10.0, 100.0, 0));
        let ((size, wide, _), tight) = low(134.0);
        assert!(size < 10.0 || wide < 100.0, "{size} {wide}");
        assert_eq!(tight.len(), 0);
    }

    #[test]
    fn titles_of_one_level_keep_one_size() {
        let body = "text of the page that says how large most of the letters are, so that a title is known by its size";
        let wide = lay(&[super::Block::Para(sample(LONG))], None, STEPS[0]).wide * 1.6;
        let source = sheet(vec![
            at([50.0, 100.0, 60.0, 20.0], "first", 16.0),
            at([50.0 + 0.75 * wide, 100.0, 60.0, 20.0], "stop", 10.0),
            at([50.0, 200.0, 60.0, 20.0], "second", 16.0),
            Frame { wrap: true, ..at([50.0, 300.0, 200.0, 60.0], body, 10.0) },
        ]);
        let (text, tight) = done(&source, &[("first", LONG)]);
        assert!(tight.is_empty());
        let (one, two) = (look(&text, LONG), look(&text, "second"));
        assert!(one.0 < 16.0 && one.0 == two.0, "{one:?} {two:?}");
        assert_eq!(look(&text, "stop").0, 10.0);
    }

    #[test]
    fn text_on_a_circle_stays_on_its_part_of_it() {
        let arc = Frame {
            path: Path::ArchUp { from: -60.0, sweep: 120.0 },
            ..at([100.0, 100.0, 150.0, 150.0], "A SEAL OF AN OFFICE", 10.0)
        };
        let source = sheet(vec![arc]);
        let (text, _) = done(&source, &[("A SEAL OF AN OFFICE", "A SEAL OF ANOTHER MUCH BIGGER OFFICE")]);
        let (size, wide, room) = look(&text, "A SEAL OF ANOTHER MUCH BIGGER OFFICE");
        assert!((size < 10.0 || wide < 100.0) && (room - 150.0).abs() < 0.1, "{size} {wide} {room}");
    }

    #[test]
    fn lines_are_measured_with_the_font() {
        let mut p = sample("iiii WWWW");
        let own = lay(&[super::Block::Para(p.clone())], None, STEPS[0]);
        // Arial: 222 and 944 thousandths, the space 278.
        assert!((own.wide - (4.0 * 2.22 + 4.0 * 9.44 + 2.78)).abs() < 0.1, "{}", own.wide);
        p.side = Side::Right;
        let two = lay(&[super::Block::Para(p)], Some(40.0), STEPS[0]);
        assert_eq!((two.lines.len(), two.broken), (2, vec![0]));
        assert!((two.lines[0][0] - (40.0 - 8.88)).abs() < 0.1, "{:?}", two.lines);
    }

    #[test]
    fn a_picture_is_ink_only_where_something_is_drawn() {
        let mut image = image::RgbaImage::from_pixel(100, 100, image::Rgba([200, 230, 210, 255]));
        (0..100).for_each(|x| image.put_pixel(x, 50, image::Rgba([0, 0, 0, 255])));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let mut map = Map::new([200.0, 200.0]);
        map.picture([50.0, 50.0, 100.0, 100.0], png.get_ref());
        let at = |x, y| map.ink[map.square(x, y).unwrap()];
        assert_eq!([at(100.0, 70.0), at(100.0, 100.0), at(100.0, 130.0), at(10.0, 100.0)], [0, 1, 0, 0]);
    }

    #[test]
    fn a_table_on_its_place_is_known_by_its_mark() {
        let cell = |text: &str| blocks::Cell { span: 1, blocks: vec![para(text, 10.0)], ..blocks::Cell::default() };
        let table = blocks::Table {
            widths: vec![60.0, 60.0],
            rows: vec![vec![cell("one"), cell("two")]],
            on_page: Some([50.0, 100.0]),
            ..blocks::Table::default()
        };
        let s = Section {
            blocks: vec![
                Block::Table(table),
                para("the body", 10.0),
                Block::Frame(at([50.0, 114.0, 100.0, 12.0], "below", 10.0)),
            ],
            width: 595.0,
            height: 842.0,
            margins: [40.0; 4],
            ..Section::default()
        };
        let source = blocks::write(&[s]).0;
        let (text, tight) = done(&source, &[("one", "one more word")]);
        let from = text[..text.find(">one more word<").unwrap()].rfind("<w:r>").unwrap();
        assert!(text[from..].starts_with("<w:r><w:rPr>") && text[from..from + 400].contains("<w:w "), "{tight:?}");
        assert!(tight.is_empty(), "{tight:?}");
    }
}
