//! Reads and writes DOCX. Only the text changes; the rest of the markup stays byte for byte.

use crate::lang::Lang;
use crate::numbering;
use crate::sanitize::{Names, is_kind};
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
            // An old .doc is the same kind of container; its text stream has a name of its own.
            let stream: Vec<u8> = "WordDocument".encode_utf16().flat_map(u16::to_le_bytes).collect();
            let old = bytes.windows(stream.len()).any(|w| w == stream);
            return Err(if old { DocxError::NotDocx } else { DocxError::Encrypted });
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
        let mut pkg = Self { entries };
        if pkg.get("[Content_Types].xml").is_none() || pkg.main_part().is_none() {
            return Err(DocxError::NotDocx);
        }
        crate::sanitize::ordinary_document(&mut pkg)?;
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

    /// Usually `word/document.xml`, but Word on the web also writes `word/document2.xml`.
    fn main_part(&self) -> Option<&str> {
        self.entries.iter().map(|e| e.name.as_str()).find(|n| is_main_part(n))
    }

    /// All parts that may hold visible or hidden text. The main text comes first.
    pub fn text_parts(&self) -> Vec<String> {
        let mut parts: Vec<String> = self.entries.iter().map(|e| e.name.clone()).filter(|n| is_text_part(n)).collect();
        parts.sort_by_key(|n| (!is_main_part(n), n.clone()));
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
        let part = self.entries.iter().map(|e| e.name.clone()).find(|n| is_kind(n, &["numbering"]));
        let Some(part) = part.as_deref() else { return Ok(()) };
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
        parts.extend(self.entries.iter().map(|e| e.name.clone()).filter(|n| is_kind(n, &["styles"])));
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
        let mut names = None;
        let mut spread = Vec::with_capacity(edits.len());
        for e in edits {
            let p = &paragraphs[e.paragraph];
            let whole = p.is_rewritten(&e.replacements);
            if whole && names.is_none() && !p.codes().is_empty() {
                names = Some(Names::collect(self)?);
            }
            let new = if whole { p.spread(&e.replacements, names.as_ref()) } else { None };
            spread.push(ParagraphEdit {
                paragraph: e.paragraph,
                replacements: new.unwrap_or_else(|| e.replacements.clone()),
            });
        }
        self.replace_exactly(paragraphs, &spread)
    }

    /// Changes exactly these places, field codes included.
    pub(crate) fn replace_exactly(
        &mut self,
        paragraphs: &[Paragraph],
        edits: &[ParagraphEdit],
    ) -> Result<(), DocxError> {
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

fn is_main_part(name: &str) -> bool {
    let number = name.strip_prefix("word/document").and_then(|n| n.strip_suffix(".xml"));
    number.is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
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
    /// The run's formatting properties as one string, without the language, and the field, link or tracked change
    /// it belongs to: runs with equal strings may be joined.
    pub format: String,
    role: Role,
    /// The segment is a whole tag (a non-breaking hyphen); a replacement needs this text tag around it.
    text_tag: Option<String>,
}

/// A field inside a field, or the end of a paragraph, cuts a field code into pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Piece {
    First,
    /// The rest of a field that may keep its text.
    Rest,
    /// The rest of a field that keeps only its command.
    Cut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Plain,
    /// A field code such as `PAGE`: not visible on the page.
    Code {
        field: usize,
        piece: Piece,
    },
    /// Inserted or deleted with tracked changes.
    Tracked,
}

impl Segment {
    /// A tab or a line break: there is no text in it.
    pub fn is_fixed(&self) -> bool {
        self.xml.is_none()
    }

    fn is_code(&self) -> bool {
        matches!(self.role, Role::Code { .. })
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

type Edits = Vec<(Range<usize>, String)>;

impl Paragraph {
    /// Where the field codes are in the text, and whether the code starts there: a field inside a field cuts the
    /// outer code. Word may also cut one code into several runs.
    pub(crate) fn codes(&self) -> Vec<(Range<usize>, Piece)> {
        let mut out: Vec<(Range<usize>, Piece, usize)> = Vec::new();
        for s in &self.segments {
            let Role::Code { field, piece } = s.role else { continue };
            match out.last_mut() {
                Some((last, _, f)) if last.end == s.text.start && *f == field => last.end = s.text.end,
                _ => out.push((s.text.clone(), piece, field)),
            }
        }
        out.into_iter().map(|(r, piece, _)| (r, piece)).collect()
    }

    /// The whole text is new, run by run, as after the translation. A place to hide never ends so evenly: it holds
    /// a code together with visible text.
    fn is_rewritten(&self, replacements: &[(Range<usize>, String)]) -> bool {
        let solid = |s: &&Segment| !s.is_fixed() && !s.text.is_empty();
        let within = |s: &Segment, r: &Range<usize>| r.start <= s.text.start && s.text.end <= r.end;
        let mixed = |r: &Range<usize>| {
            let inside =
                || self.segments.iter().filter(|s| within(s, r) && !self.text[s.text.clone()].trim().is_empty());
            inside().any(|s| s.is_code()) && inside().any(|s| !s.is_code())
        };
        self.segments.iter().any(|s| s.role != Role::Plain)
            && self.segments.iter().filter(solid).all(|s| replacements.iter().any(|(r, _)| within(s, r)))
            && !replacements.iter().any(|(r, _)| mixed(r))
    }

    /// The new text holds field codes and tracked changes in one line with the visible text. Codes must stay codes
    /// and visible text must not get into them.
    fn spread(&self, replacements: &[(Range<usize>, String)], names: Option<&Names>) -> Option<Edits> {
        let text = xml::splice(&self.text, replacements.to_vec());
        // Stretches of visible text between the codes.
        let codes = self.codes();
        let mut visible: Vec<Vec<&Segment>> = vec![Vec::new(); codes.len() + 1];
        for s in self.segments.iter().filter(|s| !s.text.is_empty() && !s.is_code()) {
            visible[codes.iter().filter(|(c, _)| c.end <= s.text.start).count()].push(s);
        }
        let mut chunks: Vec<String> = Vec::new();
        let mut pos = 0;
        let mut lost = false;
        for (r, piece) in &codes {
            let code = &self.text[r.clone()];
            let clean = names.map_or_else(String::new, |n| n.clean_code(code, *piece));
            match find_code(&text[pos..], code, &clean) {
                Some(r) => {
                    chunks.push(text[pos..pos + r.start].to_string());
                    pos += r.end;
                }
                None => lost = true,
            }
        }
        chunks.push(text[pos..].to_string());
        if visible.iter().flatten().all(|s| s.is_fixed()) {
            // Only codes. If they are all known, the original ones stay.
            let same = !lost && chunks.iter().all(|c| c.trim().is_empty());
            return same.then(Vec::new);
        }
        if lost {
            // The translation came without some of the fields: only the visible text is spread.
            return Some(share(&self.text, &visible.concat(), &chunks.concat()));
        }
        // Text that has moved to a place without visible runs is not lost.
        for i in 0..chunks.len() {
            if visible[i].iter().all(|s| s.is_fixed()) && !chunks[i].trim().is_empty() {
                let near = (0..chunks.len())
                    .filter(|j| visible[*j].iter().any(|s| !s.is_fixed()))
                    .min_by_key(|j| j.abs_diff(i))?;
                let moved = std::mem::take(&mut chunks[i]);
                if near < i { chunks[near].push_str(&moved) } else { chunks[near].insert_str(0, &moved) }
            }
        }
        Some(visible.iter().zip(&chunks).flat_map(|(segments, text)| share(&self.text, segments, text)).collect())
    }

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
            if let Some(tag) = &seg.text_tag {
                let text = xml::escape(&new);
                let text = if new.is_empty() { new } else { format!("<{tag} xml:space=\"preserve\">{text}</{tag}>") };
                edits.push((xml_range.clone(), text));
                continue;
            }
            if let Some(at) = seg.space_at.filter(|_| new.starts_with(' ') || new.ends_with(' ')) {
                edits.push((at..at, " xml:space=\"preserve\"".to_string()));
            }
            edits.push((xml_range.clone(), xml::escape(&new)));
        }
        edits
    }
}

/// Where the code is in the new text: as it was, with the names `sanitize` gave, or at least the same command.
fn find_code(text: &str, code: &str, clean: &str) -> Option<Range<usize>> {
    let same = |c: &str| text.find(c).map(|at| at..at + c.len());
    if code.trim().is_empty() {
        return Some(0..0);
    }
    same(code).or_else(|| (!clean.trim().is_empty()).then(|| same(clean)).flatten()).or_else(|| {
        let quotes = code.matches('"').count();
        let start = text.find(code.split_whitespace().next()?)?;
        let last = text[start..].match_indices('"').nth(quotes.checked_sub(1)?)?.0;
        let end = start + last + 1;
        let tail = code.rsplit('"').next().unwrap_or("");
        Some(start..end + if text[end..].starts_with(tail) { tail.len() } else { 0 })
    })
}

/// Spreads the text over the runs. Tabs and line breaks stay in their places.
fn share(source: &str, segments: &[&Segment], text: &str) -> Edits {
    let fields: Vec<&[&Segment]> = segments.split(|s| s.is_fixed()).collect();
    let mut parts: Vec<String> = text.split(['\t', '\n']).map(str::to_string).collect();
    if parts.len() != fields.len() {
        let size = |i: &usize| fields[*i].iter().map(|s| s.text.len()).sum::<usize>();
        let big = (0..fields.len()).max_by_key(size).unwrap_or(0);
        let joined = parts.join(" ");
        parts = vec![String::new(); fields.len()];
        parts[big] = joined;
    }
    let mut out = Vec::new();
    for (field, part) in fields.iter().zip(&parts) {
        let groups: Vec<&[&Segment]> = field.chunk_by(|a, b| a.format == b.format).collect();
        let sizes: Vec<usize> = groups.iter().map(|g| g.iter().map(|s| s.text.len()).sum()).collect();
        let mut rest = part.as_str();
        for (i, g) in groups.iter().enumerate() {
            let want = rest.len() * sizes[i] / sizes[i..].iter().sum::<usize>().max(1);
            let old = |g: &[&Segment]| &source[g[0].text.start..g[g.len() - 1].text.end];
            let end = match groups.get(i + 1) {
                None => rest.len(),
                // What was not translated, such as a page number, tells exactly where a run ends.
                Some(_) if starts_with_words(rest, old(g)) => old(g).len(),
                Some(next) => landmark(rest, old(next)).unwrap_or_else(|| word_edge(rest, want)),
            };
            out.push((g[0].text.start..g[g.len() - 1].text.end, rest[..end].to_string()));
            rest = &rest[end..];
        }
    }
    out
}

fn starts_with_words(text: &str, start: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    text.strip_prefix(start).is_some_and(|rest| !(word(start.chars().next_back()) && word(rest.chars().next())))
}

/// The place of the next run, if it holds a number that is still in the text.
fn landmark(text: &str, next: &str) -> Option<usize> {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    if !next.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    text.match_indices(next)
        .map(|(at, _)| at)
        .find(|at| !word(text[..*at].chars().next_back()) && starts_with_words(&text[*at..], next))
}

fn word_edge(text: &str, want: usize) -> usize {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    text.char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .filter(|i| !(word(text[..*i].chars().next_back()) && word(text[*i..].chars().next())))
        .min_by_key(|i| i.abs_diff(want))
        .unwrap_or(0)
}

#[derive(Default)]
struct Building {
    text: String,
    segments: Vec<Segment>,
    page_break: bool,
    in_table: bool,
}

/// Prefixes under which the file declares the namespaces we need.
pub(crate) fn prefixes(src: &str, uris: &[&str]) -> Result<Vec<String>, xml::XmlError> {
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
        'w' => tag.1 == "fldData" || tag.1 == "binData",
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
    if is_main_part(part) && w.is_empty() {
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
    // Properties before a tracked change are nested in the current ones.
    let mut format_depth = 0usize;
    // Fields, links and tracked changes: the text on the two sides of their borders must not be joined.
    let mut zone = 0usize;
    let mut tracked = 0usize;
    // Open fields: the number, and whether their code has already begun.
    let mut fields: Vec<(usize, bool)> = Vec::new();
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
            let blank = raw.trim_start_matches('\u{feff}').trim().is_empty();
            let binary = current.0 == 'w' && structural(&current);
            if text_node.is_none() && !blank && (binary || !structural(&current)) {
                // Encoded data is not text for reading: `sanitize` erases it, only its number stays.
                let text = if binary { String::new() } else { xml::unescape(raw) };
                let segments = vec![Segment {
                    text: 0..text.len(),
                    xml: Some(token.range.clone()),
                    space_at: None,
                    format: String::new(),
                    role: Role::Plain,
                    text_tag: None,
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
            (TokenKind::Open, 'w', "rPr") => {
                format_depth += 1;
                format_from.get_or_insert(token.range.end);
            }
            (TokenKind::Close, 'w', "rPr") => {
                format_depth = format_depth.saturating_sub(1);
                if format_depth == 0
                    && let Some(start) = format_from.take()
                {
                    format = without_language(&src[start..token.range.start]);
                }
            }
            (TokenKind::Open, 'w', "ins" | "del" | "moveFrom" | "moveTo") => (zone, tracked) = (zone + 1, tracked + 1),
            (TokenKind::Close, 'w', "ins" | "del" | "moveFrom" | "moveTo") => {
                (zone, tracked) = (zone + 1, tracked.saturating_sub(1));
            }
            (TokenKind::Open | TokenKind::Empty, 'w', "fldChar") => {
                zone += 1;
                let tag = &src[token.range.clone()];
                if tag.contains("begin") {
                    fields.push((zone, false));
                } else if tag.contains("end") {
                    fields.pop();
                }
            }
            (TokenKind::Open | TokenKind::Close, 'w', "fldSimple" | "hyperlink") => zone += 1,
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
                let role = match local.as_str() {
                    "instrText" | "delInstrText" => match fields.last_mut() {
                        Some((field, begun)) => {
                            let piece = if std::mem::replace(begun, true) { Piece::Rest } else { Piece::First };
                            Role::Code { field: *field, piece }
                        }
                        None => Role::Code { field: 0, piece: Piece::First },
                    },
                    _ if tracked > 0 => Role::Tracked,
                    _ => Role::Plain,
                };
                // A formula can stand between paragraphs.
                let alone = stack.is_empty() && text_node.is_some();
                if alone {
                    stack.push((order, Building { in_table: table_depth > 0, ..Default::default() }));
                    order += 1;
                }
                if let (Some((start, space_at)), Some((_, b))) = (text_node.take(), stack.last_mut()) {
                    let xml_range = start..token.range.start;
                    let from = b.text.len();
                    b.text.push_str(&xml::unescape(&src[xml_range.clone()]));
                    b.segments.push(Segment {
                        text: from..b.text.len(),
                        xml: Some(xml_range),
                        space_at,
                        format: format!("{zone}{format}"),
                        role,
                        text_tag: None,
                    });
                }
                if (ns == 'c' || alone)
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
                    // The hyphen can be a part of a name or a number, so it is replaced together with them.
                    let hyphen = local == "noBreakHyphen";
                    let prefix = token.name.strip_suffix("noBreakHyphen").unwrap_or("");
                    b.segments.push(Segment {
                        text: from..b.text.len(),
                        xml: hyphen.then(|| token.range.clone()),
                        space_at: None,
                        format: if hyphen { format!("{zone}{format}") } else { String::new() },
                        role: if hyphen && tracked > 0 { Role::Tracked } else { Role::Plain },
                        text_tag: hyphen.then(|| format!("{prefix}t")),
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
    cut_rests(&mut done);
    Ok(done.into_iter().map(|(_, p)| p).collect())
}

/// The command at the start of a field decides about the rest of its code, in the next paragraphs too.
fn cut_rests(paragraphs: &mut [(usize, Paragraph)]) {
    let mut whole: std::collections::BTreeMap<usize, String> = Default::default();
    for (_, p) in paragraphs.iter() {
        for s in &p.segments {
            if let Role::Code { field, .. } = s.role {
                whole.entry(field).or_default().push_str(&p.text[s.text.clone()]);
            }
        }
    }
    let kept: std::collections::BTreeMap<usize, bool> =
        whole.into_iter().map(|(field, code)| (field, crate::sanitize::keeps_text(&code))).collect();
    for s in paragraphs.iter_mut().flat_map(|(_, p)| &mut p.segments) {
        if let Role::Code { field, piece } = &mut s.role
            && *piece == Piece::Rest
            && !kept[field]
        {
            *piece = Piece::Cut;
        }
    }
}
