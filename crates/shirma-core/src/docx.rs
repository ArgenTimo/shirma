//! Reads and writes DOCX. Only the text changes; the rest of the markup stays byte for byte.

use crate::lang::Lang;
use crate::numbering;
use crate::xml::{self, Scanner, TokenKind};
use std::fmt;
use std::io::{Cursor, Read, Write};
use std::ops::Range;

const MAX_ENTRIES: usize = 10_000;
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;

/// Errors carry no document content, so they are safe to log.
#[derive(Debug)]
pub enum DocxError {
    NotDocx,
    Encrypted,
    TooLarge,
    BadXml {
        part: String,
        offset: usize,
    },
    Io(std::io::ErrorKind),
    /// A hidden place has no exact record, so the data could not be put back.
    Unrecorded,
}

impl fmt::Display for DocxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotDocx => write!(f, "not a Word document (.docx)"),
            Self::Encrypted => write!(f, "the document is password protected"),
            Self::TooLarge => write!(f, "the document is too large"),
            Self::Unrecorded => write!(f, "a hidden place has no record"),
            Self::BadXml { part, offset } => write!(f, "part {part} is damaged (at {offset})"),
            Self::Io(k) => write!(f, "read or write error: {k}"),
        }
    }
}
impl std::error::Error for DocxError {}

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Clone)]
pub struct Package {
    pub entries: Vec<Entry>,
}

impl Package {
    /// A plain document made of lines, for a translation pasted as text rather than a file.
    pub fn plain(lines: &[&str]) -> Self {
        let text = |l: &&str| {
            let parts: Vec<String> =
                l.split('\t').map(|p| format!("<w:t xml:space=\"preserve\">{}</w:t>", xml::escape(p))).collect();
            format!("<w:p><w:r>{}</w:r></w:p>", parts.join("<w:tab/>"))
        };
        let body: String = lines.iter().map(text).collect();
        let head = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
        let word = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let office = "http://schemas.openxmlformats.org/package/2006";
        let main = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
        let part =
            |name: &str, data: String| Entry { name: name.to_string(), data: format!("{head}{data}").into_bytes() };
        Self {
            entries: vec![
                part(
                    "[Content_Types].xml",
                    format!(
                        "<Types xmlns=\"{office}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"{main}\"/></Types>"
                    ),
                ),
                part(
                    "_rels/.rels",
                    format!(
                        "<Relationships xmlns=\"{office}/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>"
                    ),
                ),
                part(
                    "word/document.xml",
                    format!("<w:document xmlns:w=\"{word}\"><w:body>{body}<w:sectPr/></w:body></w:document>"),
                ),
            ],
        }
    }

    pub fn read(bytes: &[u8]) -> Result<Self, DocxError> {
        // A password-protected document is an OLE container, not a zip.
        if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            return Err(DocxError::Encrypted);
        }
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| DocxError::NotDocx)?;
        if zip.len() > MAX_ENTRIES {
            return Err(DocxError::TooLarge);
        }
        let mut left = MAX_UNPACKED;
        let mut entries = Vec::with_capacity(zip.len());
        for i in 0..zip.len() {
            let file = zip.by_index(i).map_err(|_| DocxError::NotDocx)?;
            if file.is_dir() {
                continue;
            }
            let name = file.name().map_err(|_| DocxError::NotDocx)?.into_owned();
            let mut data = Vec::new();
            // The size in the header is not trusted: we count the unpacked bytes ourselves.
            file.take(left + 1).read_to_end(&mut data).map_err(|e| DocxError::Io(e.kind()))?;
            left = left.checked_sub(data.len() as u64).ok_or(DocxError::TooLarge)?;
            entries.push(Entry { name, data });
        }
        let pkg = Self { entries };
        if pkg.get("[Content_Types].xml").is_none() || pkg.main_part().is_none() {
            return Err(DocxError::NotDocx);
        }
        Ok(pkg)
    }

    pub fn write(&self) -> Result<Vec<u8>, DocxError> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        // Same time for every part: the edit date is also information about the document.
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        for e in &self.entries {
            zip.start_file(&e.name, opts).map_err(|_| DocxError::Io(std::io::ErrorKind::Other))?;
            zip.write_all(&e.data).map_err(|e| DocxError::Io(e.kind()))?;
        }
        let out = zip.finish().map_err(|_| DocxError::Io(std::io::ErrorKind::Other))?;
        Ok(out.into_inner())
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.entries.iter().find(|e| e.name == name).map(|e| e.data.as_slice())
    }

    fn main_part(&self) -> Option<&str> {
        self.entries.iter().map(|e| e.name.as_str()).find(|n| *n == "word/document.xml")
    }

    /// All parts that may hold visible or hidden text. The main text comes first.
    pub fn text_parts(&self) -> Vec<String> {
        let mut parts: Vec<String> = self.entries.iter().map(|e| e.name.clone()).filter(|n| is_text_part(n)).collect();
        parts.sort_by_key(|n| (n != "word/document.xml", n.clone()));
        parts
    }

    pub fn paragraphs(&self) -> Result<Vec<Paragraph>, DocxError> {
        let mut out = Vec::new();
        for part in self.text_parts() {
            let text = self.part_str(&part)?;
            out.extend(scan_part(&part, text)?);
        }
        Ok(out)
    }

    pub fn part_str(&self, part: &str) -> Result<&str, DocxError> {
        let data = self.get(part).ok_or(DocxError::NotDocx)?;
        std::str::from_utf8(data).map_err(|e| DocxError::BadXml { part: part.to_string(), offset: e.valid_up_to() })
    }

    pub fn set(&mut self, part: &str, data: Vec<u8>) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.name == part) {
            e.data = data;
        }
    }

    pub fn add(&mut self, name: &str, data: Vec<u8>) {
        self.entries.push(Entry { name: name.to_string(), data });
    }

    /// A header or footer: the part itself, its type and the reference to it.
    pub(crate) fn attach(&mut self, kind: &str, text: &str, rels: &mut String, id: usize) {
        let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        rels.push_str(&format!("<Relationship Id=\"rId{id}\" Type=\"{office}/{kind}\" Target=\"{kind}1.xml\"/>"));
        let main = "application/vnd.openxmlformats-officedocument.wordprocessingml";
        let types = self.part_str("[Content_Types].xml").unwrap_or_default().replace(
            "</Types>",
            &format!("<Override PartName=\"/word/{kind}1.xml\" ContentType=\"{main}.{kind}+xml\"/></Types>"),
        );
        self.set("[Content_Types].xml", types.into_bytes());
        self.add(&format!("word/{kind}1.xml"), text.as_bytes().to_vec());
    }

    /// Translates «Статья %1.» in automatic numbering.
    pub fn translate_numbering(&mut self, from: Lang, to: Lang) -> Result<(), DocxError> {
        let part = "word/numbering.xml";
        if self.get(part).is_none() {
            return Ok(());
        }
        let src = self.part_str(part)?;
        let mut edits = Vec::new();
        for t in Scanner::new(src) {
            let t = t.map_err(|e| DocxError::BadXml { part: part.to_string(), offset: e.offset })?;
            if t.name == "w:lvlText" {
                let values = xml::attributes(src, t.range).into_iter().filter(|(k, _)| *k == "w:val");
                edits.extend(values.map(|(_, r)| (r.clone(), numbering::translate(&src[r], from, to))));
            }
        }
        let new = xml::splice(src, edits);
        self.set(part, new.into_bytes());
        Ok(())
    }

    /// Proofing language: otherwise Word underlines the whole translation in red.
    pub fn set_language(&mut self, tag: &str) -> Result<(), DocxError> {
        let mut parts = self.text_parts();
        parts.push("word/styles.xml".to_string());
        parts.retain(|p| self.get(p).is_some());
        for part in parts {
            let src = self.part_str(&part)?;
            let mut edits = Vec::new();
            for t in Scanner::new(src) {
                let t = t.map_err(|e| DocxError::BadXml { part: part.clone(), offset: e.offset })?;
                if t.name == "w:lang" {
                    let attributes = xml::attributes(src, t.range);
                    edits.extend(
                        attributes.into_iter().filter(|(k, _)| *k == "w:val").map(|(_, r)| (r, tag.to_string())),
                    );
                }
            }
            let new = xml::splice(src, edits);
            self.set(&part, new.into_bytes());
        }
        Ok(())
    }

    /// Changes paragraph text. A paragraph's number is its position in the `paragraphs()` result.
    pub fn replace(&mut self, paragraphs: &[Paragraph], edits: &[ParagraphEdit]) -> Result<(), DocxError> {
        let mut by_part: std::collections::BTreeMap<&str, Vec<(Range<usize>, String)>> = Default::default();
        for e in edits {
            let p = &paragraphs[e.paragraph];
            by_part.entry(&p.part).or_default().extend(p.xml_edits(&e.replacements));
        }
        for (part, edits) in by_part {
            let new = xml::splice(self.part_str(part)?, edits);
            self.set(part, new.into_bytes());
        }
        Ok(())
    }
}

fn is_text_part(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("word/") else {
        return false;
    };
    if !rest.ends_with(".xml") || rest.contains("_rels/") {
        return false;
    }
    [
        "document",
        "header",
        "footer",
        "footnotes",
        "endnotes",
        "comments",
        "charts/chart",
        "diagrams/data",
        "diagrams/drawing",
    ]
    .iter()
    .any(|p| rest.starts_with(p))
}

#[derive(Debug, Clone)]
pub struct Segment {
    /// Position in the paragraph text.
    pub text: Range<usize>,
    /// Position in the XML; `None` for tabs and line breaks, which must not be changed.
    xml: Option<Range<usize>>,
    /// Where to insert `xml:space="preserve"` if it is missing.
    space_at: Option<usize>,
    /// The run's formatting properties as one string, without the language: equal strings look the same.
    pub format: String,
}

impl Segment {
    /// A tab or a line break: there is no text in it.
    pub fn is_fixed(&self) -> bool {
        self.xml.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct Paragraph {
    pub part: String,
    pub text: String,
    pub in_table: bool,
    /// A new page starts before this paragraph (according to Word's markup).
    pub page_break_before: bool,
    pub segments: Vec<Segment>,
}

pub struct ParagraphEdit {
    pub paragraph: usize,
    /// Positions in the paragraph text and the new text; they do not overlap.
    pub replacements: Vec<(Range<usize>, String)>,
}

impl Paragraph {
    fn xml_edits(&self, replacements: &[(Range<usize>, String)]) -> Vec<(Range<usize>, String)> {
        let mut edits = Vec::new();
        let mut placed = vec![false; replacements.len()];
        for seg in &self.segments {
            let Some(xml_range) = &seg.xml else { continue };
            let mut new = String::new();
            let mut pos = seg.text.start;
            let mut touched = false;
            for (i, (r, text)) in replacements.iter().enumerate() {
                let start = r.start.max(seg.text.start);
                let end = r.end.min(seg.text.end);
                if start >= end {
                    continue;
                }
                touched = true;
                new.push_str(&self.text[pos..start]);
                // All the new text goes to the first run, which also sets the formatting.
                if !placed[i] {
                    new.push_str(text);
                    placed[i] = true;
                }
                pos = end;
            }
            if !touched {
                continue;
            }
            new.push_str(&self.text[pos..seg.text.end]);
            if let Some(at) = seg.space_at.filter(|_| new.starts_with(' ') || new.ends_with(' ')) {
                edits.push((at..at, " xml:space=\"preserve\"".to_string()));
            }
            edits.push((xml_range.clone(), xml::escape(&new)));
        }
        edits
    }
}

#[derive(Default)]
struct Building {
    text: String,
    segments: Vec<Segment>,
    page_break: bool,
    in_table: bool,
}

/// Prefixes under which the file declares the namespaces we need.
fn prefixes(src: &str, uris: &[&str]) -> Result<Vec<String>, xml::XmlError> {
    let mut out = Vec::new();
    for token in Scanner::new(src) {
        let token = token?;
        if !matches!(token.kind, TokenKind::Open | TokenKind::Empty) {
            continue;
        }
        for (name, value) in xml::attributes(src, token.range) {
            let Some(prefix) = name.strip_prefix("xmlns") else { continue };
            let prefix = prefix.trim_start_matches(':').to_string();
            if uris.contains(&xml::unescape(&src[value]).as_str()) && !out.contains(&prefix) {
                out.push(prefix);
            }
        }
    }
    Ok(out)
}

fn without_language(properties: &str) -> String {
    let mut out = String::new();
    let mut pos = 0;
    for t in Scanner::new(properties).flatten() {
        let local = t.name.rsplit(':').next().unwrap_or("");
        if matches!(local, "lang" | "noProof") {
            out.push_str(&properties[pos..t.range.start]);
            pos = t.range.end;
        }
    }
    out.push_str(&properties[pos..]);
    out
}

/// Markup numbers and words that are stored as text but are not visible on the page.
const STRUCTURAL: [&str; 7] =
    ["posOffset", "align", "pctWidth", "pctHeight", "pctPosHOffset", "pctPosVOffset", "relyOnVML"];

/// Drawing positions and service fields of charts (`sanitize` erases their content).
fn structural(tag: &(char, String)) -> bool {
    match tag.0 {
        '-' => STRUCTURAL.contains(&tag.1.as_str()),
        'c' => tag.1 == "f" || tag.1 == "formatCode",
        _ => false,
    }
}

pub(crate) const W_NS: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];
const A_NS: [&str; 2] =
    ["http://schemas.openxmlformats.org/drawingml/2006/main", "http://purl.oclc.org/ooxml/drawingml/main"];
const M_NS: [&str; 2] =
    ["http://schemas.openxmlformats.org/officeDocument/2006/math", "http://purl.oclc.org/ooxml/officeDocument/math"];
const C_NS: [&str; 2] =
    ["http://schemas.openxmlformats.org/drawingml/2006/chart", "http://purl.oclc.org/ooxml/drawingml/chart"];

fn scan_part(part: &str, src: &str) -> Result<Vec<Paragraph>, DocxError> {
    let bad = |offset| DocxError::BadXml { part: part.to_string(), offset };
    let ns = |uris: &[&str]| prefixes(src, uris).map_err(|e| bad(e.offset));
    let (w, a, c, m) = (ns(&W_NS)?, ns(&A_NS)?, ns(&C_NS)?, ns(&M_NS)?);
    // Unknown markup: do not pretend the document is empty.
    if part == "word/document.xml" && w.is_empty() {
        return Err(bad(0));
    }
    let split = |name: &'_ str| -> (char, String) {
        let (p, local) = name.split_once(':').unwrap_or(("", name));
        let has = |list: &[String]| list.iter().any(|x| x == p);
        let ns = if has(&w) {
            'w'
        } else if has(&a) {
            'a'
        } else if has(&c) {
            'c'
        } else if has(&m) {
            'm'
        } else {
            '-'
        };
        (ns, local.to_string())
    };

    let mut done: Vec<(usize, Paragraph)> = Vec::new();
    // Paragraphs can be nested: a text box sits inside a paragraph.
    let mut stack: Vec<(usize, Building)> = Vec::new();
    let mut order = 0;
    let mut table_depth = 0usize;
    let mut pending_break = false;
    let mut current = (' ', String::new());
    let mut format = String::new();
    let mut format_from: Option<usize> = None;
    // The open text node: the end of its opening tag, where an attribute can be inserted.
    let mut text_node: Option<(usize, Option<usize>)> = None;

    let finish = |idx: usize, b: Building, done: &mut Vec<(usize, Paragraph)>| {
        done.push((
            idx,
            Paragraph {
                part: part.to_string(),
                text: b.text,
                in_table: b.in_table,
                page_break_before: b.page_break,
                segments: b.segments,
            },
        ));
    };

    for token in Scanner::new(src) {
        let token = token.map_err(|e| bad(e.offset))?;
        if token.kind == TokenKind::Other {
            continue;
        }
        if token.kind == TokenKind::Text {
            // Text in an unfamiliar place becomes its own paragraph: it must not be missed.
            let raw = &src[token.range.clone()];
            if text_node.is_none() && !raw.trim().is_empty() && !structural(&current) {
                let text = xml::unescape(raw);
                let segments = vec![Segment {
                    text: 0..text.len(),
                    xml: Some(token.range.clone()),
                    space_at: None,
                    format: String::new(),
                }];
                done.push((
                    order,
                    Paragraph {
                        part: part.to_string(),
                        text,
                        in_table: table_depth > 0,
                        page_break_before: false,
                        segments,
                    },
                ));
                order += 1;
            }
            continue;
        }
        let (ns, local) = split(token.name);
        current = if token.kind == TokenKind::Open { (ns, local.clone()) } else { (' ', String::new()) };
        match (token.kind, ns, local.as_str()) {
            (TokenKind::Open, 'w' | 'a', "p") | (TokenKind::Open, 'c', "v") => {
                let b = Building {
                    page_break: std::mem::take(&mut pending_break),
                    in_table: table_depth > 0,
                    ..Default::default()
                };
                stack.push((order, b));
                order += 1;
                if ns == 'c' {
                    text_node = Some((token.range.end, None));
                }
            }
            (TokenKind::Close, 'w' | 'a', "p") => {
                let (idx, b) = stack.pop().ok_or(bad(token.range.start))?;
                finish(idx, b, &mut done);
            }
            (TokenKind::Open, 'w', "r") => format.clear(),
            (TokenKind::Open, 'w', "rPr") => format_from = Some(token.range.end),
            (TokenKind::Close, 'w', "rPr") => {
                if let Some(start) = format_from.take() {
                    format = without_language(&src[start..token.range.start]);
                }
            }
            (TokenKind::Open, 'w', "tbl") => table_depth += 1,
            (TokenKind::Close, 'w', "tbl") => table_depth = table_depth.saturating_sub(1),
            (TokenKind::Open, 'w', "t" | "delText" | "instrText" | "delInstrText")
            | (TokenKind::Open, 'a' | 'm', "t") => {
                let tag = &src[token.range.clone()];
                let space = (ns == 'w' && !tag.contains("xml:space")).then_some(token.range.end - 1);
                text_node = Some((token.range.end, space));
            }
            (TokenKind::Close, 'w', "t" | "delText" | "instrText" | "delInstrText")
            | (TokenKind::Close, 'a' | 'm', "t")
            | (TokenKind::Close, 'c', "v") => {
                if let (Some((start, space_at)), Some((_, b))) = (text_node.take(), stack.last_mut()) {
                    let xml_range = start..token.range.start;
                    let from = b.text.len();
                    b.text.push_str(&xml::unescape(&src[xml_range.clone()]));
                    b.segments.push(Segment {
                        text: from..b.text.len(),
                        xml: Some(xml_range),
                        space_at,
                        format: format.clone(),
                    });
                }
                if ns == 'c'
                    && let Some((idx, b)) = stack.pop()
                {
                    finish(idx, b, &mut done);
                }
            }
            // A tab stop in paragraph settings is not a character in the text.
            (TokenKind::Empty, 'w', "tab") if src[token.range.clone()].contains(":pos=") => {}
            (TokenKind::Empty, 'w', "tab" | "br" | "cr" | "noBreakHyphen") | (TokenKind::Empty, 'a', "br") => {
                if local == "br" && src[token.range.clone()].contains("\"page\"") {
                    pending_break = true;
                }
                if let Some((_, b)) = stack.last_mut() {
                    let from = b.text.len();
                    b.text.push(match local.as_str() {
                        "tab" => '\t',
                        "noBreakHyphen" => '-',
                        _ => '\n',
                    });
                    b.segments.push(Segment {
                        text: from..b.text.len(),
                        xml: None,
                        space_at: None,
                        format: String::new(),
                    });
                }
            }
            (TokenKind::Empty, 'w', "lastRenderedPageBreak" | "pageBreakBefore") => match stack.last_mut() {
                Some((_, b)) if b.text.is_empty() => b.page_break = true,
                _ => pending_break = true,
            },
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(bad(src.len()));
    }
    done.sort_by_key(|(i, _)| *i);
    Ok(done.into_iter().map(|(_, p)| p).collect())
}
