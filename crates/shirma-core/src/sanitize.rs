//! Removes what is not visible on the page: author, pictures, links, attachments.
//!
//! Nothing needs to be put back: the finished translation is built on the original's frame.

use crate::docx::{DocxError, Package};
use crate::numbering;
use crate::xml::{self, Scanner, TokenKind};

const GRAY_PNG: &[u8] = include_bytes!("../assets/gray.png");

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub images: usize,
    pub links: usize,
    pub embedded: usize,
}

pub fn sanitize(pkg: &mut Package) -> Result<Report, DocxError> {
    let mut report = Report::default();
    drop_parts(pkg)?;
    replace_media(pkg, &mut report)?;
    let names: Vec<String> = pkg.entries.iter().map(|e| e.name.clone()).collect();
    for name in names {
        if name.ends_with(".rels") {
            clean_links(pkg, &name, &mut report)?;
        } else if name.starts_with("word/embeddings/") || name.starts_with("word/activeX/") {
            pkg.set(&name, Vec::new());
            report.embedded += 1;
        } else if name.starts_with("word/ink/") && name.ends_with(".xml") {
            // A handwritten ink signature.
            pkg.set(&name, b"<inkml:ink xmlns:inkml=\"http://www.w3.org/2003/InkML\"/>".to_vec());
            report.embedded += 1;
        } else if name.starts_with("word/") && name.ends_with(".xml") {
            clean_attributes(pkg, &name)?;
        }
    }
    properties(pkg);
    strip_comments(pkg)?;
    Ok(report)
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
fn drop_parts(pkg: &mut Package) -> Result<(), DocxError> {
    let dropped = |n: &str| !allowed(n);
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
    for t in tokens(src, part)? {
        if t.kind == TokenKind::Empty && local(t.name) == tag {
            let attrs: Vec<_> =
                xml::attributes(src, t.range.clone()).into_iter().map(|(k, r)| (k, xml::unescape(&src[r]))).collect();
            if when(&attrs) {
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

/// Any picture → a grey dot. Its size on the page is set in the document and does not change.
fn replace_media(pkg: &mut Package, report: &mut Report) -> Result<(), DocxError> {
    let mut renamed = Vec::new();
    for e in pkg.entries.iter_mut().filter(|e| e.name.starts_with("word/media/")) {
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
    remove_tags(pkg, part, "Override", |a| a.iter().any(|(k, v)| *k == "PartName" && v.starts_with("/word/media/")))?;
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

/// Blocks removed completely: form data bindings, mail merge, variables, embedded document, template.
const BLOCKS: [&str; 6] = ["dataBinding", "mailMerge", "docVars", "altChunk", "printerSettings", "attachedTemplate"];

fn clean_attributes(pkg: &mut Package, part: &str) -> Result<(), DocxError> {
    let is_text = pkg.text_parts().iter().any(|p| p == part);
    let src = pkg.part_str(part)?;
    let mut edits = Vec::new();
    let mut block: Option<(usize, String)> = None;
    let mut items = 0;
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
                _ => {}
            }
            continue;
        }
        chart_text = match (t.kind, name) {
            // A comment in the middle of the text must not break the erasing.
            (TokenKind::Other, _) => chart_text,
            (TokenKind::Open, "f") => Some("f"),
            (TokenKind::Open, "formatCode") => Some("formatCode"),
            _ => None,
        };
        if !matches!(t.kind, TokenKind::Open | TokenKind::Empty) {
            continue;
        }
        for (key, r) in xml::attributes(src, t.range.clone()) {
            let new = match (name, local(key)) {
                (_, "author") => "Author".to_string(),
                (_, "initials") => "A".to_string(),
                ("lvlText", "val") => numbering::clean(&src[r.clone()]),
                (_, "date" | "fullDate" | "dateUtc") if src[r.clone()].contains('T') => {
                    "2000-01-01T00:00:00Z".to_string()
                }
                ("name" | "aliases", "val")
                    if part.ends_with("styles.xml") && !xml::unescape(&src[r.clone()]).is_ascii() =>
                {
                    ascii_name(&src[r.clone()])
                }
                ("docPr" | "cNvPr", "descr" | "title") => String::new(),
                ("docPr" | "cNvPr", "name") => "Object".to_string(),
                ("imagedata" | "shape" | "OLEObject", "title" | "alt") => String::new(),
                ("textpath", "string") => "Text".to_string(),
                ("alias" | "tag" | "helpText" | "statusText" | "default", "val") if is_text => String::new(),
                // A field inside a single tag: the field code may contain an address or a file name.
                ("fldSimple", "instr") => safe_field(&xml::unescape(&src[r.clone()])),
                ("listItem", "displayText" | "value") => {
                    items += 1;
                    items.to_string()
                }
                ("hyperlink", "tooltip") => String::new(),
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
    matches!(tag, "pStyle" | "rStyle" | "tblStyle") && key == "val"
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
