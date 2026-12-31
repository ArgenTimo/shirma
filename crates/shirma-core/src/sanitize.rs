//! Removes what is not visible on the page: author, pictures, links, attachments.
//!
//! Nothing needs to be put back: the finished translation is built on the original's frame.

use crate::docx::{DocxError, Package, Paragraph, ParagraphEdit, Piece, Place, W_NS, prefixes};
use crate::numbering;
use crate::xml::{self, Scanner, TokenKind};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const GRAY_PNG: &[u8] = include_bytes!("../assets/gray.png");

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub images: usize,
    pub links: usize,
    pub embedded: usize,
}

pub fn sanitize(pkg: &mut Package) -> Result<Report, DocxError> {
    let mut report = Report::default();
    drop_parts(pkg, |n| !allowed(n))?;
    drop_vectors(pkg)?;
    replace_media(pkg, &mut report)?;
    let mut names_given = Names::collect(pkg)?;
    clean_codes(pkg, &names_given)?;
    let names: Vec<String> = pkg.entries.iter().map(|e| e.name.clone()).collect();
    for name in names {
        if name.ends_with(".rels") {
            clean_links(pkg, &name, &mut report)?;
        } else if name.starts_with("word/embeddings/") || name.starts_with("word/activeX/") {
            // An empty file is not XML, and Word would call the whole document damaged.
            let xml = name.starts_with("word/activeX/") && name.ends_with(".xml");
            pkg.set(&name, if xml { EMPTY_CONTROL.into() } else { Vec::new() });
            report.embedded += 1;
        } else if name.starts_with("word/ink/") && name.ends_with(".xml") {
            // A handwritten ink signature.
            pkg.set(&name, b"<inkml:ink xmlns:inkml=\"http://www.w3.org/2003/InkML\"/>".to_vec());
            report.embedded += 1;
        } else if name.starts_with("word/") && name.ends_with(".xml") {
            clean_attributes(pkg, &name, &mut names_given)?;
        }
    }
    properties(pkg);
    strip_comments(pkg)?;
    unwrap(pkg)?;
    lift(pkg)?;
    Ok(report)
}

/// Scripts of AIs read only paragraphs of the body and runs of a paragraph, and do not see what is inside a content
/// control, a smart tag, a link or a tracked insertion. The text comes out of these wrappers; the finished document
/// has them again, because it is made from the original.
fn unwrap(pkg: &mut Package) -> Result<(), DocxError> {
    const WRAPPERS: [&str; 7] = ["sdt", "sdtContent", "smartTag", "customXml", "hyperlink", "ins", "moveTo"];
    const SETTINGS: [&str; 4] = ["sdtPr", "sdtEndPr", "smartTagPr", "customXmlPr"];
    for part in pkg.text_parts() {
        let src = pkg.part_str(&part)?;
        let words = prefixes(src, &W_NS).map_err(|e| DocxError::BadXml { part: part.clone(), offset: e.offset })?;
        let mut edits = Vec::new();
        let mut block: Option<(usize, &str)> = None;
        for t in tokens(src, &part)? {
            let (prefix, name) = t.name.split_once(':').unwrap_or(("", t.name));
            if let Some((start, open)) = block {
                if t.kind == TokenKind::Close && name == open {
                    edits.push((start..t.range.end, String::new()));
                    block = None;
                }
            } else if !words.iter().any(|w| w == prefix) || matches!(t.kind, TokenKind::Text | TokenKind::Other) {
                continue;
            } else if SETTINGS.contains(&name) && t.kind == TokenKind::Open {
                block = Some((t.range.start, name));
            } else if WRAPPERS.contains(&name) || SETTINGS.contains(&name) {
                edits.push((t.range, String::new()));
            }
        }
        if !edits.is_empty() {
            let new = xml::splice(src, edits);
            pkg.set(&part, new.into_bytes());
        }
    }
    Ok(())
}

/// The same picture as SVG beside the ordinary one: it is text that anyone can read, and may hold any words.
fn drop_vectors(pkg: &mut Package) -> Result<(), DocxError> {
    let parts: Vec<String> = pkg.entries.iter().map(|e| e.name.clone()).filter(|n| n.ends_with(".xml")).collect();
    let mut gone: BTreeSet<String> = BTreeSet::new();
    let mut kept: BTreeSet<String> = BTreeSet::new();
    let mut found = false;
    for part in parts.into_iter().filter(|p| p.starts_with("word/")) {
        // Embedded and unknown data may be no text at all.
        let Ok(src) = pkg.part_str(&part) else { continue };
        let mut edits = Vec::new();
        let mut ids = BTreeSet::new();
        if src.contains("svgBlip") {
            let mut extension = None;
            let mut inside = false;
            for t in tokens(src, &part)? {
                let name = local(t.name);
                match t.kind {
                    TokenKind::Open if name == "ext" => extension = Some(t.range.start),
                    TokenKind::Close if name == "ext" => {
                        if let Some(start) = extension.take().filter(|_| inside) {
                            edits.push((start..t.range.end, String::new()));
                        }
                        inside = false;
                    }
                    TokenKind::Open | TokenKind::Empty if name == "svgBlip" => {
                        ids.extend(xml::attributes(src, t.range.clone()).into_iter().map(|(_, r)| src[r].to_string()));
                        inside = extension.is_some();
                        if !inside {
                            edits.push((t.range, String::new()));
                        }
                    }
                    TokenKind::Close if name == "svgBlip" && !inside => edits.push((t.range, String::new())),
                    _ => {}
                }
            }
        }
        let new = xml::splice(src, edits);
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", &part));
        let rels = format!("{folder}/_rels/{file}.rels");
        if let Some(links) = pkg.get(&rels).and_then(|d| std::str::from_utf8(d).ok()) {
            for t in tokens(links, &rels)?.into_iter().filter(|t| local(t.name) == "Relationship") {
                let attrs = xml::attributes(links, t.range);
                let value = |key: &str| attrs.iter().find(|(k, _)| *k == key).map(|(_, r)| &links[r.clone()]);
                let (Some(id), Some(target)) = (value("Id"), value("Target")) else { continue };
                let vector = ids.contains(id) && !new.contains(&format!("\"{id}\""));
                let list = if vector { &mut gone } else { &mut kept };
                list.insert(resolve(&rels_base(&rels), &xml::unescape(target)));
            }
        }
        if !ids.is_empty() || new.len() != src.len() {
            found = true;
            pkg.set(&part, new.into_bytes());
        }
    }
    if found { drop_parts(pkg, |n| is_media(n) && gone.contains(n) && !kept.contains(n)) } else { Ok(()) }
}

// ------------------------------------------------------------ text boxes

/// A text box in a part of the document.
struct TextBox {
    /// The part and the place of its paragraphs there.
    part: String,
    inner: Range<usize>,
    /// The paragraph of the page that holds it.
    anchor: Range<usize>,
    /// A drawing may be written twice, for new and for old versions of Word: the number of the pair and which of the
    /// two this is.
    version: Option<(usize, usize)>,
}

/// Text boxes of a document and the paragraphs in them.
pub(crate) struct Boxes {
    list: Vec<TextBox>,
    /// The box of every paragraph.
    home: Vec<Option<usize>>,
}

impl Boxes {
    pub fn read(pkg: &Package, paragraphs: &[(Paragraph, Place)]) -> Result<Self, DocxError> {
        let mut list = Vec::new();
        for part in pkg.text_parts() {
            let src = pkg.part_str(&part)?;
            if src.contains("txbxContent") {
                find_boxes(src, &part, &mut list)?;
            }
        }
        let home = |(p, place): &(Paragraph, Place)| {
            let holds =
                |b: &TextBox| b.part == p.part && b.inner.start <= place.whole.start && place.whole.end <= b.inner.end;
            // A box inside a box is the shorter one.
            let around = list.iter().enumerate().filter(|(_, b)| !place.whole.is_empty() && holds(b));
            around.min_by_key(|(_, b)| b.inner.len()).map(|(i, _)| i)
        };
        let home = if list.is_empty() { vec![None; paragraphs.len()] } else { paragraphs.iter().map(home).collect() };
        Ok(Self { list, home })
    }

    /// The box in which this paragraph stands.
    pub fn home(&self, paragraph: usize) -> Option<usize> {
        self.home[paragraph]
    }

    /// The paragraph of the page that holds the box of this paragraph.
    pub fn anchor(&self, paragraph: usize) -> Option<&Range<usize>> {
        self.home[paragraph].map(|b| &self.list[b].anchor)
    }

    /// Paragraphs of the second version of a drawing, each with its pair in the first one.
    pub fn copies(&self, same: impl Fn(usize, usize) -> bool) -> BTreeMap<usize, usize> {
        let mut versions: BTreeMap<(&str, usize), BTreeMap<usize, Vec<usize>>> = BTreeMap::new();
        for (i, home) in self.home.iter().enumerate() {
            let Some(b) = home.map(|b| &self.list[b]) else { continue };
            if let Some((pair, version)) = b.version {
                versions.entry((&b.part, pair)).or_default().entry(version).or_default().push(i);
            }
        }
        let mut out = BTreeMap::new();
        for mut lists in versions.into_values() {
            let Some((_, first)) = lists.pop_first() else { continue };
            for other in lists.into_values() {
                if other.len() == first.len() && other.iter().zip(&first).all(|(c, k)| same(*c, *k)) {
                    out.extend(other.into_iter().zip(first.iter().copied()));
                }
            }
        }
        out
    }
}

fn find_boxes(src: &str, part: &str, list: &mut Vec<TextBox>) -> Result<(), DocxError> {
    let words = prefixes(src, &W_NS).map_err(|e| DocxError::BadXml { part: part.to_string(), offset: e.offset })?;
    let from = list.len();
    let mut paragraphs = 0usize;
    let mut start = 0;
    let mut waiting = from;
    let mut open: Vec<usize> = Vec::new();
    // Drawings in two versions around this place: the number and how many versions have begun.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut count = 0;
    for t in tokens(src, part)? {
        let (prefix, name) = t.name.split_once(':').unwrap_or(("", t.name));
        let word = words.iter().any(|w| w == prefix);
        match (t.kind, name) {
            (TokenKind::Open, "p") if word => {
                if paragraphs == 0 {
                    start = t.range.start;
                }
                paragraphs += 1;
            }
            (TokenKind::Close, "p") if word => {
                paragraphs = paragraphs.saturating_sub(1);
                if paragraphs == 0 {
                    list[waiting..].iter_mut().for_each(|b| b.anchor = start..t.range.end);
                    waiting = list.len();
                }
            }
            (TokenKind::Open, "txbxContent") if word => {
                open.push(list.len());
                let version = pairs.first().copied();
                list.push(TextBox { part: part.to_string(), inner: t.range.end..t.range.end, anchor: 0..0, version });
            }
            (TokenKind::Close, "txbxContent") if word => {
                if let Some(b) = open.pop() {
                    list[b].inner.end = t.range.start;
                }
            }
            (TokenKind::Open, "AlternateContent") => {
                pairs.push((count, 0));
                count += 1;
            }
            (TokenKind::Close, "AlternateContent") => {
                pairs.pop();
            }
            (TokenKind::Open, "Choice" | "Fallback") => pairs.last_mut().into_iter().for_each(|p| p.1 += 1),
            _ => {}
        }
    }
    Ok(())
}

/// Scripts of AIs do not see text boxes either. Their paragraphs go to the page, right after the paragraph that holds
/// the box, so all paragraphs keep their numbers. The finished document has the boxes again.
fn lift(pkg: &mut Package) -> Result<(), DocxError> {
    let placed = pkg.placed_paragraphs()?;
    let boxes = Boxes::read(pkg, &placed)?;
    if boxes.list.is_empty() {
        return Ok(());
    }
    let copies = boxes.copies(|c, k| placed[c].0.text == placed[k].0.text);
    for part in pkg.text_parts() {
        if !boxes.list.iter().any(|b| b.part == part) {
            continue;
        }
        let numbers: BTreeMap<usize, usize> = placed
            .iter()
            .enumerate()
            .filter(|(_, (p, place))| p.part == part && !place.whole.is_empty())
            .map(|(i, (_, place))| (place.whole.start, i))
            .collect();
        let texts = |list: &[(Paragraph, Place)]| -> Vec<String> {
            list.iter().filter(|(p, _)| p.part == part).map(|(p, _)| p.text.clone()).collect()
        };
        let first = placed.iter().position(|(p, _)| p.part == part).unwrap_or(0);
        // The numbers of paragraphs are how the data finds its way back. If they would change, the copies stay, and
        // if that does not help, the boxes stay too.
        for copies in [&copies, &BTreeMap::new()] {
            let Some(new) = lifted(pkg.part_str(&part)?, &part, &numbers, copies)? else { break };
            let mut next = pkg.clone();
            next.set(&part, new.into_bytes());
            let mut expected = texts(&placed);
            copies.keys().filter(|c| placed[**c].0.part == part).for_each(|c| expected[c - first].clear());
            if next.placed_paragraphs().is_ok_and(|now| texts(&now) == expected) {
                *pkg = next;
                break;
            }
        }
    }
    Ok(())
}

/// Marks a paragraph of a text box with its number. Word and scripts keep such marks, so a caption is known even
/// after it was moved.
const MARK: &str = "_Box";

/// Numbers of the original paragraphs whose marks stand in each of these paragraphs.
pub(crate) fn box_marks(pkg: &Package, paragraphs: &[(Paragraph, Place)]) -> Result<Vec<Vec<usize>>, DocxError> {
    let mut out = vec![Vec::new(); paragraphs.len()];
    for part in pkg.text_parts() {
        let src = pkg.part_str(&part)?;
        if !src.contains(MARK) {
            continue;
        }
        for t in tokens(src, &part)?.into_iter().filter(|t| local(t.name) == "bookmarkStart") {
            let name = crate::docx::attribute(src, &t.range, "name");
            let Some(n) = name.and_then(|n| n.strip_prefix(MARK)).and_then(|n| n.parse().ok()) else { continue };
            let holds = |(p, place): &(Paragraph, Place)| p.part == part && place.whole.contains(&t.range.start);
            // The innermost one: a paragraph of a box comes after the one that holds the box.
            if let Some(i) = paragraphs.iter().rposition(holds) {
                out[i].push(n);
            }
        }
    }
    Ok(out)
}

/// An open tag that matters while the boxes are taken out.
struct Level<'a> {
    name: &'a str,
    /// Where it begins in the old text.
    from: usize,
    /// Where the tag and its content begin in the new text.
    start: usize,
    content: usize,
    /// A box was taken out of it.
    emptied: bool,
    /// It holds something besides boxes: a picture, a chart.
    kept: bool,
    /// For a paragraph: what follows it. For a drawing in two versions: where the second one begins.
    after: String,
    second: Option<usize>,
    versions: usize,
    /// For a paragraph and a box: whether it is an ordinary one and may be taken apart.
    whole: bool,
}

/// The part with the paragraphs of its boxes on the page; `None` if that cannot be done safely.
fn lifted(
    src: &str,
    part: &str,
    numbers: &BTreeMap<usize, usize>,
    copies: &BTreeMap<usize, usize>,
) -> Result<Option<String>, DocxError> {
    const LEVELS: [&str; 9] =
        ["p", "txbxContent", "txbx", "textbox", "drawing", "pict", "AlternateContent", "Choice", "Fallback"];
    const KEPT: [&str; 7] = ["blip", "imagedata", "OLEObject", "control", "chart", "relIds", "contentPart"];
    // Positions and sizes of drawings are written as text.
    const SIZES: [&str; 7] =
        ["posOffset", "align", "pctWidth", "pctHeight", "pctPosHOffset", "pctPosVOffset", "relyOnVML"];
    let words = prefixes(src, &W_NS).map_err(|e| DocxError::BadXml { part: part.to_string(), offset: e.offset })?;
    let all = tokens(src, part)?;
    let ids = all.iter().filter(|t| local(t.name) == "bookmarkStart");
    let mut next_id = ids
        .filter_map(|t| crate::docx::attribute(src, &t.range, "id").and_then(|v| v.parse::<usize>().ok()))
        .max()
        .map_or(0, |n| n + 1);
    // The text being written: the page and, over it, the open boxes.
    let mut out: Vec<String> = vec![String::new()];
    let mut levels: Vec<Level> = Vec::new();
    // Declarations of namespaces between the paragraph and its box: the text may need them outside too.
    let mut names: Vec<Vec<(String, String)>> = Vec::new();
    let mut needed: BTreeMap<String, String> = BTreeMap::new();
    let mut deleted = 0usize;
    let mut settings = 0usize;
    let mut mark: Option<String> = None;
    let mut parent = "";
    let mut root: Option<(usize, Vec<(String, String)>)> = None;
    for t in &all {
        let raw = &src[t.range.clone()];
        let (prefix, name) = t.name.split_once(':').unwrap_or(("", t.name));
        let word = words.iter().any(|w| w == prefix);
        let place = levels.iter().rposition(|l| l.name == "p").map_or(0, |i| i + 1);
        if matches!(t.kind, TokenKind::Open | TokenKind::Empty) && !(t.kind == TokenKind::Empty && root.is_some()) {
            let declared = |(k, r): (&str, Range<usize>)| {
                let name = k.strip_prefix("xmlns")?;
                Some((name.trim_start_matches(':').to_string(), src[r].to_string()))
            };
            let list: Vec<_> = xml::attributes(src, t.range.clone()).into_iter().filter_map(declared).collect();
            if root.is_none() {
                root = Some((t.range.end - 1 - usize::from(raw.ends_with("/>")), list.clone()));
            }
            if t.kind == TokenKind::Open {
                names.push(list);
            }
        }
        if t.kind == TokenKind::Close {
            names.pop();
        }
        // The mark stands after the settings of its paragraph.
        if word && name == "pPr" {
            settings = match t.kind {
                TokenKind::Open => settings + 1,
                TokenKind::Close => settings.saturating_sub(1),
                _ => settings,
            };
        } else if settings == 0
            && let Some(text) = mark.take()
        {
            out.last_mut().expect("the page is always there").push_str(&text);
        }
        if word && matches!(name, "del" | "moveFrom") {
            deleted = match t.kind {
                TokenKind::Open => deleted + 1,
                TokenKind::Close => deleted.saturating_sub(1),
                _ => deleted,
            };
        }
        let other = t.kind == TokenKind::Text && !raw.trim().is_empty() && !SIZES.contains(&parent);
        if other || KEPT.contains(&name) && t.kind != TokenKind::Close {
            levels[place..].iter_mut().for_each(|l| l.kept = true);
        }
        parent = if t.kind == TokenKind::Open { name } else { "" };
        // The rest of a long text in a chain of boxes: the whole text stands in the first one.
        if name == "linkedTxbx" && t.kind == TokenKind::Empty {
            continue;
        }
        let page = out.last_mut().expect("the page is always there");
        let level = LEVELS.contains(&name) && (word || !matches!(name, "p" | "txbxContent"));
        match t.kind {
            TokenKind::Open if level => {
                let start = page.len();
                // A box that was deleted with tracked changes is not a part of the text.
                let whole = name == "p" || name == "txbxContent" && place > 0 && deleted == 0;
                if name == "txbxContent" && whole {
                    out.push(String::new());
                } else {
                    page.push_str(raw);
                    let number = numbers.get(&t.range.start).filter(|_| name == "p" && place > 0);
                    if let Some(n) = number.filter(|_| levels.iter().any(|l| l.name == "txbxContent" && l.whole)) {
                        let w = t.name.strip_suffix('p').unwrap_or("");
                        mark = Some(format!(
                            "<{w}bookmarkStart {w}id=\"{next_id}\" {w}name=\"{MARK}{n}\"/><{w}bookmarkEnd {w}id=\"{next_id}\"/>"
                        ));
                        next_id += 1;
                    }
                }
                if name == "Fallback" || name == "Choice" {
                    // Everything after the first version.
                    let pair = levels.last_mut().filter(|l| l.name == "AlternateContent");
                    if let Some(pair) = pair {
                        pair.versions += 1;
                        if pair.versions == 2 {
                            pair.second = Some(start);
                        }
                    }
                }
                let content = out.last().map_or(0, String::len);
                let (emptied, kept) = (false, false);
                let from = t.range.start;
                levels.push(Level {
                    name,
                    from,
                    start,
                    content,
                    emptied,
                    kept,
                    after: String::new(),
                    second: None,
                    versions: 0,
                    whole,
                });
            }
            TokenKind::Close if level => {
                let Some(l) = levels.pop() else { return Ok(None) };
                if name == "txbxContent" && l.whole {
                    let mut text = out.pop().unwrap_or_default();
                    let w = t.name.strip_suffix("txbxContent").unwrap_or("");
                    let inside = numbers.range(l.from..t.range.start);
                    let copied = inside.filter(|(_, n)| copies.contains_key(n)).count();
                    if copied > 0 {
                        // An empty line of the least height keeps the number of a copy.
                        let line = format!(
                            "<{w}p><{w}pPr><{w}spacing {w}before=\"0\" {w}after=\"0\" {w}line=\"20\" {w}lineRule=\"exact\"/></{w}pPr></{w}p>"
                        );
                        text = line.repeat(copied);
                    } else if text.trim_end().ends_with(&format!("</{w}tbl>")) {
                        // Otherwise it would grow together with the next table. A tag without content has no number.
                        text.push_str(&format!("<{w}p/>"));
                    }
                    for (p, uri) in names.iter().skip(1).flatten() {
                        let used = if p.is_empty() { true } else { text.contains(&format!("{p}:")) };
                        if used && needed.insert(p.clone(), uri.clone()).is_some_and(|old| old != *uri) {
                            return Ok(None);
                        }
                    }
                    let place = levels.iter().rposition(|l| l.name == "p").unwrap_or(0);
                    levels[place].after.push_str(&text);
                    levels[place + 1..].iter_mut().for_each(|l| l.emptied = true);
                    continue;
                }
                let empty = l.emptied && page[l.content..].trim().is_empty();
                if matches!(name, "Choice" | "Fallback") {
                    // The first version decides whether anything is left of the drawing.
                    if let Some(pair) = levels.last_mut().filter(|p| p.name == "AlternateContent" && p.second.is_none())
                    {
                        pair.whole = !empty;
                    }
                }
                page.push_str(raw);
                match name {
                    "p" => page.push_str(&l.after),
                    "txbx" | "textbox" if l.emptied => page.truncate(l.start),
                    "drawing" | "pict" if l.emptied && !l.kept => page.truncate(l.start),
                    "AlternateContent" if l.emptied && !l.whole => page.truncate(l.start),
                    "AlternateContent" if l.emptied => {
                        if let Some(second) = l.second {
                            page.truncate(second);
                            page.push_str(raw);
                        }
                    }
                    _ => {}
                }
            }
            _ => page.push_str(raw),
        }
    }
    let (Some((at, known)), Some(page)) = (root, out.pop()) else { return Ok(None) };
    let mut declared = String::new();
    for (prefix, uri) in needed {
        match known.iter().find(|(p, _)| *p == prefix) {
            Some((_, same)) if *same == uri => {}
            None if !prefix.is_empty() => declared.push_str(&format!(" xmlns:{prefix}=\"{uri}\"")),
            _ => return Ok(None),
        }
    }
    Ok(Some(xml::splice(&page, vec![(at..at, declared)])))
}

const EMPTY_CONTROL: &str = "<ax:ocx xmlns:ax=\"http://schemas.microsoft.com/office/2006/activeX\" ax:classid=\"{8BD21D10-EC42-11CE-9E0D-00AA006002F3}\" ax:persistence=\"persistPropertyBag\"/>";

/// A document with macros or a template becomes an ordinary document: the result is always saved as .docx, and Word
/// does not open a .docx with another type inside.
pub(crate) fn ordinary_document(pkg: &mut Package) -> Result<(), DocxError> {
    const OTHER: [&str; 3] = [
        "application/vnd.ms-word.document.macroEnabled.main+xml",
        "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
    ];
    let types = "[Content_Types].xml";
    let src = pkg.part_str(types)?;
    if let Some(other) = OTHER.iter().find(|t| src.contains(**t)) {
        let new =
            src.replace(other, "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml");
        pkg.set(types, new.into_bytes());
    }
    // Whatever the document calls itself.
    drop_parts(pkg, |n| n.starts_with("word/vba") || n.starts_with("word/_rels/vba"))?;
    disarm(pkg)
}

/// Word itself loads some things from outside when a document is opened: a template with its macros, linked objects
/// and frames, pictures in a shared folder (which also tells that computer who is asking). Our copy is a new file
/// without the mark "from the internet", so Word would no longer be careful with it. A template never shows on the
/// page; links that a person has to click, and ordinary linked pictures, stay.
fn disarm(pkg: &mut Package) -> Result<(), DocxError> {
    let has = |pkg: &Package, end: &str, word: &[u8]| -> Vec<String> {
        let found = |e: &&crate::docx::Entry| e.name.ends_with(end) && e.data.windows(word.len()).any(|w| w == word);
        pkg.entries.iter().filter(found).map(|e| e.name.clone()).collect()
    };
    for part in has(pkg, "settings.xml", b"attachedTemplate") {
        remove_tags(pkg, &part, "attachedTemplate", |_| true)?;
    }
    for rel in has(pkg, ".rels", b"External") {
        let is = |a: &[(&str, String)], key: &str, end: &str| a.iter().any(|(k, v)| *k == key && v.ends_with(end));
        remove_tags(pkg, &rel, "Relationship", |a| is(a, "Type", "/attachedTemplate"))?;
        let src = pkg.part_str(&rel)?;
        let mut edits = Vec::new();
        for t in tokens(src, &rel)? {
            let at = xml::attributes(src, t.range.clone());
            let a: Vec<_> = at.iter().map(|(k, r)| (*k, xml::unescape(&src[r.clone()]))).collect();
            let target = a.iter().find(|(k, _)| *k == "Target").map_or("", |(_, v)| v.as_str());
            let harmless = is(&a, "Type", "/hyperlink") || is(&a, "Type", "/image") && !shared_folder(target);
            if is(&a, "TargetMode", "External") && !harmless {
                let targets = at.into_iter().filter(|(k, _)| *k == "Target");
                edits.extend(targets.map(|(_, r)| (r, "file:///C:/removed".to_string())));
            }
        }
        if !edits.is_empty() {
            let new = xml::splice(src, edits);
            pkg.set(&rel, new.into_bytes());
        }
    }
    Ok(())
}

/// `//server/folder` in any of its spellings; a file on a disk of this computer is not one.
fn shared_folder(target: &str) -> bool {
    let target = target.trim().replace('\\', "/").to_lowercase();
    let path = target.strip_prefix("file:").unwrap_or(&target);
    let inner = path.trim_start_matches('/');
    let disk = inner.as_bytes().get(1) == Some(&b':') && inner.starts_with(|c: char| c.is_ascii_alphabetic());
    path.starts_with("//") && !disk
}

/// New names for bookmarks, styles, lists and shapes: a number says nothing about the old name, and one name always
/// gets the same number, so references stay valid.
#[derive(Default)]
pub(crate) struct Names {
    given: BTreeMap<(Named, String), String>,
    /// Identifiers of the styles made by a person: their names can hold anything.
    custom: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Named {
    /// Word does not tell upper and lower case apart in bookmarks and style names.
    Bookmark,
    Sequence,
    StyleName,
    StyleId,
    Other,
}

impl Names {
    /// Uses only the markup and the field codes, so the original gives the same numbers as the file with mocks.
    pub(crate) fn collect(pkg: &Package) -> Result<Self, DocxError> {
        let mut out = Self::default();
        let parts: Vec<&str> =
            pkg.entries.iter().map(|e| e.name.as_str()).filter(|n| allowed(n) && n.ends_with(".xml")).collect();
        let mut codes = Vec::new();
        for part in parts.into_iter().filter(|p| p.starts_with("word/") && !pkg.get(p).is_some_and(<[u8]>::is_empty)) {
            let src = pkg.part_str(part)?;
            let styles = is_kind(part, &["styles", "stylesWithEffects"]);
            let mut custom = false;
            for t in tokens(src, part)?.into_iter().filter(|t| matches!(t.kind, TokenKind::Open | TokenKind::Empty)) {
                let tag = local(t.name);
                if !matches!(tag, "bookmarkStart" | "fldSimple") && !(styles && matches!(tag, "style" | "name")) {
                    continue;
                }
                let attrs = xml::attributes(src, t.range);
                let value = |key: &str| {
                    attrs.iter().find(|(k, _)| local(k) == key).map(|(_, r)| xml::unescape(&src[r.clone()]))
                };
                match tag {
                    "bookmarkStart" => {
                        out.bookmark(&value("name").unwrap_or_default());
                    }
                    "fldSimple" => codes.extend(value("instr")),
                    "style" => {
                        custom = matches!(value("customStyle").as_deref(), Some("1" | "true" | "on"));
                        let id = value("styleId").unwrap_or_default();
                        if custom || !id.is_ascii() {
                            out.give(Named::StyleId, &id);
                            out.custom.insert(id);
                        }
                    }
                    _ => {
                        let name = value("val").unwrap_or_default();
                        if custom || !name.is_ascii() {
                            out.give(Named::StyleName, &name);
                        }
                    }
                }
            }
        }
        for p in pkg.paragraphs()? {
            codes.extend(
                p.codes().into_iter().filter(|(_, piece)| *piece == Piece::First).map(|(r, _)| p.text[r].to_string()),
            );
        }
        // A reference can point to a bookmark that is no longer there.
        for code in codes {
            let words = words(&code);
            let word = |i: usize| words.get(i).map(|r| bare(&code[r.clone()]));
            match word(0).unwrap_or_default().to_uppercase().as_str() {
                "REF" | "PAGEREF" | "NOTEREF" => {
                    word(1).filter(|w| !w.starts_with('\\')).map(|w| out.bookmark(w));
                }
                "SEQ" => {
                    word(1).filter(|w| !w.starts_with('\\')).map(|w| out.give(Named::Sequence, w));
                }
                "HYPERLINK" => {
                    let at = (0..words.len()).find(|i| code[words[*i].clone()].eq_ignore_ascii_case("\\l"));
                    at.and_then(|i| word(i + 1)).map(|w| out.bookmark(w));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn key(named: Named, name: &str) -> (Named, String) {
        let exact = matches!(named, Named::StyleId | Named::Other);
        (named, if exact { name.to_string() } else { name.to_lowercase() })
    }

    fn give(&mut self, named: Named, name: &str) -> String {
        let next = format!("n{}", self.given.len() + 1);
        self.given.entry(Self::key(named, name)).or_insert(next).clone()
    }

    fn bookmark(&mut self, name: &str) -> String {
        // Word's own names: `_Toc123`, `_Ref123`, `_GoBack`.
        let own = ["_Toc", "_Ref", "_Hlk", "_Hlt", "_GoBack"].iter().filter_map(|p| name.strip_prefix(p));
        if name.is_empty() || own.into_iter().any(|n| n.chars().all(|c| c.is_ascii_digit())) {
            return name.to_string();
        }
        self.give(Named::Bookmark, name)
    }

    fn known(&self, named: &[Named], name: &str) -> Option<&String> {
        named.iter().find_map(|n| self.given.get(&Self::key(*n, name)))
    }

    /// A field code for outside eyes.
    pub(crate) fn clean_code(&self, code: &str, piece: Piece) -> String {
        if piece == Piece::Cut {
            // Not empty: a paragraph with nothing but this code must still have its pair in the translation.
            return " \\* MERGEFORMAT ".to_string();
        }
        let first = piece == Piece::First;
        const ANY: [Named; 3] = [Named::Bookmark, Named::Sequence, Named::StyleName];
        let words = words(code);
        let Some(head) = words.first() else { return code.to_string() };
        let command = code[head.clone()].to_uppercase();
        let formula = command.starts_with('=');
        let mut edits = Vec::new();
        if first && !formula && !KEPT_FIELDS.contains(&command.as_str()) {
            let whole = head.start..words[words.len() - 1].end;
            let new = match self.known(&[Named::Bookmark], bare(&code[head.clone()])) {
                // The name of a bookmark alone is a reference to it.
                Some(new) => new.clone(),
                None if CUT_FIELDS.contains(&command.as_str()) => command,
                None => "PAGE".to_string(),
            };
            return xml::splice(code, vec![(whole, new)]);
        }
        for r in words.iter().skip(usize::from(first && !formula)) {
            let word = &code[r.clone()];
            let text = bare(word);
            let start = r.start + usize::from(word.starts_with('"'));
            let inner = start..start + text.len();
            if word.starts_with('\\') {
                continue;
            }
            if let Some(new) = self.known(&ANY, text) {
                edits.push((inner, new.clone()));
            } else if word.starts_with('"') {
                // The list of styles for a table of contents: "Name,1,Other name,2".
                let mut at = inner.start;
                let mut list = Vec::new();
                for item in text.split([',', ';']) {
                    let name = item.trim();
                    let from = at + (item.len() - item.trim_start().len());
                    list.extend(self.known(&ANY, name).map(|new| (from..from + name.len(), new.clone())));
                    at += item.len() + 1;
                }
                if list.is_empty() && !first && !text.is_empty() {
                    list.push((inner, String::new()));
                }
                edits.extend(list);
            } else if formula || !first {
                // A formula: names stand between signs.
                let name = |c: char| c.is_alphanumeric() || c == '_';
                let mut at = r.start;
                for piece in word.split_inclusive(|c| !name(c)) {
                    let token = piece.trim_end_matches(|c| !name(c));
                    let new = self.known(&[Named::Bookmark], token);
                    edits.extend(new.map(|new| (at..at + token.len(), new.clone())));
                    at += piece.len();
                }
            }
        }
        xml::splice(code, edits)
    }

    /// A field inside a single tag is not shown to the person, so only what cannot hold a text stays.
    fn clean_simple(&self, code: &str) -> String {
        let new = self.clean_code(code, Piece::First);
        let words = words(&new);
        let command = words.first().map(|r| new[r.clone()].to_uppercase()).unwrap_or_default();
        let number = ["PAGE", "NUMPAGES", "SECTIONPAGES"].contains(&command.as_str());
        let reference = ["REF", "PAGEREF", "NOTEREF", "SEQ"].contains(&command.as_str());
        match words.get(1).filter(|_| reference) {
            Some(r) => {
                let switches = words.iter().skip(2).map(|r| &new[r.clone()]);
                let safe =
                    |w: &&str| ["\\h", "\\p", "\\n", "\\r", "\\w", "\\f", "\\*", "ARABIC", "MERGEFORMAT"].contains(w);
                let rest: String = switches.filter(safe).map(|w| format!("{w} ")).collect();
                format!(" {command} {} {rest}", &new[r.clone()])
            }
            None if number => format!(" {command} "),
            None => " PAGE ".to_string(),
        }
    }
}

/// Codes that stay: they hold no text, or the person sees their text and can hide it.
const KEPT_FIELDS: [&str; 27] = [
    "PAGE",
    "NUMPAGES",
    "SECTIONPAGES",
    "SECTION",
    "DATE",
    "TIME",
    "CREATEDATE",
    "SAVEDATE",
    "PRINTDATE",
    "EDITTIME",
    "NUMWORDS",
    "NUMCHARS",
    "REF",
    "PAGEREF",
    "NOTEREF",
    "TOC",
    "SEQ",
    "HYPERLINK",
    "STYLEREF",
    "INDEX",
    "FORMTEXT",
    "FORMCHECKBOX",
    "FORMDROPDOWN",
    "SYMBOL",
    "LISTNUM",
    "AUTONUM",
    "EQ",
];

/// Codes that name people, files and form data: only the command stays.
const CUT_FIELDS: [&str; 31] = [
    "AUTHOR",
    "LASTSAVEDBY",
    "USERNAME",
    "USERINITIALS",
    "USERADDRESS",
    "TITLE",
    "SUBJECT",
    "KEYWORDS",
    "COMMENTS",
    "TEMPLATE",
    "FILENAME",
    "INFO",
    "DOCPROPERTY",
    "DOCVARIABLE",
    "INCLUDEPICTURE",
    "INCLUDETEXT",
    "LINK",
    "EMBED",
    "MERGEFIELD",
    "ADDRESSBLOCK",
    "GREETINGLINE",
    "ASK",
    "FILLIN",
    "SET",
    "IF",
    "QUOTE",
    "ADDIN",
    "MACROBUTTON",
    "TC",
    "XE",
    "TA",
];

/// Whether the rest of a field with this code may stay after a field inside it or in the next paragraph.
pub(crate) fn keeps_text(code: &str) -> bool {
    let command = words(code).first().map(|r| code[r.clone()].to_uppercase()).unwrap_or_default();
    command.starts_with('=') || KEPT_FIELDS.contains(&command.as_str())
}

/// Words of a field code as Word reads them: a quote starts a new word even without a space before it.
fn words(code: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut quoted = false;
    for (i, c) in code.char_indices() {
        if quoted {
            if c == '"' {
                out.extend(start.take().map(|s| s..i + 1));
                quoted = false;
            }
        } else if c == '"' || c.is_whitespace() || c == '\\' {
            out.extend(start.take().map(|s| s..i));
            if !c.is_whitespace() {
                start = Some(i);
                quoted = c == '"';
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    out.extend(start.map(|s| s..code.len()));
    out
}

fn bare(word: &str) -> &str {
    let word = word.strip_prefix('"').unwrap_or(word);
    word.strip_suffix('"').unwrap_or(word)
}

fn clean_codes(pkg: &mut Package, names: &Names) -> Result<(), DocxError> {
    let ps = pkg.paragraphs()?;
    let edit = |(paragraph, p): (usize, &Paragraph)| {
        let new = |(r, piece): (Range<usize>, Piece)| {
            let code = &p.text[r.clone()];
            let clean = names.clean_code(code, piece);
            (clean != code).then_some((r, clean))
        };
        ParagraphEdit { paragraph, replacements: p.codes().into_iter().filter_map(new).collect() }
    };
    let edits: Vec<_> = ps.iter().enumerate().map(edit).filter(|e| !e.replacements.is_empty()).collect();
    pkg.replace_exactly(&ps, &edits)
}

/// `word/styles.xml` and also `word/styles2.xml`.
pub(crate) fn is_kind(part: &str, kinds: &[&str]) -> bool {
    let name = part.strip_prefix("word/").and_then(|n| n.strip_suffix(".xml"));
    name.is_some_and(|n| kinds.contains(&n.trim_end_matches(|c: char| c.is_ascii_digit())))
}

/// What may stay in the file. An unknown part is removed: we cannot check it.
fn allowed(name: &str) -> bool {
    const EXACT: [&str; 5] =
        ["[Content_Types].xml", "_rels/.rels", "docProps/core.xml", "docProps/app.xml", "word/document.xml"];
    const FILES: [&str; 13] = [
        "document",
        "styles",
        "stylesWithEffects",
        "settings",
        "webSettings",
        "fontTable",
        "numbering",
        "footnotes",
        "endnotes",
        "header",
        "footer",
        "comments",
        "commentsExtended",
    ];
    if EXACT.contains(&name) {
        return true;
    }
    // Some programs keep pictures outside the `word` folder.
    if name.strip_prefix("media/").is_some_and(|f| !f.contains('/')) {
        return true;
    }
    let Some(rest) = name.strip_prefix("word/") else { return false };
    match rest.split_once('/') {
        Some((folder, file)) => {
            let ends = |list: &[&str]| list.iter().any(|e| file.ends_with(e));
            !file.trim_start_matches("_rels/").contains('/')
                && match folder {
                    "_rels" => ends(&[".rels"]),
                    "theme" | "charts" | "diagrams" | "ink" => ends(&[".xml", ".xml.rels"]),
                    "fonts" => ends(&[".odttf", ".ttf"]),
                    // Their content is erased completely, so the file type does not matter.
                    "media" | "embeddings" | "activeX" => true,
                    _ => false,
                }
        }
        None => is_kind(name, &FILES),
    }
}

/// Macros, form data, the list of people, the thumbnail, embedded documents.
fn drop_parts(pkg: &mut Package, dropped: impl Fn(&str) -> bool) -> Result<(), DocxError> {
    let gone: Vec<String> = pkg.entries.iter().map(|e| e.name.clone()).filter(|n| dropped(n)).collect();
    if gone.is_empty() {
        return Ok(());
    }
    pkg.entries.retain(|e| !dropped(&e.name));
    let rels: Vec<String> = pkg.entries.iter().map(|e| e.name.clone()).filter(|n| n.ends_with(".rels")).collect();
    for rel in rels {
        let base = rels_base(&rel);
        remove_tags(pkg, &rel, "Relationship", |a| {
            a.iter().any(|(k, v)| *k == "Target" && gone.contains(&resolve(&base, v)))
                && !a.iter().any(|(k, v)| *k == "TargetMode" && v == "External")
        })?;
    }
    remove_tags(pkg, "[Content_Types].xml", "Override", |a| {
        a.iter().any(|(k, v)| *k == "PartName" && gone.iter().any(|g| v.trim_start_matches('/') == g))
    })
}

/// The folder that paths in a relationships file are relative to: `word/_rels/document.xml.rels` → `word`.
fn rels_base(rels: &str) -> String {
    rels.split_once("_rels/").map_or("", |(b, _)| b.trim_end_matches('/')).to_string()
}

fn resolve(base: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut path: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for s in target.split('/') {
        match s {
            ".." => {
                path.pop();
            }
            "." | "" => {}
            s => path.push(s),
        }
    }
    path.join("/")
}

fn remove_tags(
    pkg: &mut Package,
    part: &str,
    tag: &str,
    when: impl Fn(&[(&str, String)]) -> bool,
) -> Result<(), DocxError> {
    let src = pkg.part_str(part)?;
    let mut edits = Vec::new();
    let mut open = None;
    for t in tokens(src, part)? {
        if t.kind == TokenKind::Close
            && let Some(start) = open.take()
        {
            edits.push((start..t.range.end, String::new()));
        } else if matches!(t.kind, TokenKind::Empty | TokenKind::Open) && local(t.name) == tag {
            let attrs: Vec<_> =
                xml::attributes(src, t.range.clone()).into_iter().map(|(k, r)| (k, xml::unescape(&src[r]))).collect();
            if when(&attrs) && t.kind == TokenKind::Open {
                open = Some(t.range.start);
            } else if when(&attrs) {
                edits.push((t.range, String::new()));
            }
        }
    }
    let new = xml::splice(src, edits);
    pkg.set(part, new.into_bytes());
    Ok(())
}

fn tokens<'a>(src: &'a str, part: &str) -> Result<Vec<xml::Token<'a>>, DocxError> {
    Scanner::new(src)
        .collect::<Result<_, _>>()
        .map_err(|e| DocxError::BadXml { part: part.to_string(), offset: e.offset })
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn is_media(name: &str) -> bool {
    name.starts_with("word/media/") || name.starts_with("media/")
}

/// Any picture → a grey dot. Its size on the page is set in the document and does not change.
fn replace_media(pkg: &mut Package, report: &mut Report) -> Result<(), DocxError> {
    let mut renamed = Vec::new();
    for e in pkg.entries.iter_mut().filter(|e| is_media(&e.name)) {
        report.images += 1;
        e.data = GRAY_PNG.to_vec();
        // A number instead of the name: file names can contain surnames too.
        let new = format!("word/media/image{}.png", report.images);
        renamed.push((std::mem::replace(&mut e.name, new.clone()), new));
    }
    if renamed.is_empty() {
        return Ok(());
    }
    let rels: Vec<String> = pkg.entries.iter().map(|e| e.name.clone()).filter(|n| n.ends_with(".rels")).collect();
    for rel in rels {
        let base = rels_base(&rel);
        let src = pkg.part_str(&rel)?;
        let mut edits = Vec::new();
        for t in tokens(src, &rel)? {
            for (k, r) in xml::attributes(src, t.range.clone()) {
                if local(t.name) == "Relationship" && k == "Target" {
                    let full = resolve(&base, &xml::unescape(&src[r.clone()]));
                    if let Some((_, new)) = renamed.iter().find(|(old, _)| *old == full) {
                        edits.push((r, format!("/{new}")));
                    }
                }
            }
        }
        let new = xml::splice(src, edits);
        pkg.set(&rel, new.into_bytes());
    }
    let part = "[Content_Types].xml";
    remove_tags(pkg, part, "Override", |a| {
        a.iter().any(|(k, v)| *k == "PartName" && is_media(v.trim_start_matches('/')))
    })?;
    let src = pkg.part_str(part)?;
    if !src.to_lowercase().contains("extension=\"png\"") {
        let toks = tokens(src, part)?;
        if let Some(t) = toks.iter().find(|t| t.kind == TokenKind::Open && local(t.name) == "Types") {
            let prefix = t.name.strip_suffix("Types").unwrap_or("");
            let tag = format!("<{prefix}Default Extension=\"png\" ContentType=\"image/png\"/>");
            let new = xml::splice(src, vec![(t.range.end..t.range.end, tag)]);
            pkg.set(part, new.into_bytes());
        }
    }
    Ok(())
}

/// Pictures that the person has deleted go out of the file as well: what is not seen any more must not be found in it.
/// `before` is the document without the changes; what was unused there already is not touched.
pub(crate) fn drop_deleted(pkg: &mut Package, before: &Package) -> Result<(), DocxError> {
    let used = |p: &Package, part: &str, id: &str| {
        p.part_str(part).is_ok_and(|s| s.contains(&format!("\"{id}\"")) || s.contains(&format!("'{id}'")))
    };
    let mut gone = BTreeSet::new();
    let rels: Vec<String> = pkg.entries.iter().map(|e| e.name.clone()).filter(|n| n.ends_with(".rels")).collect();
    for rel in &rels {
        let Some((folder, file)) = rel.split_once("_rels/") else { continue };
        let part = format!("{folder}{}", file.trim_end_matches(".rels"));
        if pkg.get(&part) == before.get(&part) {
            continue;
        }
        let (now, new) = (&*pkg, std::cell::RefCell::new(Vec::new()));
        let mut copy = Package { entries: vec![], apart: false };
        copy.add(rel, now.get(rel).unwrap_or_default().to_vec());
        remove_tags(&mut copy, rel, "Relationship", |a| {
            let value = |k: &str| a.iter().find(|(name, _)| *name == k).map_or("", |(_, v)| v.as_str());
            let id = value("Id");
            let lost = value("Type").ends_with("/image") && used(before, &part, id) && !used(now, &part, id);
            if lost {
                new.borrow_mut().push(resolve(folder, value("Target")));
            }
            lost
        })?;
        gone.extend(new.into_inner());
        let data = copy.get(rel).unwrap_or_default().to_vec();
        pkg.set(rel, data);
    }
    // The same picture may stand somewhere else.
    for rel in &rels {
        let folder = rel.split_once("_rels/").map_or("", |(f, _)| f);
        let src = pkg.part_str(rel)?;
        for t in tokens(src, rel)? {
            for (_, r) in xml::attributes(src, t.range.clone()).into_iter().filter(|(k, _)| *k == "Target") {
                gone.remove(&resolve(folder, &src[r]));
            }
        }
    }
    pkg.entries.retain(|e| !gone.contains(&e.name));
    remove_tags(pkg, "[Content_Types].xml", "Override", |a| {
        a.iter().any(|(k, v)| *k == "PartName" && gone.contains(v.trim_start_matches('/')))
    })
}

/// The way back for a file that was rebuilt by the translator: its grey dots become the pictures of the original.
pub(crate) fn pictures_back(sent: &mut Package, original: &Package) {
    // The file sent has no vector copies of pictures, and they were not counted. Files made before 0.5.0 have them.
    let mut counted = original.clone();
    let before = sent.entries.iter().any(|e| e.data.windows(7).any(|w| w == b"svgBlip"));
    if !before && drop_vectors(&mut counted).is_err() {
        return;
    }
    let pictures: Vec<&Vec<u8>> = counted.entries.iter().filter(|e| is_media(&e.name)).map(|e| &e.data).collect();
    let mut grey: Vec<&mut crate::docx::Entry> =
        sent.entries.iter_mut().filter(|e| e.name.contains("media/") && e.data == GRAY_PNG).collect();
    let number = |name: &str| name.chars().filter(char::is_ascii_digit).collect::<String>().parse::<usize>().ok();
    let named = grey.iter().all(|e| number(&e.name).is_some_and(|n| (1..=pictures.len()).contains(&n)));
    grey.sort_by_key(|e| number(&e.name));
    let count = grey.len();
    for (i, e) in grey.into_iter().enumerate() {
        let n = if named { number(&e.name).unwrap_or(1) - 1 } else { i };
        // Without names only the same number of pictures tells which is which.
        if let Some(picture) = pictures.get(n).filter(|_| named || count == pictures.len()) {
            e.data = (*picture).clone();
        }
    }
}

fn clean_links(pkg: &mut Package, rel: &str, report: &mut Report) -> Result<(), DocxError> {
    let src = pkg.part_str(rel)?;
    let mut edits = Vec::new();
    for t in tokens(src, rel)? {
        let attrs = xml::attributes(src, t.range.clone());
        if !attrs.iter().any(|(k, r)| *k == "TargetMode" && &src[r.clone()] == "External") {
            continue;
        }
        for (_, r) in attrs.into_iter().filter(|(k, _)| *k == "Target") {
            edits.push((r, "https://example.org/".to_string()));
            report.links += 1;
        }
    }
    let new = xml::splice(src, edits);
    pkg.set(rel, new.into_bytes());
    Ok(())
}

/// Blocks removed completely: form data bindings, mail merge, variables, embedded document, template, drawings over
/// a chart (their part is removed too).
const BLOCKS: [&str; 13] = [
    "dataBinding",
    "mailMerge",
    "docVars",
    "altChunk",
    "printerSettings",
    "attachedTemplate",
    "attachedSchema",
    "schemaLibrary",
    "captions",
    "userShapes",
    // Marks by which two files of one person can be matched.
    "rsids",
    "rsid",
    "docId",
];

const R_NS: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];

const SHAPES: [&str; 12] = [
    "shape",
    "shapetype",
    "rect",
    "roundrect",
    "oval",
    "line",
    "polyline",
    "group",
    "arc",
    "curve",
    "image",
    "diagram",
];

/// Tags that refer to a style by its identifier.
const STYLE_LINKS: [&str; 10] = [
    "pStyle",
    "rStyle",
    "tblStyle",
    "basedOn",
    "next",
    "link",
    "styleLink",
    "numStyleLink",
    "defaultTableStyle",
    "clickAndTypeStyle",
];

fn clean_attributes(pkg: &mut Package, part: &str, names: &mut Names) -> Result<(), DocxError> {
    let is_text = pkg.text_parts().iter().any(|p| p == part);
    let src = pkg.part_str(part)?;
    let mut edits = Vec::new();
    let mut block: Option<(usize, String)> = None;
    let relations = prefixes(src, &R_NS).map_err(|e| DocxError::BadXml { part: part.to_string(), offset: e.offset })?;
    let mut items = 0;
    let mut custom_style = false;
    let mut chart_text: Option<&str> = None;
    for t in tokens(src, part)? {
        let name = local(t.name);
        if let Some((start, open)) = &block {
            if t.kind == TokenKind::Close && name == open {
                edits.push((*start..t.range.end, String::new()));
                block = None;
            }
            continue;
        }
        if BLOCKS.contains(&name) {
            match t.kind {
                TokenKind::Open => block = Some((t.range.start, name.to_string())),
                _ => edits.push((t.range, String::new())),
            }
            continue;
        }
        // A sheet reference and number format in a chart: sheet names may contain people's names.
        if t.kind == TokenKind::Text {
            match chart_text {
                _ if src[t.range.clone()].trim().is_empty() => {}
                Some("f") => edits.push((t.range, "Sheet1!$A$1".to_string())),
                Some("formatCode") => edits.push((t.range, "General".to_string())),
                // Citations and form data in base64: a search for names would not see them.
                Some(_) => edits.push((t.range, "AAAA".to_string())),
                None => {}
            }
            continue;
        }
        chart_text = match (t.kind, name) {
            // A comment in the middle of the text must not break the erasing.
            (TokenKind::Other, _) => chart_text,
            (TokenKind::Open, "f") => Some("f"),
            (TokenKind::Open, "formatCode") => Some("formatCode"),
            (TokenKind::Open, "fldData" | "binData") => Some("data"),
            _ => None,
        };
        if !matches!(t.kind, TokenKind::Open | TokenKind::Empty) {
            continue;
        }
        let attributes = xml::attributes(src, t.range.clone());
        if name == "style" {
            let id = attributes.iter().find(|(k, _)| local(k) == "styleId");
            custom_style = id.is_some_and(|(_, r)| names.custom.contains(&xml::unescape(&src[r.clone()])));
        }
        for (key, r) in attributes {
            // A whole packed copy of the shape, with its text and pictures, and a formula written as XML.
            if matches!(local(key), "gfxdata" | "equationxml") {
                let start = key.as_ptr() as usize - src.as_ptr() as usize;
                edits.push((start..r.end + 1, String::new()));
                continue;
            }
            let new = match (name, local(key)) {
                (_, "href" | "src" | "althref") => {
                    let reference =
                        key.split_once(':').is_some_and(|(p, _)| p == "r" || relations.iter().any(|r| r == p));
                    if reference {
                        continue;
                    }
                    // Word goes to the address of a linked picture by itself.
                    let picture = local(key) != "href" || matches!(name, "imagedata" | "image" | "fill" | "stroke");
                    if picture { String::new() } else { "https://example.org/".to_string() }
                }
                ("style", "styleId") => match names.custom.contains(&xml::unescape(&src[r.clone()])) {
                    true => names.give(Named::StyleId, &xml::unescape(&src[r.clone()])),
                    false => continue,
                },
                (tag, "val") if STYLE_LINKS.contains(&tag) => {
                    let id = xml::unescape(&src[r.clone()]);
                    if !names.custom.contains(&id) && id.is_ascii() {
                        continue;
                    }
                    names.give(Named::StyleId, &id)
                }
                // The identifier of a shape, and references to it.
                (tag, "id" | "ID")
                    if matches!(key, "id" | "ID")
                        && SHAPES.contains(&tag)
                        && !src[r.clone()].starts_with("_x0000_") =>
                {
                    names.give(Named::Other, &src[r.clone()])
                }
                ("OLEObject" | "control", "ShapeID" | "shapeid") if !src[r.clone()].starts_with("_x0000_") => {
                    names.give(Named::Other, &src[r.clone()])
                }
                (tag, "type") if SHAPES.contains(&tag) && src[r.clone()].starts_with('#') => {
                    match src[r.clone()].trim_start_matches('#') {
                        id if id.starts_with("_x0000_") => continue,
                        id => format!("#{}", names.give(Named::Other, id)),
                    }
                }
                // One character is a bracket, a sum sign or a list marker.
                (_, "val" | "char") if xml::unescape(&src[r.clone()]).chars().count() == 1 => continue,
                (_, "author") => "Author".to_string(),
                (_, "initials") => "A".to_string(),
                ("lvlText", "val") => xml::escape(&numbering::clean(&xml::unescape(&src[r.clone()]))),
                (_, "date" | "fullDate" | "dateUtc") if src[r.clone()].contains('T') => {
                    "2000-01-01T00:00:00Z".to_string()
                }
                ("name" | "aliases", "val")
                    if is_kind(part, &["styles", "stylesWithEffects"])
                        && (custom_style || !xml::unescape(&src[r.clone()]).is_ascii()) =>
                {
                    names.give(Named::StyleName, &xml::unescape(&src[r.clone()]))
                }
                // The name of a list, a form field.
                ("name", "val") if is_text || is_kind(part, &["numbering"]) => {
                    names.give(Named::Other, &xml::unescape(&src[r.clone()]))
                }
                ("theme" | "clrScheme" | "fontScheme" | "fmtScheme" | "themeFamily", "name") => "Office".to_string(),
                (_, "descr" | "title" | "alt" | "tooltip" | "docLocation" | "phldrT") => String::new(),
                ("docPr", "name") if crate::blocks::own_name(&src[r.clone()]) => continue,
                ("docPr" | "cNvPr" | "control", "name") => "Object".to_string(),
                (_, k) if k.starts_with("rsid") => "00000000".to_string(),
                // The person who should sign and the person who may edit.
                (
                    "signatureline",
                    "suggestedsigner" | "suggestedsigner2" | "suggestedsigneremail" | "signinginstructions",
                ) => String::new(),
                ("permStart", "ed") => "user".to_string(),
                ("attr", "val") | ("tblCaption" | "tblDescription", "val") | (_, "lastValue") => String::new(),
                ("textpath", "string") => "Text".to_string(),
                ("alias" | "tag" | "helpText" | "statusText" | "default", "val") if is_text => String::new(),
                // A field inside a single tag: the field code may contain an address or a file name.
                ("fldSimple", "instr") => xml::escape(&names.clean_simple(&xml::unescape(&src[r.clone()]))),
                ("listItem", "displayText" | "value") | ("listEntry", "val") => {
                    items += 1;
                    items.to_string()
                }
                // Bookmark names and everything else: markup never has Cyrillic, except in style names.
                ("bookmarkStart" | "moveFromRangeStart" | "moveToRangeStart", "name") | ("hyperlink", "anchor") => {
                    names.bookmark(&xml::unescape(&src[r.clone()]))
                }
                (_, k) if is_text && !xml::unescape(&src[r.clone()]).is_ascii() && !is_style(name, k) => {
                    names.give(Named::Other, &xml::unescape(&src[r.clone()]))
                }
                _ => continue,
            };
            edits.push((r, new));
        }
    }
    if block.is_some() {
        return Err(DocxError::BadXml { part: part.to_string(), offset: src.len() });
    }
    let new = xml::splice(src, edits);
    pkg.set(part, new.into_bytes());
    Ok(())
}

/// Markup comments and instructions: Word does not show them, but anyone can read them.
fn strip_comments(pkg: &mut Package) -> Result<(), DocxError> {
    let names: Vec<String> = pkg.entries.iter().filter(|e| !e.data.is_empty()).map(|e| e.name.clone()).collect();
    for part in names.into_iter().filter(|n| n.ends_with(".xml") || n.ends_with(".rels")) {
        let src = pkg.part_str(&part)?;
        let edits: Vec<_> = tokens(src, &part)?
            .into_iter()
            .filter(|t| t.kind == TokenKind::Other && !src[t.range.clone()].starts_with("<?xml "))
            .map(|t| (t.range, String::new()))
            .collect();
        if !edits.is_empty() {
            let new = xml::splice(src, edits);
            pkg.set(&part, new.into_bytes());
        }
    }
    Ok(())
}

fn is_style(tag: &str, key: &str) -> bool {
    STYLE_LINKS.contains(&tag) && key == "val"
        || matches!(key, "ascii" | "hAnsi" | "cs" | "eastAsia" | "typeface" | "font")
}

fn properties(pkg: &mut Package) {
    let core = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\"/>";
    let app = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"/>";
    pkg.set("docProps/core.xml", core.into());
    pkg.set("docProps/app.xml", app.into());
}
