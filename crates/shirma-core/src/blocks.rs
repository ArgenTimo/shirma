//! What a Word document made by the program consists of, and how it is written to DOCX.
//!
//! `layout` builds these blocks from an ordinary PDF, `scan` from a picture of a page. All measures are in points.

use crate::docx::Package;
use crate::fonts;
use crate::xml::escape;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write;

pub(crate) type Color = [u8; 3];

/// Stand in the text of a run for the number of the page and the number of pages.
pub(crate) const PAGE: char = '\u{F8F0}';
pub(crate) const PAGES: char = '\u{F8F1}';

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum Raise {
    #[default]
    None,
    Super,
    Sub,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Style {
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub raise: Raise,
    /// `None` is the ordinary black.
    pub color: Option<Color>,
    /// The ground under the letters.
    pub back: Option<Color>,
    /// Extra room between letters.
    pub spacing: f32,
    /// Letters this much wider than the font has them; 1 is as they are.
    pub stretch: f32,
    #[serde(deserialize_with = "crate::pdf::font_name")]
    pub font: crate::pdf::FontName,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            size: 11.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            raise: Raise::None,
            color: None,
            back: None,
            spacing: 0.0,
            stretch: 1.0,
            font: "Times New Roman",
        }
    }
}

/// `\t` in the text is a tab, `\n` a new line inside the paragraph.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub(crate) struct Run {
    pub text: String,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) enum Align {
    #[default]
    Left,
    Center,
    Right,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum TabKind {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum Leader {
    #[default]
    None,
    Dots,
    Underscore,
}

/// Measured from the left edge of the text area, not from the indent of the paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub(crate) struct Tab {
    pub at: f32,
    pub kind: TabKind,
    pub leader: Leader,
}

/// A line of a border.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Edge {
    pub width: f32,
    pub color: Color,
    pub double: bool,
}

impl Edge {
    #[allow(dead_code)]
    pub(crate) const THIN: Self = Self { width: 0.5, color: [0, 0, 0], double: false };
}

/// The distance between lines.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum Pitch {
    /// As the font wants it.
    #[default]
    Font,
    /// So many times more than the font wants.
    Times(f32),
    /// Never less than this.
    AtLeast(f32),
    /// Exactly this: taller letters and pictures are cut off.
    Exact(f32),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Para {
    pub runs: Vec<Run>,
    pub align: Align,
    /// The first line against `left`: negative hangs to the left.
    pub first: f32,
    pub left: f32,
    pub right: f32,
    pub before: f32,
    pub after: f32,
    pub pitch: Pitch,
    pub tabs: Vec<Tab>,
    pub rule_above: Option<Edge>,
    pub rule_below: Option<Edge>,
    pub shade: Option<Color>,
    pub new_page: bool,
    /// The last line reached the edge: the paragraph may continue on the next page. Not written.
    pub open: bool,
    /// Not written to the document. A page saved by 0.4.0 has none.
    #[serde(default)]
    pub origin: Origin,
}

/// Where a paragraph of a new document was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct Origin {
    /// The first and the last page, from 0. Nothing for a paragraph the program put in by itself. `layout` fills it
    /// in: a saved page does not know its number.
    #[serde(skip)]
    pub pages: Option<(usize, usize)>,
    /// Letters in it were read from a picture with a doubt, or are missing. Saved with the page.
    pub doubt: bool,
    /// Where it stood on the sheet: left, top, right, bottom, in whole points.
    #[serde(default)]
    pub at: Option<[i16; 4]>,
}

/// A place on the sheet as `Origin` and `Table` keep it.
pub(crate) fn spot(r: &crate::pdf::Rect) -> [i16; 4] {
    [r.left, r.top, r.right, r.bottom].map(|v| v.round() as i16)
}

impl Origin {
    /// Two paragraphs became one.
    pub(crate) fn join(&mut self, other: Self) {
        self.pages = match (self.pages, other.pages) {
            (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
            (a, b) => a.or(b),
        };
        self.doubt |= other.doubt;
        self.at = self.at.or(other.at);
    }
}

pub(crate) fn each_paragraph(blocks: &mut [Block], act: &mut impl FnMut(&mut Para)) {
    for b in blocks {
        match b {
            Block::Para(p) => act(p),
            Block::Table(t) => t.rows.iter_mut().flatten().for_each(|c| each_paragraph(&mut c.blocks, act)),
            Block::Picture(_) => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum Stand {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// Which way the text of a cell runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum Turn {
    #[default]
    None,
    /// From the bottom to the top.
    Up,
    /// From the top to the bottom.
    Down,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Cell {
    /// How many columns of the grid it takes, at least 1.
    pub span: usize,
    /// `Some(true)` starts a vertical merge, `Some(false)` continues it.
    pub merge: Option<bool>,
    pub blocks: Vec<Block>,
    /// Top, right, bottom, left.
    pub borders: [Option<Edge>; 4],
    pub shade: Option<Color>,
    pub stand: Stand,
    pub turn: Turn,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Table {
    pub widths: Vec<f32>,
    /// The spans of every row add up to the number of `widths`.
    pub rows: Vec<Vec<Cell>>,
    /// The least height of each row; 0 or nothing leaves it to the text.
    pub heights: Vec<f32>,
    /// From the left edge of the text area; may be negative.
    pub left: f32,
    /// Room between the border and the text: left and right.
    pub pad: [f32; 2],
    /// So many first rows are repeated on every page.
    pub head: usize,
    /// Not in the text but at this place of the sheet, from its left top corner.
    #[serde(default)]
    pub on_page: Option<[f32; 2]>,
    /// The left top corner of a table with borders on the sheet, where it was read. Not written.
    #[serde(default)]
    pub at: Option<[f32; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum Format {
    Png,
    Jpeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum Place {
    /// A paragraph of its own.
    Inline { align: Align, left: f32, before: f32 },
    /// Lies at this place of the sheet; the text does not flow around it. Put such pictures before the text of
    /// their page: they are tied to the paragraph that follows.
    OnPage { left: f32, top: f32, behind: bool },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Picture {
    #[serde(with = "bytes")]
    pub bytes: Vec<u8>,
    pub format: Format,
    pub width: f32,
    pub height: f32,
    pub place: Place,
    /// What is seen in it. Not written: only the text form asks.
    #[serde(default)]
    pub what: Content,
}

/// What a cut out picture shows, as far as the text form has to know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) enum Shows {
    #[default]
    Picture,
    /// Frames, rules, grounds: they say nothing.
    Decoration,
    /// Only what is certainly a stamp.
    Stamp,
    /// Strokes on a line to sign on or beside a name. Only the text form finds this out.
    Signature,
    /// A row written by hand.
    Hand,
    /// Print that could not be read.
    Unread,
    /// A box of a form, with a tick or without.
    Tick(bool),
    /// A whole sheet that was not read.
    Sheet,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct Content {
    pub kind: Shows,
    /// Where words of the document under a stamp could not be read: places on the sheet, as in `Origin`.
    pub lost: Vec<[i16; 4]>,
    /// The same for words written by hand.
    pub hand: Vec<[i16; 4]>,
    /// Signatures and other things that a stamp has melted with.
    pub beside: Vec<[i16; 4]>,
    /// The place of the stamp itself.
    pub stamp: Option<[i16; 4]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub(crate) enum Block {
    Para(Para),
    Table(Table),
    Picture(Picture),
}

/// Pages of one size and with the same margins, headers and footers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Section {
    pub blocks: Vec<Block>,
    pub width: f32,
    pub height: f32,
    /// Left, right, top, bottom.
    pub margins: [f32; 4],
    pub header: Vec<Block>,
    pub footer: Vec<Block>,
    /// The first page has a header and a footer of its own, maybe empty.
    pub first: Option<(Vec<Block>, Vec<Block>)>,
    /// From the top edge to the header and from the bottom edge to the footer.
    pub edges: [f32; 2],
    /// The number of the first page, when it is not simply the next one.
    pub start: Option<usize>,
}

/// Bytes in a saved page as text: a list of numbers would be four times longer.
pub(crate) mod bytes {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(data: &[u8], to: S) -> Result<S::Ok, S::Error> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let digit = |b: u8| char::from(DIGITS[usize::from(b)]);
        to.serialize_str(&data.iter().flat_map(|b| [digit(b >> 4), digit(b & 15)]).collect::<String>())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(from)?;
        let digit = |b: u8| char::from(b).to_digit(16).and_then(|d| u8::try_from(d).ok());
        let pair = |p: &[u8]| Some(digit(p[0])? << 4 | digit(*p.get(1)?)?);
        text.as_bytes().chunks(2).map(pair).collect::<Option<_>>().ok_or_else(|| Error::custom("damaged bytes"))
    }
}

/// Packs a picture; `pixels` go row by row, four bytes each: red, green, blue, opacity.
#[allow(dead_code)]
pub(crate) fn png(width: usize, height: usize, pixels: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let solid = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let grey = solid && pixels.as_chunks::<4>().0.iter().all(|p| p[0] == p[1] && p[1] == p[2]);
    let (color, keep) = match (solid, grey) {
        (_, true) => (png::ColorType::Grayscale, 1),
        (true, _) => (png::ColorType::Rgb, 3),
        _ => (png::ColorType::Rgba, 4),
    };
    let data: Vec<u8> = pixels.as_chunks::<4>().0.iter().flat_map(|p| p[..keep].iter().copied()).collect();
    let mut encoder = png::Encoder::new(&mut out, u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Balanced);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&data).ok()?;
    writer.finish().ok()?;
    Some(out)
}

fn twips(points: f32) -> i32 {
    (points * 20.0).round() as i32
}

/// Drawings are measured in these: 12 700 in a point.
fn emu(points: f32) -> i64 {
    (f64::from(points) * 12700.0).round() as i64
}

fn hex(c: Color) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn border(out: &mut String, side: &str, edge: Option<Edge>) {
    let _ = match edge {
        Some(e) => {
            let kind = if e.double { "double" } else { "single" };
            let width = ((e.width * 8.0).round() as i32).clamp(2, 96);
            write!(out, "<w:{side} w:val=\"{kind}\" w:sz=\"{width}\" w:space=\"0\" w:color=\"{}\"/>", hex(e.color))
        }
        None => write!(out, "<w:{side} w:val=\"nil\"/>"),
    };
}

/// A part with a text of its own: its pictures are listed in its own file of links.
#[derive(Default)]
struct Part {
    out: String,
    links: String,
    /// Pictures of the page that wait for the next paragraph.
    waiting: Vec<Picture>,
    /// One for every paragraph written.
    origins: Vec<Origin>,
}

#[derive(Default)]
struct Writer {
    media: Vec<(String, Vec<u8>)>,
    links: usize,
}

const RELATIONS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NAMESPACES: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"";

impl Writer {
    fn link(&mut self, links: &mut String, kind: &str, target: &str) -> usize {
        self.links += 1;
        let _ =
            write!(links, "<Relationship Id=\"rId{}\" Type=\"{RELATIONS}/{kind}\" Target=\"{target}\"/>", self.links);
        self.links
    }

    fn drawing(&mut self, part: &mut Part, p: &Picture) {
        let known = self.media.iter().position(|(_, d)| *d == p.bytes);
        let n = known.unwrap_or_else(|| {
            let end = if p.format == Format::Png { "png" } else { "jpeg" };
            self.media.push((format!("media/image{}.{end}", self.media.len() + 1), p.bytes.clone()));
            self.media.len() - 1
        });
        let target = self.media[n].0.clone();
        let id = self.link(&mut part.links, "image", &target);
        let (w, h) = (emu(p.width.max(1.0)), emu(p.height.max(1.0)));
        const MAIN: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
        const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
        // The window says by this name what it is: «stamp», «line».
        let what = match p.what.kind {
            Shows::Stamp => "Stamp",
            Shows::Signature | Shows::Hand => "Signature",
            Shows::Decoration if p.width.min(p.height) > 12.0 => "Frame",
            Shows::Decoration => "Line",
            _ => "Picture",
        };
        let graphic = format!(
            "<wp:docPr id=\"{id}\" name=\"{what} {id}\"/><a:graphic xmlns:a=\"{MAIN}\"><a:graphicData uri=\"{PIC}\"><pic:pic xmlns:pic=\"{PIC}\"><pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"Picture {id}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"
        );
        let _ = match p.place {
            Place::Inline { .. } => write!(
                part.out,
                "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{w}\" cy=\"{h}\"/>{graphic}</wp:inline></w:drawing></w:r>"
            ),
            Place::OnPage { left, top, behind } => write!(
                part.out,
                "<w:r><w:drawing><wp:anchor distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{id}\" behindDoc=\"{}\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/>{graphic}</wp:anchor></w:drawing></w:r>",
                i32::from(behind),
                emu(left),
                emu(top)
            ),
        };
    }

    fn para(&mut self, part: &mut Part, p: &Para, section: &str) {
        self.para_with(part, p, None, section);
    }

    fn para_with(&mut self, part: &mut Part, p: &Para, picture: Option<&Picture>, section: &str) {
        part.origins.push(p.origin);
        let out = &mut part.out;
        out.push_str("<w:p><w:pPr>");
        if p.new_page {
            out.push_str("<w:pageBreakBefore/>");
        }
        // The page ends where it ends in the original.
        out.push_str("<w:widowControl w:val=\"0\"/>");
        if p.rule_above.is_some() || p.rule_below.is_some() {
            out.push_str("<w:pBdr>");
            for (side, edge) in [("top", p.rule_above), ("bottom", p.rule_below)] {
                if edge.is_some() {
                    border(out, side, edge);
                }
            }
            out.push_str("</w:pBdr>");
        }
        if let Some(c) = p.shade {
            let _ = write!(out, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(c));
        }
        if !p.tabs.is_empty() {
            out.push_str("<w:tabs>");
            for t in &p.tabs {
                let kind = match t.kind {
                    TabKind::Left => "left",
                    TabKind::Center => "center",
                    TabKind::Right => "right",
                };
                let leader = match t.leader {
                    Leader::None => "",
                    Leader::Dots => " w:leader=\"dot\"",
                    Leader::Underscore => " w:leader=\"underscore\"",
                };
                let _ = write!(out, "<w:tab w:val=\"{kind}\"{leader} w:pos=\"{}\"/>", twips(t.at));
            }
            out.push_str("</w:tabs>");
        }
        let (pitch, moved) = pitch(p, picture.is_some());
        let line = match pitch {
            Pitch::Font => String::new(),
            Pitch::Times(k) => format!(" w:line=\"{}\" w:lineRule=\"auto\"", (k * 240.0).round() as i32),
            Pitch::AtLeast(v) => format!(" w:line=\"{}\" w:lineRule=\"atLeast\"", twips(v)),
            Pitch::Exact(v) => format!(" w:line=\"{}\" w:lineRule=\"exact\"", twips(v)),
        };
        let (before, after) = (twips((p.before - moved).max(0.0)), twips(p.after.max(0.0)));
        let _ = write!(out, "<w:spacing w:before=\"{before}\" w:after=\"{after}\"{line}/>");
        let first = if p.first < 0.0 { "hanging" } else { "firstLine" };
        let _ = write!(
            out,
            "<w:ind w:left=\"{}\" w:right=\"{}\" w:{first}=\"{}\"/>",
            twips(p.left),
            twips(p.right),
            twips(p.first.abs())
        );
        let align = match p.align {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Both => "both",
        };
        let _ = write!(out, "<w:jc w:val=\"{align}\"/>");
        // The mark of the paragraph has a size too: in an empty one it is the height of the line.
        if let Some(r) = p.runs.last() {
            out.push_str("<w:rPr>");
            properties(out, &Style { underline: false, raise: Raise::None, ..r.style.clone() });
            out.push_str("</w:rPr>");
        }
        let _ = write!(out, "{section}</w:pPr>");
        for waiting in std::mem::take(&mut part.waiting) {
            self.drawing(part, &waiting);
        }
        if let Some(picture) = picture {
            self.drawing(part, picture);
        }
        runs(&mut part.out, &p.runs);
        part.out.push_str("</w:p>");
    }

    /// A paragraph that takes no room: Word demands one here.
    fn nothing(&mut self, part: &mut Part, section: &str) {
        let style = Style { size: 1.0, ..Style::default() };
        let runs = vec![Run { text: String::new(), style }];
        self.para(part, &Para { runs, pitch: Pitch::Exact(1.0), ..Para::default() }, section);
    }

    /// `section` closes a part of the document with its own page: it lives in the last paragraph.
    fn blocks(&mut self, part: &mut Part, blocks: &[Block], section: &str) {
        let mut closed = section.is_empty();
        for (i, b) in blocks.iter().enumerate() {
            let last = i + 1 == blocks.len();
            let own = if last { section } else { "" };
            match b {
                Block::Para(p) => {
                    self.para(part, p, own);
                    closed |= last;
                }
                Block::Picture(p) => match p.place {
                    Place::Inline { align, left, before } => {
                        self.para_with(part, &Para { align, left, before, ..Para::default() }, Some(p), own);
                        closed |= last;
                    }
                    Place::OnPage { .. } => part.waiting.push(p.clone()),
                },
                Block::Table(t) => {
                    // Inside a cell the place would be counted from the cell.
                    if !part.waiting.is_empty() {
                        self.nothing(part, "");
                    }
                    self.table(part, t);
                    // Word would merge two tables in a row into one.
                    if matches!(blocks.get(i + 1), Some(Block::Table(_))) {
                        self.nothing(part, "");
                    }
                }
            }
        }
        if !closed || !part.waiting.is_empty() {
            self.nothing(part, section);
        }
    }

    fn table(&mut self, part: &mut Part, t: &Table) {
        if t.widths.len() > MAX_COLUMNS || t.rows.is_empty() {
            // Squared paper or a chart, not a table: only what is written there.
            for cell in t.rows.iter().flatten().filter(|c| !c.blocks.is_empty()) {
                self.blocks(part, &cell.blocks, "");
            }
            self.nothing(part, "");
            return;
        }
        let total: f32 = t.widths.iter().sum();
        let place = t.on_page.map_or_else(String::new, |[x, y]| {
            format!(
                "<w:tblpPr w:vertAnchor=\"page\" w:horzAnchor=\"page\" w:tblpX=\"{}\" w:tblpY=\"{}\"/>",
                twips(x).max(1),
                twips(y).max(1)
            )
        });
        let _ = write!(
            part.out,
            "<w:tbl><w:tblPr>{place}<w:tblW w:w=\"{}\" w:type=\"dxa\"/><w:tblInd w:w=\"{}\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"{}\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"{}\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>",
            twips(total),
            twips(t.left),
            twips(t.pad[0]),
            twips(t.pad[1])
        );
        for w in &t.widths {
            let _ = write!(part.out, "<w:gridCol w:w=\"{}\"/>", twips(*w).max(1));
        }
        part.out.push_str("</w:tblGrid>");
        for (n, row) in t.rows.iter().enumerate() {
            part.out.push_str("<w:tr>");
            let height = t.heights.get(n).copied().unwrap_or(0.0);
            if height > 0.0 || n < t.head {
                part.out.push_str("<w:trPr>");
                if height > 0.0 {
                    let _ = write!(part.out, "<w:trHeight w:val=\"{}\" w:hRule=\"atLeast\"/>", twips(height));
                }
                if n < t.head {
                    part.out.push_str("<w:tblHeader/>");
                }
                part.out.push_str("</w:trPr>");
            }
            let mut at = 0;
            for cell in row {
                let span = cell.span.max(1);
                let width: f32 = t.widths.iter().skip(at).take(span).sum();
                at += span;
                self.cell(part, cell, width, height);
            }
            part.out.push_str("</w:tr>");
        }
        part.out.push_str("</w:tbl>");
    }

    fn cell(&mut self, part: &mut Part, cell: &Cell, width: f32, height: f32) {
        let out = &mut part.out;
        let _ = write!(out, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", twips(width).max(1));
        if cell.span > 1 {
            let _ = write!(out, "<w:gridSpan w:val=\"{}\"/>", cell.span);
        }
        match cell.merge {
            Some(true) => out.push_str("<w:vMerge w:val=\"restart\"/>"),
            Some(false) => out.push_str("<w:vMerge/>"),
            None => {}
        }
        if cell.borders.iter().any(Option::is_some) {
            out.push_str("<w:tcBorders>");
            // Word wants this order.
            for (side, i) in [("top", 0), ("left", 3), ("bottom", 2), ("right", 1)] {
                border(out, side, cell.borders[i]);
            }
            out.push_str("</w:tcBorders>");
        }
        if let Some(c) = cell.shade {
            let _ = write!(out, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(c));
        }
        out.push_str(match cell.turn {
            Turn::None => "",
            Turn::Up => "<w:textDirection w:val=\"btLr\"/>",
            Turn::Down => "<w:textDirection w:val=\"tbRl\"/>",
        });
        out.push_str(match cell.stand {
            Stand::Top => "",
            Stand::Middle => "<w:vAlign w:val=\"center\"/>",
            Stand::Bottom => "<w:vAlign w:val=\"bottom\"/>",
        });
        out.push_str("</w:tcPr>");
        self.blocks(part, &cell.blocks, "");
        // A cell must end with a paragraph.
        match cell.blocks.last() {
            Some(Block::Para(_) | Block::Picture(_)) => {}
            Some(Block::Table(_)) => self.nothing(part, ""),
            None => {
                // A person may type here, so the letters are of a usual size where the row has room for them.
                let size = if height > 0.0 { (height * 0.7).clamp(1.0, 10.0) } else { 10.0 };
                let runs = vec![Run { text: String::new(), style: Style { size, ..Style::default() } }];
                self.para(part, &Para { runs, ..Para::default() }, "");
            }
        }
        part.out.push_str("</w:tc>");
    }
}

/// The least height of an exact line for letters of size 1. Word cuts off what stands higher than four fifths of the line,
/// and capitals are almost three quarters of the size high.
pub(crate) const LEAST_LINE: f32 = 0.9;

/// The pitch Word can show, and by how much a line became higher.
fn pitch(p: &Para, picture: bool) -> (Pitch, f32) {
    let written = || p.runs.iter().filter(|r| !r.text.trim().is_empty());
    let size = |r: &Run| r.style.size * if r.style.raise == Raise::None { 1.0 } else { 0.6 };
    match p.pitch {
        // A picture in the line would be cut.
        Pitch::Exact(v) if picture => (Pitch::AtLeast(v), 0.0),
        Pitch::Exact(v) => {
            let least = written().map(size).fold(0.0, f32::max) * LEAST_LINE;
            (Pitch::Exact(v.max(least).max(0.5)), (least - v).max(0.0))
        }
        // A sign the font does not have comes from another font with much higher lines, so the height is said exactly.
        Pitch::Font | Pitch::Times(_) if !picture && written().any(|r| r.text.chars().any(is_foreign)) => {
            let times = if let Pitch::Times(k) = p.pitch { k } else { 1.0 };
            let line = p.runs.iter().map(|r| fonts::line(r.style.font).0 * r.style.size).fold(0.0, f32::max);
            (Pitch::Exact(times * line), 0.0)
        }
        other => (other, 0.0),
    }
}

/// Signs that Arial and Times New Roman of Windows do not have.
fn is_foreign(c: char) -> bool {
    match c {
        '\u{2190}'..='\u{2195}' | '\u{21A8}' | '\u{2202}' | '\u{2206}' | '\u{220F}' | '\u{2211}' | '\u{2212}' => false,
        '\u{2215}' | '\u{2219}' | '\u{221A}' | '\u{221E}' | '\u{221F}' | '\u{2229}' | '\u{222B}' | '\u{2248}' => false,
        '\u{2260}' | '\u{2261}' | '\u{2264}' | '\u{2265}' | '\u{2302}' | '\u{2310}' | '\u{2500}'..='\u{2593}' => false,
        '■' | '□' | '▪' | '▫' | '▬' | '▲' | '►' | '▼' | '◄' | '◊' | '○' | '●' | '◘' | '◙' | '◦' => {
            false
        }
        '☺' | '☻' | '☼' | '♀' | '♂' | '♠' | '♣' | '♥' | '♦' | '♪' | '♫' => false,
        c => ('\u{2190}'..='\u{2BFF}').contains(&c) || c >= '\u{2E80}' && !matches!(c, '\u{FB00}'..='\u{FEFF}'),
    }
}

/// Word does not open a table with more columns.
const MAX_COLUMNS: usize = 63;
/// The longest side of a sheet in Word: 22 inches.
const MAX_SHEET: f32 = 1584.0;

/// A drawing or a poster larger than Word allows becomes smaller as a whole.
fn shrink(s: &mut Section) {
    let k = MAX_SHEET / s.width.max(s.height);
    if k >= 1.0 {
        return;
    }
    s.width *= k;
    s.height *= k;
    s.margins.iter_mut().chain(&mut s.edges).for_each(|v| *v *= k);
    let first = s.first.iter_mut().flat_map(|(a, b)| [a, b]);
    first.chain([&mut s.blocks, &mut s.header, &mut s.footer]).for_each(|b| shrink_blocks(b, k));
}

fn shrink_blocks(blocks: &mut [Block], k: f32) {
    for b in blocks {
        match b {
            Block::Para(p) => {
                for v in [&mut p.first, &mut p.left, &mut p.right, &mut p.before, &mut p.after] {
                    *v *= k;
                }
                p.tabs.iter_mut().for_each(|t| t.at *= k);
                if let Pitch::Exact(v) | Pitch::AtLeast(v) = &mut p.pitch {
                    *v *= k;
                }
                for r in &mut p.runs {
                    r.style.size *= k;
                    r.style.spacing *= k;
                }
            }
            Block::Table(t) => {
                t.widths.iter_mut().chain(&mut t.heights).chain(&mut t.pad).for_each(|v| *v *= k);
                t.left *= k;
                t.on_page.iter_mut().flatten().for_each(|v| *v *= k);
                t.rows.iter_mut().flatten().for_each(|c| shrink_blocks(&mut c.blocks, k));
            }
            Block::Picture(p) => {
                p.width *= k;
                p.height *= k;
                let (a, b) = match &mut p.place {
                    Place::Inline { left, before, .. } => (left, before),
                    Place::OnPage { left, top, .. } => (left, top),
                };
                *a *= k;
                *b *= k;
            }
        }
    }
}

fn properties(out: &mut String, s: &Style) {
    let _ = write!(out, "<w:rFonts w:ascii=\"{0}\" w:hAnsi=\"{0}\" w:eastAsia=\"{0}\" w:cs=\"{0}\"/>", s.font);
    for (on, tag) in [(s.bold, "<w:b/>"), (s.italic, "<w:i/>"), (s.strike, "<w:strike/>")] {
        if on {
            out.push_str(tag);
        }
    }
    if let Some(c) = s.color {
        let _ = write!(out, "<w:color w:val=\"{}\"/>", hex(c));
    }
    if twips(s.spacing) != 0 {
        let _ = write!(out, "<w:spacing w:val=\"{}\"/>", twips(s.spacing));
    }
    if (s.stretch - 1.0).abs() > 0.005 {
        let _ = write!(out, "<w:w w:val=\"{}\"/>", ((s.stretch * 100.0).round() as i32).clamp(30, 300));
    }
    let half = ((s.size * 2.0).round() as i32).clamp(2, 400);
    let _ = write!(out, "<w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/>");
    if s.underline {
        out.push_str("<w:u w:val=\"single\"/>");
    }
    if let Some(c) = s.back {
        let _ = write!(out, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(c));
    }
    match s.raise {
        Raise::None => {}
        Raise::Super => out.push_str("<w:vertAlign w:val=\"superscript\"/>"),
        Raise::Sub => out.push_str("<w:vertAlign w:val=\"subscript\"/>"),
    }
}

fn runs(out: &mut String, runs: &[Run]) {
    for r in runs.iter().filter(|r| !r.text.is_empty()) {
        let mut style = String::from("<w:rPr>");
        properties(&mut style, &r.style);
        style.push_str("</w:rPr>");
        let _ = write!(out, "<w:r>{style}");
        let special = |c: char| matches!(c, '\t' | '\n' | PAGE | PAGES);
        for part in r.text.split_inclusive(special) {
            let mark = part.chars().next_back().filter(|c| special(*c));
            let plain = part.trim_end_matches(special);
            if !plain.is_empty() {
                let _ = write!(out, "<w:t xml:space=\"preserve\">{}</w:t>", escape(plain));
            }
            match mark {
                Some('\t') => out.push_str("<w:tab/>"),
                Some('\n') => out.push_str("<w:br/>"),
                Some(field) => {
                    let code = if field == PAGE { "PAGE" } else { "NUMPAGES" };
                    let _ = write!(
                        out,
                        "</w:r><w:r>{style}<w:fldChar w:fldCharType=\"begin\"/></w:r><w:r>{style}<w:instrText xml:space=\"preserve\"> {code} </w:instrText></w:r><w:r>{style}<w:fldChar w:fldCharType=\"end\"/></w:r><w:r>{style}"
                    );
                }
                None => {}
            }
        }
        out.push_str("</w:r>");
    }
}

/// The settings say that this is a document of a modern Word: without them it is laid out as in 2007.
const SETTINGS: &str = "<w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat>";
const STYLES: &str = "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Times New Roman\" w:hAnsi=\"Times New Roman\" w:eastAsia=\"Times New Roman\" w:cs=\"Times New Roman\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style><w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"0\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"0\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>";

/// The whole document, and for every paragraph of it where it was read.
pub(crate) fn write(sections: &[Section]) -> (Package, Vec<Origin>) {
    let mut fitted = Vec::new();
    let sections = if sections.iter().any(|s| s.width.max(s.height) > MAX_SHEET) {
        fitted.extend_from_slice(sections);
        fitted.iter_mut().for_each(shrink);
        fitted.as_slice()
    } else {
        sections
    };
    let mut pkg = Package::plain(&[]);
    let mut writer = Writer::default();
    let mut body = Part::default();
    let mut types = String::new();
    let mut parts: Vec<(String, Part)> = Vec::new();
    let sheet = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    for (n, s) in sections.iter().enumerate() {
        let mut links = String::new();
        let empty = Vec::new();
        let (first_header, first_footer) = s.first.as_ref().map_or((&empty, &empty), |f| (&f.0, &f.1));
        // A section without a header of its own would take it from the one before, so an empty one is written too.
        let any = sections.iter().any(|s| !s.header.is_empty() || !s.footer.is_empty() || s.first.is_some());
        for (kind, when, blocks) in [
            ("header", "default", &s.header),
            ("footer", "default", &s.footer),
            ("header", "first", first_header),
            ("footer", "first", first_footer),
        ] {
            if !any || when == "first" && s.first.is_none() {
                continue;
            }
            let name = format!("{kind}{}", parts.len() + 1);
            let mut part = Part::default();
            writer.blocks(&mut part, blocks, "");
            if !matches!(blocks.last(), Some(Block::Para(_) | Block::Picture(_))) {
                writer.nothing(&mut part, "");
            }
            let id = writer.link(&mut body.links, kind, &format!("{name}.xml"));
            let _ = write!(links, "<w:{kind}Reference w:type=\"{when}\" r:id=\"rId{id}\"/>");
            let _ = write!(types, "<Override PartName=\"/word/{name}.xml\" ContentType=\"{sheet}.{kind}+xml\"/>");
            let tag = if kind == "header" { "hdr" } else { "ftr" };
            part.out = format!("<w:{tag} {NAMESPACES}>{}</w:{tag}>", part.out);
            parts.push((name, part));
        }
        let landscape = if s.width > s.height { " w:orient=\"landscape\"" } else { "" };
        let start = s.start.map_or_else(String::new, |n| format!("<w:pgNumType w:start=\"{n}\"/>"));
        let title = if s.first.is_some() { "<w:titlePg/>" } else { "" };
        let section = format!(
            "<w:sectPr>{links}<w:type w:val=\"nextPage\"/><w:pgSz w:w=\"{}\" w:h=\"{}\"{landscape}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/>{start}{title}</w:sectPr>",
            twips(s.width),
            twips(s.height),
            twips(s.margins[2]),
            twips(s.margins[1]),
            twips(s.margins[3]),
            twips(s.margins[0]),
            twips(s.edges[0]),
            twips(s.edges[1]),
        );
        if n + 1 == sections.len() {
            writer.blocks(&mut body, &s.blocks, "");
            // The document must not end with a table.
            if !matches!(s.blocks.last(), Some(Block::Para(_) | Block::Picture(_))) {
                writer.nothing(&mut body, "");
            }
            body.out.push_str(&section);
        } else {
            writer.blocks(&mut body, &s.blocks, &section);
        }
    }
    writer.link(&mut body.links, "styles", "styles.xml");
    writer.link(&mut body.links, "settings", "settings.xml");
    for name in ["styles", "settings"] {
        let _ = write!(types, "<Override PartName=\"/word/{name}.xml\" ContentType=\"{sheet}.{name}+xml\"/>");
    }
    let pictures = "<Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>";
    let old = pkg.part_str("[Content_Types].xml").unwrap_or_default();
    let new =
        old.replace("<Override", &format!("{pictures}<Override")).replace("</Types>", &format!("{types}</Types>"));
    pkg.set("[Content_Types].xml", new.into_bytes());
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
    let document = format!("{head}<w:document {NAMESPACES}><w:body>{}</w:body></w:document>", body.out);
    pkg.set("word/document.xml", document.into_bytes());
    pkg.add("word/styles.xml", format!("{head}<w:styles {NAMESPACES}>{STYLES}</w:styles>").into_bytes());
    pkg.add("word/settings.xml", format!("{head}<w:settings {NAMESPACES}>{SETTINGS}</w:settings>").into_bytes());
    let mut origins = BTreeMap::from([("word/document.xml".to_string(), body.origins)]);
    parts.push(("document".into(), Part { links: body.links, ..Part::default() }));
    for (name, part) in parts {
        if !part.out.is_empty() {
            pkg.add(&format!("word/{name}.xml"), format!("{head}{}", part.out).into_bytes());
            origins.insert(format!("word/{name}.xml"), part.origins);
        }
        if !part.links.is_empty() {
            let links = format!(
                "{head}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{}</Relationships>",
                part.links
            );
            pkg.add(&format!("word/_rels/{name}.xml.rels"), links.into_bytes());
        }
    }
    for (name, data) in writer.media {
        pkg.add(&format!("word/{name}"), data);
    }
    // In the order of `Package::paragraphs`.
    let origins = pkg.text_parts().iter().filter_map(|n| origins.remove(n)).flatten().collect();
    (pkg, origins)
}

/// Is this a text with a few pictures? A diagram or a chart read as text falls apart into short words and pieces of
/// lines, so it is better left as a picture.
pub(crate) fn is_text(blocks: &[Block]) -> bool {
    fn count(blocks: &[Block], sum: &mut [usize; 3]) {
        for b in blocks {
            match b {
                Block::Para(p) => {
                    let letters: usize =
                        p.runs.iter().map(|r| r.text.chars().filter(|c| c.is_alphanumeric()).count()).sum();
                    sum[0] += letters;
                    sum[1] += usize::from(letters > 0);
                }
                Block::Table(t) => t.rows.iter().flatten().for_each(|c| count(&c.blocks, sum)),
                Block::Picture(_) => sum[2] += 1,
            }
        }
    }
    let mut sum = [0; 3];
    count(blocks, &mut sum);
    let [letters, paragraphs, pictures] = sum;
    letters >= 40 && letters >= paragraphs * 8 && pictures <= 4
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docx::ParagraphEdit;
    use crate::sanitize::sanitize;
    use crate::word_rules::check;

    fn line(text: &str) -> Block {
        Block::Para(Para { runs: vec![Run { text: text.into(), style: Style::default() }], ..Para::default() })
    }

    fn picture(shade: u8, place: Place) -> Picture {
        let bytes = png(2, 1, &[shade, 0, 0, 255, 0, shade, 0, 100]).unwrap();
        Picture { bytes, format: Format::Png, width: 40.0, height: 20.0, place, what: Content::default() }
    }

    fn sheet(blocks: Vec<Block>) -> Section {
        Section { blocks, width: 595.0, height: 842.0, margins: [50.0; 4], ..Section::default() }
    }

    #[test]
    fn pictures_are_written_hidden_and_stay_in_the_original() {
        let table = Table {
            widths: vec![100.0, 50.0],
            rows: vec![vec![Cell { span: 2, blocks: vec![line("cell")], ..Cell::default() }]],
            ..Table::default()
        };
        let inline = Place::Inline { align: Align::Center, left: 0.0, before: 3.0 };
        let stamp = picture(200, Place::OnPage { left: 300.0, top: 400.0, behind: true });
        let mut head = sheet(vec![Block::Picture(stamp), Block::Table(table), Block::Picture(picture(90, inline))]);
        head.header = vec![Block::Picture(picture(90, inline)), line(&format!("page {PAGE} of {PAGES}"))];
        let mut wide = sheet(vec![line("last")]);
        (wide.width, wide.height) = (842.0, 595.0);
        let pkg = Package::read(&write(&[head, wide]).0.write().unwrap()).unwrap();
        // The same picture is stored once.
        assert_eq!(pkg.entries.iter().filter(|e| e.name.starts_with("word/media/")).count(), 2);
        check(&pkg);
        let body = pkg.part_str("word/document.xml").unwrap();
        assert!(body.contains("behindDoc=\"1\"") && body.contains("w:orient=\"landscape\""));
        assert!(body.find("<wp:anchor") < body.find("<w:tbl>"), "a stamp is not tied to a cell");

        let mut hidden = pkg.clone();
        assert_eq!(sanitize(&mut hidden).unwrap().images, 2);
        check(&hidden);
        let texts = |p: &Package| p.paragraphs().unwrap().into_iter().map(|p| p.text).collect::<Vec<_>>();
        assert_eq!(texts(&hidden), texts(&pkg));
        for e in hidden.entries.iter().filter(|e| e.name.starts_with("word/media/")) {
            assert!(pkg.entries.iter().all(|o| o.data != e.data), "a real picture is left");
        }
        // A finished translation starts from the original, so its pictures are the real ones.
        let ps = pkg.paragraphs().unwrap();
        let at = ps.iter().position(|p| p.text == "last").unwrap();
        let mut done = pkg.clone();
        done.replace(&ps, &[ParagraphEdit { paragraph: at, replacements: vec![(0..4, "ultimo".into())] }]).unwrap();
        check(&done);
        let media = |p: &Package| {
            p.entries.iter().filter(|e| e.name.contains("media/")).map(|e| e.data.clone()).collect::<Vec<_>>()
        };
        assert_eq!(media(&done), media(&pkg));
    }

    #[test]
    fn a_diagram_is_not_a_text() {
        let para = |t: &str| {
            Block::Para(Para { runs: vec![Run { text: t.into(), style: Style::default() }], ..Para::default() })
        };
        assert!(is_text(&[para("Настоящим подтверждаю, что получил документы"), para("Дата 12.05.2025")]));
        let labels: Vec<Block> = ["Вход", "Слой", "Сумма", "Выход"].iter().cycle().take(20).map(|t| para(t)).collect();
        assert!(!is_text(&labels));
    }

    #[test]
    fn word_accepts_everything_the_writer_can_write() {
        let edge = Some(Edge { double: true, ..Edge::THIN });
        let style = Style {
            bold: true,
            italic: true,
            underline: true,
            strike: true,
            raise: Raise::Super,
            color: Some([1, 2, 3]),
            back: Some([4, 5, 6]),
            spacing: 0.3,
            stretch: 0.9,
            ..Style::default()
        };
        let text = "a\tb\n\u{1}\u{FFFF}<&\"".to_string();
        let full = |pitch, align| {
            let tab = |kind, leader| Tab { at: 50.0, kind, leader };
            Block::Para(Para {
                runs: vec![Run { text: text.clone(), style: style.clone() }, Run::default()],
                tabs: vec![tab(TabKind::Center, Leader::Dots), tab(TabKind::Right, Leader::Underscore)],
                rule_above: edge,
                rule_below: edge,
                shade: Some([9, 9, 9]),
                first: -10.0,
                before: -5.0,
                new_page: true,
                pitch,
                align,
                ..Para::default()
            })
        };
        let inline = Block::Picture(picture(9, Place::Inline { align: Align::Right, left: 5.0, before: 3.0 }));
        let float = Block::Picture(picture(8, Place::OnPage { left: -3.0, top: 4.0, behind: false }));
        let cell = |blocks: Vec<Block>, merge, turn, stand| Cell {
            span: 1,
            merge,
            borders: [edge; 4],
            shade: Some([7, 7, 7]),
            turn,
            stand,
            blocks,
        };
        let small = |blocks: Vec<Block>| {
            let rows = vec![
                vec![cell(blocks, Some(true), Turn::Up, Stand::Middle), cell(vec![], None, Turn::Down, Stand::Bottom)],
                vec![Cell { span: 1, merge: Some(false), ..Cell::default() }, Cell { span: 1, ..Cell::default() }],
            ];
            let heights = vec![20.0, 0.0];
            Table { widths: vec![0.0, 50.0], rows, heights, left: -4.0, pad: [2.0, 2.0], head: 1, ..Table::default() }
        };
        let nested = Block::Table(small(vec![Block::Table(small(vec![float.clone()])), Block::Table(small(vec![]))]));
        let squared = Table {
            widths: vec![5.0; 80],
            rows: vec![(0..80).map(|_| Cell { span: 1, blocks: vec![line("x")], ..Cell::default() }).collect()],
            ..Table::default()
        };
        let aside = Table { on_page: Some([0.0, 900.0]), ..small(vec![line("up")]) };
        let mut one = sheet(vec![
            full(Pitch::Exact(0.0), Align::Both),
            full(Pitch::Times(1.5), Align::Left),
            float.clone(),
            nested.clone(),
            Block::Table(aside),
            Block::Table(squared),
            inline.clone(),
            float.clone(),
        ]);
        one.header = vec![nested.clone()];
        one.footer = vec![float.clone(), full(Pitch::AtLeast(9.0), Align::Center)];
        one.first = Some((vec![inline], vec![]));
        one.start = Some(5);
        // A poster larger than Word allows, a section without anything, one that ends with a table.
        let poster = Section { width: 3400.0, height: 2400.0, ..one.clone() };
        let (pkg, origins) = write(&[one, poster, sheet(vec![]), sheet(vec![nested])]);
        check(&Package::read(&pkg.write().unwrap()).unwrap());
        assert_eq!(origins.len(), pkg.paragraphs().unwrap().len(), "one for every paragraph");
    }

    #[test]
    fn an_exact_line_does_not_cut_letters_or_pictures() {
        let of = |text: &str, pitch| {
            let runs = vec![Run { text: text.into(), style: Style { size: 10.0, ..Style::default() } }];
            Para { runs, pitch, before: 5.0, ..Para::default() }
        };
        assert_eq!(pitch(&of("text", Pitch::Exact(7.0)), false), (Pitch::Exact(9.0), 2.0));
        assert_eq!(pitch(&of("text", Pitch::Exact(12.0)), false), (Pitch::Exact(12.0), 0.0));
        assert_eq!(pitch(&of("", Pitch::Exact(1.0)), false), (Pitch::Exact(1.0), 0.0));
        assert_eq!(pitch(&of("text", Pitch::Exact(7.0)), true), (Pitch::AtLeast(7.0), 0.0));
        // The box to tick comes from another font.
        assert!(matches!(pitch(&of("☐ yes", Pitch::Font), false).0, Pitch::Exact(v) if (v - 11.5).abs() < 0.1));
        assert_eq!(pitch(&of("№ 5 → «я» ● é", Pitch::Font), false).0, Pitch::Font);
    }

    #[test]
    fn word_accepts_a_text_pasted_from_a_chat() {
        use crate::docx::Line;
        let runs = |t: &str| vec![(t.to_string(), "<w:b/>")];
        let row = |n: usize| Line::Row((0..n).map(|_| runs("x")).collect());
        let pkg = Package::pasted(&[Line::Text(runs("a\tb")), row(3), row(3), Line::Text(runs("c")), row(2)], true);
        check(&pkg);
        check(&Package::plain(&["one\ttwo", "\u{FFFE}"]));
    }
}
