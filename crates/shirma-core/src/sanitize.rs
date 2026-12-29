//! Removes what is not visible on the page: author, pictures, links, attachments.
//!
//! Nothing needs to be put back: the finished translation is built on the original's frame.

use crate::docx::{DocxError, Package, ParagraphEdit};
use crate::numbering;
use crate::xml::{self, Scanner, TokenKind};
use std::collections::BTreeSet;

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
    replace_media(pkg, &mut report)?;
    clean_codes(pkg)?;
    let custom = custom_styles(pkg)?;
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
            clean_attributes(pkg, &name, &custom)?;
        }
    }
    properties(pkg);
    strip_comments(pkg)?;
    Ok(report)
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
    let Some(other) = OTHER.iter().find(|t| src.contains(**t)) else { return Ok(()) };
    let new = src.replace(other, "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml");
    pkg.set(types, new.into_bytes());
    drop_parts(pkg, |n| n.starts_with("word/vba") || n.starts_with("word/_rels/vba"))
}

/// Styles made by a person: their names can hold anything.
fn custom_styles(pkg: &Package) -> Result<BTreeSet<String>, DocxError> {
    let mut out = BTreeSet::new();
    for part in ["word/styles.xml", "word/stylesWithEffects.xml"].into_iter().filter(|p| pkg.get(p).is_some()) {
        let src = pkg.part_str(part)?;
        for t in tokens(src, part)?.into_iter().filter(|t| t.kind == TokenKind::Open && local(t.name) == "style") {
            let attrs = xml::attributes(src, t.range);
            let value = |key: &str| attrs.iter().find(|(k, _)| local(k) == key).map(|(_, r)| &src[r.clone()]);
            if matches!(value("customStyle"), Some("1" | "true" | "on")) {
                out.extend(value("styleId").map(str::to_string));
            }
        }
    }
    Ok(out)
}

/// The names of bookmarks in the codes of fields change together with the bookmarks.
fn clean_codes(pkg: &mut Package) -> Result<(), DocxError> {
    let ps = pkg.paragraphs()?;
    let edits: Vec<ParagraphEdit> = ps
        .iter()
        .enumerate()
        .map(|(paragraph, p)| ParagraphEdit {
            paragraph,
            replacements: p
                .codes()
                .into_iter()
                .filter_map(|r| {
                    let name = bookmark(&p.text[r.clone()])?;
                    let new = ascii_name(&p.text[r.start..][name.clone()]);
                    Some((r.start + name.start..r.start + name.end, new))
                })
                .collect(),
        })
        .filter(|e| !e.replacements.is_empty())
        .collect();
    pkg.replace(&ps, &edits)
}

/// A field code as it is in the document for outside eyes.
pub(crate) fn clean_code(code: &str) -> String {
    bookmark(code).map_or_else(|| code.to_string(), |r| xml::splice(code, vec![(r.clone(), ascii_name(&code[r]))]))
}

/// The bookmark a field refers to. Names that start with "_" are made by Word itself.
fn bookmark(code: &str) -> Option<std::ops::Range<usize>> {
    let mut words = code.split_whitespace();
    let name = match words.next()?.to_uppercase().as_str() {
        "REF" | "PAGEREF" | "NOTEREF" => words.next()?,
        "HYPERLINK" => words.skip_while(|w| *w != "\\l").nth(1)?,
        _ => return None,
    };
    let start = name.as_ptr() as usize - code.as_ptr() as usize;
    let bare = name.trim_matches('"');
    let start = start + name.find(bare)?;
    (!bare.is_empty() && !bare.starts_with(['_', '\\'])).then(|| start..start + bare.len())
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
        None => {
            rest.strip_suffix(".xml").is_some_and(|f| FILES.contains(&f.trim_end_matches(|c: char| c.is_ascii_digit())))
        }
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

fn clean_attributes(pkg: &mut Package, part: &str, custom: &BTreeSet<String>) -> Result<(), DocxError> {
    let is_text = pkg.text_parts().iter().any(|p| p == part);
    let src = pkg.part_str(part)?;
    let mut edits = Vec::new();
    let mut block: Option<(usize, String)> = None;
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
            custom_style = id.is_some_and(|(_, r)| custom.contains(&src[r.clone()]));
        }
        for (key, r) in attributes {
            let new = match (name, local(key)) {
                ("style", "styleId") if custom.contains(&src[r.clone()]) || !src[r.clone()].is_ascii() => {
                    ascii_name(&src[r.clone()])
                }
                (tag, "val") if STYLE_LINKS.contains(&tag) => {
                    if !custom.contains(&src[r.clone()]) && src[r.clone()].is_ascii() {
                        continue;
                    }
                    ascii_name(&src[r.clone()])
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
                    if part.starts_with("word/styles")
                        && (custom_style || !xml::unescape(&src[r.clone()]).is_ascii()) =>
                {
                    ascii_name(&src[r.clone()])
                }
                // The name of a list, a form field.
                ("name", "val") if is_text || part == "word/numbering.xml" => ascii_name(&src[r.clone()]),
                ("theme" | "clrScheme" | "fontScheme" | "fmtScheme" | "themeFamily", "name") => "Office".to_string(),
                (_, "descr" | "title" | "alt" | "tooltip" | "docLocation" | "phldrT") => String::new(),
                ("docPr" | "cNvPr" | "control", "name") => "Object".to_string(),
                ("shape" | "rect" | "roundrect" | "oval" | "line" | "polyline" | "group" | "arc" | "curve", "href") => {
                    "https://example.org/".to_string()
                }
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
                ("fldSimple", "instr") => safe_field(&xml::unescape(&src[r.clone()])),
                ("listItem", "displayText" | "value") | ("listEntry", "val") => {
                    items += 1;
                    items.to_string()
                }
                // Bookmark names and everything else: markup never has Cyrillic, except in style names.
                ("bookmarkStart", "name") | ("hyperlink", "anchor") if !src[r.clone()].starts_with('_') => {
                    ascii_name(&src[r.clone()])
                }
                (_, k) if is_text && !xml::unescape(&src[r.clone()]).is_ascii() && !is_style(name, k) => {
                    ascii_name(&src[r.clone()])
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

/// The same name for the same source name, so links to a bookmark keep working.
fn ascii_name(raw: &str) -> String {
    let hash = raw.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("n{:08x}", hash as u32)
}

fn safe_field(code: &str) -> String {
    let word = code.split_whitespace().next().unwrap_or("").to_uppercase();
    if ["PAGE", "NUMPAGES", "SECTIONPAGES"].contains(&word.as_str()) {
        format!(" {word} ")
    } else {
        " PAGE ".to_string()
    }
}

fn properties(pkg: &mut Package) {
    let core = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\"/>";
    let app = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"/>";
    pkg.set("docProps/core.xml", core.into());
    pkg.set("docProps/app.xml", app.into());
}
