//! For tests: what Word demands of a file before it opens it. LibreOffice forgives all of this, so a mistake would be
//! seen only by the person. The orders are those of ISO 29500; Microsoft's validator gives the same answer, but needs .NET.

use crate::docx::Package;
use std::collections::{BTreeMap, BTreeSet};

/// The elements of a parent in the order Word reads them.
const ORDER: &[(&str, &str)] = &[
    (
        "w:pPr",
        "w:pStyle w:keepNext w:keepLines w:pageBreakBefore w:framePr w:widowControl w:numPr w:suppressLineNumbers \
         w:pBdr w:shd w:tabs w:suppressAutoHyphens w:kinsoku w:wordWrap w:overflowPunct w:topLinePunct w:autoSpaceDE \
         w:autoSpaceDN w:bidi w:adjustRightInd w:snapToGrid w:spacing w:ind w:contextualSpacing w:mirrorIndents \
         w:suppressOverlap w:jc w:textDirection w:textAlignment w:textboxTightWrap w:outlineLvl w:divId w:cnfStyle \
         w:rPr w:sectPr w:pPrChange",
    ),
    (
        "w:rPr",
        "w:ins w:del w:moveFrom w:moveTo w:rStyle w:rFonts w:b w:bCs w:i w:iCs w:caps w:smallCaps w:strike w:dstrike \
         w:outline w:shadow w:emboss w:imprint w:noProof w:snapToGrid w:vanish w:webHidden w:color w:spacing w:w \
         w:kern w:position w:sz w:szCs w:highlight w:u w:effect w:bdr w:shd w:fitText w:vertAlign w:rtl w:cs w:em \
         w:lang w:eastAsianLayout w:specVanish w:oMath w:rPrChange",
    ),
    (
        "w:tblPr",
        "w:tblStyle w:tblpPr w:tblOverlap w:bidiVisual w:tblStyleRowBandSize w:tblStyleColBandSize w:tblW w:jc \
         w:tblCellSpacing w:tblInd w:tblBorders w:shd w:tblLayout w:tblCellMar w:tblLook w:tblCaption \
         w:tblDescription w:tblPrChange",
    ),
    (
        "w:tcPr",
        "w:cnfStyle w:tcW w:gridSpan w:hMerge w:vMerge w:tcBorders w:shd w:noWrap w:tcMar w:textDirection \
         w:tcFitText w:vAlign w:hideMark w:headers w:cellIns w:cellDel w:cellMerge w:tcPrChange",
    ),
    ("w:tcBorders", "w:top w:start w:left w:bottom w:end w:right w:insideH w:insideV w:tl2br w:tr2bl"),
    ("w:tblCellMar", "w:top w:start w:left w:bottom w:end w:right"),
    ("w:pBdr", "w:top w:left w:bottom w:right w:between w:bar"),
    (
        "w:sectPr",
        "w:headerReference w:footerReference w:footnotePr w:endnotePr w:type w:pgSz w:pgMar w:paperSrc w:pgBorders \
         w:lnNumType w:pgNumType w:cols w:formProt w:vAlign w:noEndnote w:titlePg w:textDirection w:bidi w:rtlGutter \
         w:docGrid w:printerSettings w:sectPrChange",
    ),
    ("w:tbl", "w:tblPr w:tblGrid w:tr"),
    ("w:tr", "w:tblPrEx w:trPr w:tc"),
    (
        "wp:anchor",
        "wp:simplePos wp:positionH wp:positionV wp:extent wp:effectExtent wp:wrapNone wp:wrapSquare wp:wrapTight \
         wp:wrapThrough wp:wrapTopAndBottom wp:docPr wp:cNvGraphicFramePr a:graphic wp14:sizeRelH wp14:sizeRelV",
    ),
    ("mc:AlternateContent", "mc:Choice"),
    ("wps:wsp", "wps:cNvPr wps:cNvSpPr wps:cNvCnPr wps:spPr wps:style wps:extLst wps:txbx wps:linkedTxbx wps:bodyPr"),
    ("wps:spPr", "a:xfrm a:custGeom a:prstGeom a:noFill a:solidFill a:ln"),
    ("wps:bodyPr", "a:prstTxWarp a:noAutofit a:normAutofit a:spAutoFit"),
    ("wp:inline", "wp:extent wp:effectExtent wp:docPr wp:cNvGraphicFramePr a:graphic"),
];

#[derive(Default)]
struct Node {
    name: String,
    attributes: BTreeMap<String, String>,
    children: Vec<Node>,
}

impl Node {
    fn all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for c in &self.children {
            if c.name == name {
                out.push(c);
            }
            c.all(name, out);
        }
    }

    fn find(&self, path: &[&str]) -> Option<&Node> {
        let Some((name, rest)) = path.split_first() else { return Some(self) };
        self.children.iter().find(|c| c.name == *name)?.find(rest)
    }

    fn number(&self, name: &str) -> i64 {
        self.attributes.get(name).and_then(|v| v.parse().ok()).unwrap_or(0)
    }
}

/// The program writes simple XML: no comments, no CDATA, `"` around the values.
fn tree(xml: &str) -> Node {
    let mut open = vec![Node::default()];
    for piece in xml.split('<').skip(1) {
        let tag = piece.split('>').next().unwrap();
        if tag.starts_with('?') {
            continue;
        }
        if !tag.starts_with('/') {
            let name = tag.split([' ', '/']).next().unwrap().to_string();
            let mut parts = tag[name.len()..].split('"');
            let mut attributes = BTreeMap::new();
            while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
                let key = k.trim().trim_end_matches('=').to_string();
                assert!(attributes.insert(key, v.to_string()).is_none(), "an attribute twice: {tag}");
            }
            open.push(Node { name, attributes, children: Vec::new() });
        }
        if tag.starts_with('/') || tag.ends_with('/') {
            let done = open.pop().unwrap();
            assert!(!tag.starts_with('/') || tag[1..] == done.name, "{tag} closes {}", done.name);
            open.last_mut().unwrap().children.push(done);
        }
    }
    assert_eq!(open.len(), 1, "not everything is closed");
    open.remove(0)
}

fn order(n: &Node) {
    if let Some((_, known)) = ORDER.iter().find(|(name, _)| *name == n.name) {
        let known: Vec<&str> = known.split_whitespace().collect();
        let mut last = 0;
        for c in &n.children {
            let at = known.iter().position(|k| *k == c.name);
            let at = at.unwrap_or_else(|| panic!("{} does not belong to {}", c.name, n.name));
            // Headers and footers may alternate.
            let at = if c.name == "w:footerReference" { 0 } else { at };
            assert!(at >= last, "{} is too late in {}", c.name, n.name);
            last = at;
        }
    }
    n.children.iter().for_each(order);
}

fn table(t: &Node) {
    let grid: Vec<i64> = t.find(&["w:tblGrid"]).unwrap().children.iter().map(|c| c.number("w:w")).collect();
    assert!((1..=63).contains(&grid.len()), "{} columns", grid.len());
    assert!(grid.iter().all(|w| *w > 0), "a column without width");
    let mut above = BTreeSet::new();
    let rows: Vec<&Node> = t.children.iter().filter(|c| c.name == "w:tr").collect();
    assert!(!rows.is_empty(), "a table without rows");
    for row in rows {
        let (mut at, mut here) = (0, BTreeSet::new());
        for cell in row.children.iter().filter(|c| c.name == "w:tc") {
            let span = cell.find(&["w:tcPr", "w:gridSpan"]).map_or(1, |s| s.number("w:val"));
            if let Some(m) = cell.find(&["w:tcPr", "w:vMerge"]) {
                let starts = m.attributes.get("w:val").is_some_and(|v| v == "restart");
                assert!(starts || above.contains(&(at, span)), "a merged cell goes on from nothing");
                here.insert((at, span));
            }
            assert_eq!(cell.children.last().map(|c| c.name.as_str()), Some("w:p"), "the end of a cell");
            at += span;
        }
        assert_eq!(at, grid.len() as i64, "cells of a row against the columns");
        above = here;
    }
}

/// Panics if Word would refuse the file or repair it.
pub(crate) fn check(pkg: &Package) {
    let names: BTreeSet<&str> = pkg.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names.len(), pkg.entries.len(), "two parts of one name");
    let types = tree(pkg.part_str("[Content_Types].xml").unwrap());
    let kinds = |key: &str| types.children[0].children.iter().filter_map(|c| c.attributes.get(key)).collect::<Vec<_>>();
    let (parts, ends) = (kinds("PartName"), kinds("Extension"));
    assert_eq!(parts.iter().collect::<BTreeSet<_>>().len(), parts.len(), "two types for one part");
    parts.iter().for_each(|p| assert!(names.contains(&p[1..]), "a type for nothing: {p}"));
    let mut drawings = BTreeSet::new();
    for name in names.iter().filter(|n| **n != "[Content_Types].xml") {
        let end = name.rsplit('.').next().unwrap();
        assert!(ends.iter().any(|e| *e == end) || parts.iter().any(|p| &p[1..] == *name), "no type for {name}");
        if !name.starts_with("word/") || !name.ends_with(".xml") {
            continue;
        }
        let xml = pkg.part_str(name).unwrap();
        assert!(!xml.contains(['\u{FFFE}', '\u{FFFF}']) && !xml.contains(|c| c < ' ' && !"\t\r\n".contains(c)));
        let root = tree(xml);
        order(&root);
        let all = |what: &str| {
            let mut out = Vec::new();
            root.all(what, &mut out);
            out
        };
        all("w:tbl").into_iter().for_each(table);
        for body in ["w:body", "w:hdr", "w:ftr", "w:tc", "w:txbxContent"].into_iter().flat_map(all) {
            let kinds: Vec<&str> = body.children.iter().map(|c| c.name.as_str()).filter(|n| *n != "w:sectPr").collect();
            assert!(!kinds.windows(2).any(|w| w == ["w:tbl", "w:tbl"]), "two tables touch");
            assert_eq!(kinds.last(), Some(&"w:p"), "the last thing in {}", body.name);
        }
        for frame in all("w:txbxContent") {
            let inside = |what: &str| {
                let mut out = Vec::new();
                frame.all(what, &mut out);
                out.len()
            };
            assert_eq!(inside("w:txbxContent") + inside("wp:anchor"), 0, "a frame holds what stands on the sheet");
            assert_eq!(inside("w:pageBreakBefore") + inside("w:sectPr") + inside("w:tblpPr"), 0, "a page in a frame");
        }
        for c in all("mc:Choice") {
            let needed = c.attributes.get("Requires").map(|p| format!("xmlns:{p}")).unwrap();
            assert!(root.children[0].attributes.contains_key(&needed), "an unknown prefix in {name}");
        }
        for d in all("wp:docPr") {
            assert!(drawings.insert(d.number("id")), "two drawings of one number");
        }
        for e in all("wp:extent") {
            assert!(e.number("cx") > 0 && e.number("cy") > 0, "a picture without size");
        }
        for p in all("w:pgSz") {
            assert!(p.number("w:w").max(p.number("w:h")) <= 31680, "a sheet larger than Word has");
        }
        for s in all("w:spacing").into_iter().filter(|s| s.attributes.contains_key("w:line")) {
            assert!(s.number("w:line") > 0 && s.number("w:before") >= 0, "a line without height");
        }
        let links = format!("word/_rels/{}.rels", &name[5..]);
        let known: Vec<&str> = pkg.part_str(&links).unwrap_or_default().split("Id=\"").skip(1).collect();
        let known: Vec<&str> = known.iter().filter_map(|k| k.split('"').next()).collect();
        assert_eq!(known.iter().collect::<BTreeSet<_>>().len(), known.len(), "two links of one number");
        for piece in xml.split(" r:").skip(1) {
            let id = piece.split('"').nth(1).unwrap();
            assert!(known.contains(&id), "a link to nothing in {name}");
        }
    }
}
