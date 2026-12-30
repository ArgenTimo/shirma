//! Changes that a person makes to the elements of a Word document on the screen «compare»: delete, move, add.
//!
//! The file itself is changed, and nothing but the touched place in it. While a step is made, instructions of our own
//! (`<?name number?>`, which XML allows anywhere) mark what was chosen, where every paragraph was and where the pages
//! begin, so nothing has to be guessed afterwards. They are taken out before anything is stored.
//!
//! What a person removes can come back at any time: an instruction with its number stays where it stood, and the thing
//! itself is kept as [`Gone`]. These marks live in the stored text and are taken out of everything that leaves the
//! program, see [`cleaned`].

use crate::docx::{Package, W_NS};
use crate::xml::{self, Scanner, TokenKind, XmlError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::Range;

/// One thing of the document: its part, its kind and its number among the things of this kind in the part.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Item {
    pub part: String,
    pub kind: Sort,
    pub n: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Sort {
    #[serde(rename = "p")]
    Paragraph,
    #[serde(rename = "t")]
    Table,
    #[serde(rename = "r")]
    Row,
    #[serde(rename = "d")]
    Drawing,
}

impl Sort {
    fn tag(self) -> &'static str {
        match self {
            Self::Paragraph => "w:p",
            Self::Table => "w:tbl",
            Self::Row => "w:tr",
            Self::Drawing => "w:drawing",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    /// What is removed gets this number and those after it.
    Delete {
        first: usize,
    },
    Up,
    Down,
    /// Things that have a place on the sheet, in points.
    Move {
        dx: f32,
        dy: f32,
    },
    /// A new text after the chosen thing. `at`: where it stands on the sheet and how wide it is, beside a thing that
    /// has a place on the sheet itself.
    Add {
        text: String,
        at: Option<[f32; 3]>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ShapeError {
    /// The thing is not there (any more).
    Gone,
    /// This cannot be done without damage to the document.
    Refused,
    /// There is nothing above or below.
    Edge,
    /// Cells joined over several rows.
    Joined,
}

impl From<XmlError> for ShapeError {
    fn from(_: XmlError) -> Self {
        Self::Refused
    }
}

/// What has become of the document.
pub(crate) struct Done {
    /// The chosen things, or the added one, under their new numbers.
    pub items: Vec<Item>,
    /// For every paragraph of the part: its number before, nothing for a new one.
    pub from: BTreeMap<String, Vec<Option<usize>>>,
    /// The number of the paragraph where every page begins now.
    pub starts: Vec<usize>,
    pub gone: Vec<Gone>,
}

/// A removed thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gone {
    pub id: usize,
    pub part: String,
    pub kind: Sort,
    /// It had a place on the sheet, not in the text.
    pub away: bool,
    pub xml: String,
    /// What had to stay in its place. It goes when the thing comes back.
    pub stub: String,
    /// Columns of a removed row whose joined cells begin in the row below it now.
    #[serde(default)]
    pub joined: Vec<usize>,
}

impl Gone {
    fn mark(&self) -> String {
        format!("<?{} {}?>", if self.away { AWAY } else { GONE }, self.id)
    }
}

/// Marks: a chosen thing, the old number of a paragraph, the beginning of a page.
const CHOSEN: &str = "sh-chosen";
const WAS: &str = "sh-was";
const BEGINS: &str = "sh-begins";

/// Marks that stay in the stored text: something was removed here, from the text or from the sheet.
const GONE: &str = "sh-gone";
const AWAY: &str = "sh-away";
/// A stamp of the original that is not in the text: the mark stands where a line for it would go. When the line is
/// written, the other mark lies inside it and goes wherever it goes.
const SEAL: &str = "sh-seal";
const LINE: &str = "sh-line";

struct Node<'a> {
    name: &'a str,
    whole: Range<usize>,
    /// Between the tags.
    inside: Range<usize>,
    up: Option<usize>,
    kids: Vec<usize>,
}

struct Tree<'a> {
    src: &'a str,
    nodes: Vec<Node<'a>>,
}

impl<'a> Tree<'a> {
    fn read(src: &'a str) -> Result<Self, ShapeError> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        for t in Scanner::new(src) {
            let t = t?;
            match t.kind {
                TokenKind::Open | TokenKind::Empty => {
                    let i = nodes.len();
                    let up = open.last().copied();
                    if let Some(up) = up {
                        nodes[up].kids.push(i);
                    }
                    nodes.push(Node {
                        name: t.name,
                        inside: t.range.end..t.range.end,
                        whole: t.range,
                        up,
                        kids: vec![],
                    });
                    if t.kind == TokenKind::Open {
                        open.push(i);
                    }
                }
                TokenKind::Close => {
                    let i = open.pop().ok_or(ShapeError::Refused)?;
                    if nodes[i].name != t.name {
                        return Err(ShapeError::Refused);
                    }
                    nodes[i].inside.end = t.range.start;
                    nodes[i].whole.end = t.range.end;
                }
                _ => {}
            }
        }
        if open.is_empty() { Ok(Self { src, nodes }) } else { Err(ShapeError::Refused) }
    }

    fn name(&self, i: usize) -> &'a str {
        self.nodes[i].name
    }

    fn kid(&self, i: usize, name: &str) -> Option<usize> {
        self.nodes[i].kids.iter().copied().find(|&k| self.name(k) == name)
    }

    fn path(&self, i: usize, names: &[&str]) -> Option<usize> {
        names.iter().try_fold(i, |at, name| self.kid(at, name))
    }

    /// Everything inside, in the order of the document.
    fn under(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.nodes[i].whole.end;
        (i + 1..self.nodes.len()).take_while(move |&k| self.nodes[k].whole.start < end)
    }

    fn above(&self, i: usize, name: &str) -> Option<usize> {
        let mut at = self.nodes[i].up;
        while let Some(k) = at.filter(|&k| self.name(k) != name) {
            at = self.nodes[k].up;
        }
        at
    }

    fn text(&self, r: Range<usize>) -> &'a str {
        &self.src[r]
    }

    fn whole(&self, i: usize) -> &'a str {
        self.text(self.nodes[i].whole.clone())
    }

    fn attribute(&self, i: usize, name: &str) -> Option<Range<usize>> {
        let n = &self.nodes[i];
        let tag = n.whole.start..if n.inside.start > n.whole.start { n.inside.start } else { n.whole.end };
        xml::attributes(self.src, tag).into_iter().find(|(a, _)| *a == name).map(|(_, r)| r)
    }

    /// The thing with the marks that go wherever it goes.
    fn marked(&self, i: usize) -> Range<usize> {
        let whole = &self.nodes[i].whole;
        whole.start - before(&self.src[..whole.start], &[CHOSEN, WAS])..whole.end
    }

    /// Paragraphs and tables of a cell, a text box, a header or the document.
    fn blocks(&self, holder: usize) -> Vec<usize> {
        self.nodes[holder].kids.iter().copied().filter(|&k| matches!(self.name(k), "w:p" | "w:tbl")).collect()
    }

    fn on(&self, i: usize, name: &str) -> Option<usize> {
        let k = self.kid(i, name)?;
        let off = self.attribute(k, "w:val").is_some_and(|v| ["0", "false", "off"].contains(&self.text(v)));
        (!off).then_some(k)
    }

    fn placed(&self, table: usize) -> Option<usize> {
        self.path(table, &["w:tblPr", "w:tblpPr"])
    }

    /// Runs with things that stand at a place of the sheet, not in the text.
    fn floating(&self, p: usize) -> Vec<usize> {
        let floats = |&r: &usize| {
            self.name(r) == "w:r"
                && self.under(r).any(|k| self.name(k) == "wp:anchor")
                && !self.under(r).any(|k| self.name(k) == "w:t" && self.above(k, "w:drawing").is_none())
        };
        self.nodes[p].kids.iter().copied().filter(floats).collect()
    }

    /// Whether the person sees something of this block in the flow of the text.
    fn seen(&self, block: usize) -> bool {
        if self.name(block) == "w:tbl" {
            return self.placed(block).is_none();
        }
        let floats = self.floating(block);
        let own = |k: usize| !floats.iter().any(|&r| self.nodes[r].whole.contains(&self.nodes[k].whole.start));
        self.under(block).filter(|&k| own(k)).any(|k| match self.name(k) {
            "w:t" => !self.text(self.nodes[k].inside.clone()).trim().is_empty(),
            "w:drawing" | "w:pict" | "w:object" | "w:footnoteReference" | "m:oMath" => true,
            _ => false,
        })
    }

    fn marks(&self, p: usize) -> Border<'a> {
        let settings = (self.name(p) == "w:p").then(|| self.kid(p, "w:pPr")).flatten();
        Border {
            page: settings.and_then(|s| self.on(s, "w:pageBreakBefore")).is_some(),
            section: settings.and_then(|s| self.kid(s, "w:sectPr")).map_or("", |s| self.whole(s)),
        }
    }
}

/// What begins or ends a page and hangs on a paragraph.
struct Border<'a> {
    page: bool,
    section: &'a str,
}

impl Border<'_> {
    fn any(&self) -> bool {
        self.page || !self.section.is_empty()
    }
}

/// How many bytes of our marks with these names stand at the end of a text.
fn before(text: &str, names: &[&str]) -> usize {
    let mut rest = text;
    while let Some(at) = rest.strip_suffix("?>").and_then(|r| r.rfind("<?")) {
        if !names.iter().any(|n| rest[at + 2..].strip_prefix(n).is_some_and(|r| r.starts_with(' '))) {
            break;
        }
        rest = &rest[..at];
    }
    text.len() - rest.len()
}

/// Our marks with this name inside a text, one after another.
fn kept(text: &str, name: &str) -> String {
    let open = format!("<?{name} ");
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(&open) {
        let end = rest[at..].find("?>").map_or(rest.len(), |e| at + e + 2);
        out.push_str(&rest[at..end]);
        rest = &rest[end..];
    }
    out
}

/// A paragraph that takes no room. It holds what must stay when a text goes: the border of a page, things with a place.
fn husk(page: bool, section: &str, floats: &str) -> String {
    let page = if page { "<w:pageBreakBefore/>" } else { "" };
    format!(
        "<w:p><w:pPr>{page}<w:spacing w:before=\"0\" w:after=\"0\" w:line=\"20\" w:lineRule=\"exact\"/><w:rPr>\
         <w:sz w:val=\"2\"/><w:szCs w:val=\"2\"/></w:rPr>{section}</w:pPr>{floats}</w:p>"
    )
}

fn find(src: &str, chosen: usize) -> Option<usize> {
    src.find(&format!("<?{CHOSEN} {chosen}?>"))
}

/// The thing a mark stands before.
fn thing(tree: &Tree, chosen: usize) -> Option<usize> {
    let at = find(tree.src, chosen)?;
    (0..tree.nodes.len()).find(|&i| tree.nodes[i].whole.start > at)
}

fn runs(tree: &Tree, list: &[usize]) -> String {
    list.iter().map(|&r| tree.whole(r)).collect()
}

/// A paragraph that has to go: what is put in its place. It has neither a border of a page nor things on the sheet.
fn without(tree: &Tree, p: usize) -> Result<String, ShapeError> {
    // A field that begins here and ends elsewhere would be torn.
    let ends = |kind: &str| {
        let is = |k: &usize| tree.attribute(*k, "w:fldCharType").is_some_and(|v| tree.text(v) == kind);
        tree.under(p).filter(|&k| tree.name(k) == "w:fldChar").filter(is).count()
    };
    if ends("begin") != ends("end") {
        return Err(ShapeError::Refused);
    }
    let holder = tree.nodes[p].up.ok_or(ShapeError::Refused)?;
    let blocks = tree.blocks(holder);
    let at = blocks.iter().position(|&b| b == p).ok_or(ShapeError::Refused)?;
    let table = |i: Option<&usize>| i.is_none_or(|&b| tree.name(b) == "w:tbl");
    // Between two tables, at the end of a cell and in an empty holder there has to be a paragraph.
    let needed = table(blocks.get(at + 1)) && table(at.checked_sub(1).and_then(|i| blocks.get(i)));
    let cell = tree.name(holder) == "w:tc";
    let last = cell && !blocks.iter().any(|&b| b != p && tree.seen(b));
    if !needed && !last {
        return Ok(String::new());
    }
    if cell {
        // The row keeps its height.
        let settings = tree.kid(p, "w:pPr").map_or("", |s| tree.whole(s));
        return Ok(format!("<w:p>{settings}</w:p>"));
    }
    Ok(husk(false, "", ""))
}

/// What really goes when this thing is removed.
fn target(tree: &Tree, node: usize) -> Result<usize, ShapeError> {
    match tree.name(node) {
        "w:drawing" => {
            let run = tree.above(node, "w:r").ok_or(ShapeError::Refused)?;
            let mut branch = node;
            while let Some(up) = tree.nodes[branch].up.filter(|&u| u != run) {
                branch = up;
            }
            let alone = tree.nodes[run].kids.iter().all(|&k| k == branch || tree.name(k) == "w:rPr");
            let gone = if alone { run } else { branch };
            let p = tree.above(run, "w:p").ok_or(ShapeError::Refused)?;
            // A line that held only this picture goes with it.
            let others = tree.under(p).any(|k| {
                let inside = tree.nodes[gone].whole.contains(&tree.nodes[k].whole.start);
                !inside && matches!(tree.name(k), "w:t" | "w:drawing" | "w:tab" | "w:fldChar" | "w:pict" | "w:object")
            });
            Ok(if tree.kid(node, "wp:inline").is_some() && !others { p } else { gone })
        }
        "w:tr" => {
            let table = tree.nodes[node].up.ok_or(ShapeError::Refused)?;
            let rows = tree.nodes[table].kids.iter().filter(|&&k| tree.name(k) == "w:tr").count();
            Ok(if rows < 2 { table } else { node })
        }
        _ => Ok(node),
    }
}

/// Removes the thing and leaves the mark with its number.
fn delete(src: &str, chosen: usize, part: &str, id: usize) -> Result<(String, Gone), ShapeError> {
    let tree = Tree::read(src)?;
    let asked = thing(&tree, chosen).ok_or(ShapeError::Gone)?;
    let node = target(&tree, asked)?;
    if tree.name(node) == "w:p"
        && let Some(src) = split(&tree, node)
    {
        return delete(&src, chosen, part, id);
    }
    let whole = tree.marked(node);
    let mut edits = Vec::new();
    let mut gone = Gone {
        id,
        part: part.to_string(),
        kind: Sort::Paragraph,
        away: false,
        xml: unmarked(tree.text(whole.clone()), &[CHOSEN, WAS, BEGINS]),
        stub: String::new(),
        joined: vec![],
    };
    let mut around = String::new();
    match tree.name(node) {
        "w:p" => {
            if tree.name(asked) == "w:drawing" {
                gone.kind = Sort::Drawing;
            }
            gone.stub = without(&tree, node)?;
            if !gone.stub.is_empty() {
                let was = kept(tree.text(whole.clone()), WAS);
                around = was.find("?>").map_or(String::new(), |e| was[..e + 2].to_string());
            }
        }
        "w:tr" => {
            gone.kind = Sort::Row;
            around = kept(tree.text(whole.clone()), BEGINS);
            (edits, gone.joined) = reopen(&tree, node);
        }
        "w:tbl" => {
            gone.kind = Sort::Table;
            gone.away = tree.placed(node).is_some();
            let holder = tree.nodes[node].up.ok_or(ShapeError::Refused)?;
            let blocks = tree.blocks(holder);
            let at = blocks.iter().position(|&b| b == node).ok_or(ShapeError::Refused)?;
            let near = |i: Option<usize>| i.and_then(|i| blocks.get(i)).is_none_or(|&b| tree.name(b) == "w:tbl");
            let page = tree.under(node).any(|k| tree.name(k) == "w:p" && tree.marks(k).page);
            if page || near(Some(at + 1)) && near(at.checked_sub(1)) {
                gone.stub = husk(page, "", "");
            }
            around = kept(tree.text(whole.clone()), BEGINS);
        }
        _ => {
            gone.kind = Sort::Drawing;
            gone.away = tree.kid(asked, "wp:anchor").is_some();
        }
    }
    edits.push((whole, format!("{}{around}{}", gone.mark(), gone.stub)));
    Ok((xml::splice(src, edits), gone))
}

/// Puts a removed thing back where its mark stands. It becomes the chosen thing `chosen`.
fn back(src: &str, gone: &Gone, chosen: usize) -> Result<String, ShapeError> {
    let mark = gone.mark();
    let at = src.find(&mark).ok_or(ShapeError::Gone)?;
    let rest = &src[at + mark.len()..];
    let own = leading(rest, &[CHOSEN, WAS, BEGINS]);
    // A stub that somebody has written into stays.
    let stub = if !gone.stub.is_empty() && rest[own..].starts_with(&gone.stub) { own + gone.stub.len() } else { 0 };
    let begins = kept(&rest[..if stub > 0 { own } else { 0 }], BEGINS);
    let new = format!("{begins}<?{CHOSEN} {chosen}?>{}", gone.xml);
    let out = xml::splice(src, vec![(at..at + mark.len() + stub, new)]);
    let tree = Tree::read(&out)?;
    let node = thing(&tree, chosen).ok_or(ShapeError::Gone)?;
    if tree.name(node) == "w:tr" {
        return Ok(xml::splice(&out, rejoin(&tree, node, &gone.joined)));
    }
    if tree.nodes[node].up.is_some_and(|h| tree.blocks(h).contains(&node)) { apart(&out, chosen) } else { Ok(out) }
}

/// Our marks with these names: the number and the place.
fn found(text: &str, names: &[&str]) -> Vec<(usize, Range<usize>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(from) = text[at..].find("<?sh-").map(|i| at + i) {
        let Some(end) = text[from..].find("?>").map(|e| from + e) else { break };
        at = end + 2;
        if let Some((name, number)) = text[from + 2..end].split_once(' ')
            && names.contains(&name)
            && let Ok(number) = number.parse()
        {
            out.push((number, from..at));
        }
    }
    out
}

fn unmarked(text: &str, names: &[&str]) -> String {
    xml::splice(text, found(text, names).into_iter().map(|(_, r)| (r, String::new())).collect())
}

/// How many bytes of our marks with these names a text begins with.
fn leading(text: &str, names: &[&str]) -> usize {
    let mut end = 0;
    for (_, r) in found(text, names) {
        if r.start != end {
            break;
        }
        end = r.end;
    }
    end
}

/// The numbers of the things that were removed from this text and can come back, in the order of their places.
pub(crate) fn removed(src: &str) -> Vec<usize> {
    found(src, &[GONE, AWAY]).into_iter().map(|(id, _)| id).collect()
}

/// The text without the marks of removed things: this is how it leaves the program.
pub(crate) fn cleaned(src: &str) -> String {
    unmarked(src, &[GONE, AWAY, SEAL, LINE])
}

pub(crate) fn is_marked(src: &str) -> bool {
    !found(src, &[GONE, AWAY, SEAL, LINE]).is_empty()
}

/// The stamps without a line, and those that have one, with its words.
pub(crate) fn stamps(src: &str) -> (Vec<usize>, Vec<(usize, String)>) {
    let without = found(src, &[SEAL]).into_iter().map(|(id, _)| id).collect();
    let Ok(tree) = Tree::read(src) else { return (without, vec![]) };
    let lines = found(src, &[LINE]).into_iter().filter_map(|(id, at)| {
        let p = (0..tree.nodes.len()).rfind(|&i| tree.name(i) == "w:p" && tree.nodes[i].inside.contains(&at.start))?;
        let words = tree.under(p).filter(|&k| tree.name(k) == "w:t").map(|k| tree.text(tree.nodes[k].inside.clone()));
        Some((id, words.collect()))
    });
    (without, lines.collect())
}

/// Marks the places of stamps: each after the row or the table with this paragraph.
pub(crate) fn mark_stamps(src: &str, places: &[(usize, usize)]) -> Result<String, ShapeError> {
    let tree = Tree::read(src)?;
    let body = (0..tree.nodes.len()).find(|&i| tree.name(i) == "w:body").ok_or(ShapeError::Refused)?;
    let blocks = tree.blocks(body);
    let lines = lines(src);
    let edits = places.iter().filter_map(|&(id, n)| {
        let at = *lines.get(n)?;
        let end = blocks.iter().map(|&b| tree.nodes[b].whole.clone()).find(|w| w.contains(&at))?.end;
        Some((end..end, format!("<?{SEAL} {id}?>")))
    });
    Ok(xml::splice(src, edits.collect()))
}

/// Writes a line for each of these stamps at its mark.
pub(crate) fn write_stamps(
    package: &mut Package,
    main: &str,
    list: &[(usize, String)],
    starts: &[usize],
) -> Result<Done, ShapeError> {
    let src = package.part_str(main).map_err(|_| ShapeError::Gone)?;
    let mut now = mark(src, &[], &starts.iter().copied().enumerate().collect::<Vec<_>>())?;
    // The mark of the block that a line is written after, for a moment only.
    let above = list.len();
    for (i, (id, words)) in list.iter().enumerate() {
        let seal = format!("<?{SEAL} {id}?>");
        let at = now.find(&seal).ok_or(ShapeError::Gone)?;
        let place = Tree::read(&now)?;
        let body = (0..place.nodes.len()).find(|&i| place.name(i) == "w:body").ok_or(ShapeError::Refused)?;
        let near = place.blocks(body).into_iter().rfind(|&b| place.nodes[b].whole.end <= at);
        now = if let Some(near) = near {
            let chosen = format!("<?{CHOSEN} {above}?>");
            let start = place.nodes[near].whole.start;
            let marked = xml::splice(&now, vec![(start..start, chosen.clone())]);
            add(package, main, &marked, above, i, (words, None))?.replacen(&chosen, "", 1).replacen(&seal, "", 1)
        } else {
            let text = xml::escape(words);
            let line = format!("<?{CHOSEN} {i}?><w:p><w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>");
            now.replacen(&seal, &line, 1)
        };
        let from = find(&now, i).ok_or(ShapeError::Refused)?;
        let inside = now[from..].find("<w:p").and_then(|p| Some(from + p + now[from + p..].find('>')? + 1));
        let inside = inside.filter(|&e| !now[..e].ends_with("/>")).ok_or(ShapeError::Refused)?;
        now.insert_str(inside, &format!("<?{LINE} {id}?>"));
    }
    let mut done = Done { items: vec![], from: BTreeMap::new(), starts: starts.to_vec(), gone: vec![] };
    let results = vec![(main.to_string(), finish(main, &now, &mut done)?)];
    settle(package, results, &mut done);
    Ok(done)
}

/// Takes the lines of these stamps out again. Their marks stay.
pub(crate) fn clear_stamps(
    package: &mut Package,
    main: &str,
    list: &[usize],
    starts: &[usize],
) -> Result<Done, ShapeError> {
    let src = package.part_str(main).map_err(|_| ShapeError::Gone)?;
    let mut now = mark(src, &[], &starts.iter().copied().enumerate().collect::<Vec<_>>())?;
    for id in list {
        let line = |src: &str, tree: &Tree| {
            let at = src.find(&format!("<?{LINE} {id}?>"))?;
            (0..tree.nodes.len()).rfind(|&i| tree.name(i) == "w:p" && tree.nodes[i].inside.contains(&at))
        };
        let tree = Tree::read(&now)?;
        // What has come to hang on the line stays.
        let free = split(&tree, line(&now, &tree).ok_or(ShapeError::Gone)?).unwrap_or_else(|| now.clone());
        let tree = Tree::read(&free)?;
        let p = line(&free, &tree).ok_or(ShapeError::Gone)?;
        now = xml::splice(&free, vec![(tree.marked(p), format!("<?{SEAL} {id}?>{}", without(&tree, p)?))]);
    }
    let mut done = Done { items: vec![], from: BTreeMap::new(), starts: starts.to_vec(), gone: vec![] };
    let results = vec![(main.to_string(), finish(main, &now, &mut done)?)];
    settle(package, results, &mut done);
    Ok(done)
}

/// The joined cells of a row: the column, the setting, whether they begin here.
fn columns(tree: &Tree, row: usize) -> Vec<(usize, Option<usize>, bool)> {
    let number = |i: Option<usize>| -> usize {
        i.and_then(|i| tree.attribute(i, "w:val")).and_then(|v| tree.text(v).parse().ok()).unwrap_or(0)
    };
    let mut at = number(tree.path(row, &["w:trPr", "w:gridBefore"]));
    let mut out = Vec::new();
    for c in tree.nodes[row].kids.iter().copied().filter(|&k| tree.name(k) == "w:tc") {
        let merge = tree.path(c, &["w:tcPr", "w:vMerge"]);
        let first = merge.and_then(|m| tree.attribute(m, "w:val")).is_some_and(|v| tree.text(v) == "restart");
        out.push((at, merge, first));
        at += number(tree.path(c, &["w:tcPr", "w:gridSpan"])).max(1);
    }
    out
}

fn below(tree: &Tree, row: usize) -> Option<usize> {
    let kids = &tree.nodes[tree.nodes[row].up?].kids;
    kids.iter().copied().skip_while(|&k| k != row).skip(1).find(|&k| tree.name(k) == "w:tr")
}

type Edits = Vec<(Range<usize>, String)>;

/// The row below a deleted one carries on cells that began in it: now they begin there. Says in which columns.
fn reopen(tree: &Tree, row: usize) -> (Edits, Vec<usize>) {
    let Some(next) = below(tree, row) else { return (vec![], vec![]) };
    let begun: Vec<usize> = columns(tree, row).into_iter().filter(|(_, _, first)| *first).map(|(at, ..)| at).collect();
    columns(tree, next)
        .into_iter()
        .filter(|(at, _, first)| !first && begun.contains(at))
        .filter_map(|(at, merge, _)| {
            Some(((tree.nodes[merge?].whole.clone(), "<w:vMerge w:val=\"restart\"/>".to_string()), at))
        })
        .unzip()
}

/// The way back.
fn rejoin(tree: &Tree, row: usize, joined: &[usize]) -> Edits {
    let next = below(tree, row).map(|next| columns(tree, next)).unwrap_or_default();
    next.into_iter()
        .filter(|(at, _, first)| *first && joined.contains(at))
        .filter_map(|(_, merge, _)| Some((tree.nodes[merge?].whole.clone(), "<w:vMerge/>".to_string())))
        .collect()
}

/// A paragraph without the border of a page and the things on the sheet: they stay where they are.
fn split(tree: &Tree, p: usize) -> Option<String> {
    let border = tree.marks(p);
    let floats = tree.floating(p);
    let whole = tree.marked(p);
    // A thing removed from the sheet must not leave with a line of text.
    let away = found(tree.text(whole.clone()), &[AWAY]);
    if !border.any() && floats.is_empty() && away.is_empty() {
        return None;
    }
    let inside = |r: &Range<usize>| floats.iter().any(|&f| tree.nodes[f].whole.contains(&r.start));
    let away: Vec<Range<usize>> =
        away.into_iter().map(|(_, r)| whole.start + r.start..whole.start + r.end).filter(|r| !inside(r)).collect();
    let marks: String = away.iter().map(|r| tree.text(r.clone())).collect();
    let mut cuts: Vec<(Range<usize>, String)> = floats.iter().map(|&r| (tree.marked(r), String::new())).collect();
    if let Some(settings) = tree.kid(p, "w:pPr") {
        let taken = ["w:pageBreakBefore", "w:sectPr"].iter().filter_map(|n| tree.kid(settings, n));
        cuts.extend(taken.map(|k| (tree.nodes[k].whole.clone(), String::new())));
    }
    cuts.extend(away.into_iter().map(|r| (r, String::new())));
    if border.page || !floats.is_empty() || !marks.is_empty() {
        cuts.push((whole.start..whole.start, husk(border.page, "", &(runs(tree, &floats) + &marks))));
    }
    if !border.section.is_empty() {
        cuts.push((whole.end..whole.end, husk(false, border.section, "")));
    }
    Some(xml::splice(tree.src, cuts))
}

/// One step up or down among the blocks around, or over the border of a page.
fn step(src: &str, chosen: usize, up: bool) -> Result<String, ShapeError> {
    let tree = Tree::read(src)?;
    let mut node = thing(&tree, chosen).ok_or(ShapeError::Gone)?;
    if tree.name(node) == "w:drawing" {
        // A picture in the text moves with its line.
        if tree.kid(node, "wp:inline").is_none() {
            return Err(ShapeError::Refused);
        }
        node = tree.above(node, "w:p").ok_or(ShapeError::Refused)?;
    }
    if tree.name(node) == "w:tr" {
        return row(&tree, node, up);
    }
    if tree.name(node) == "w:tbl" && tree.placed(node).is_some() {
        return Err(ShapeError::Refused);
    }
    if tree.name(node) == "w:p"
        && let Some(src) = split(&tree, node)
    {
        return step(&src, chosen, up);
    }
    let holder = tree.nodes[node].up.ok_or(ShapeError::Refused)?;
    let blocks = tree.blocks(holder);
    let at = blocks.iter().position(|&b| b == node).ok_or(ShapeError::Refused)?;
    let order: Vec<usize> = if up { blocks[..at].iter().rev().copied().collect() } else { blocks[at + 1..].to_vec() };
    // Between them there may be a border of its own.
    let near = order.into_iter().find(|&b| tree.seen(b) || tree.marks(b).any()).ok_or(ShapeError::Edge)?;
    if tree.seen(near) && tree.marks(near).any() {
        let src = split(&tree, near).ok_or(ShapeError::Refused)?;
        return step(&src, chosen, up);
    }
    let (own, other) = (tree.marked(node), tree.marked(near));
    let place = match (up, tree.seen(near)) {
        (true, true) => other.start,
        (true, false) => other.start - before(&src[..other.start], &[BEGINS, GONE]),
        (false, true) => other.end,
        (false, false) => other.end + leading(&src[other.end..], &[BEGINS, GONE]),
    };
    let moved = src[own.clone()].to_string();
    let out = xml::splice(src, vec![(own, String::new()), (place..place, moved)]);
    apart(&out, chosen)
}

/// Word joins two tables that touch and demands a paragraph after the last one.
fn apart(src: &str, chosen: usize) -> Result<String, ShapeError> {
    let tree = Tree::read(src)?;
    let node = thing(&tree, chosen).ok_or(ShapeError::Gone)?;
    let block = if tree.name(node) == "w:drawing" { tree.above(node, "w:p") } else { Some(node) };
    let holder = block.and_then(|b| tree.nodes[b].up).ok_or(ShapeError::Refused)?;
    let blocks = tree.blocks(holder);
    let lonely = blocks
        .iter()
        .enumerate()
        .filter(|(i, b)| tree.name(**b) == "w:tbl" && blocks.get(i + 1).is_none_or(|&n| tree.name(n) == "w:tbl"));
    let edits = lonely.map(|(_, &b)| (tree.nodes[b].whole.end..tree.nodes[b].whole.end, husk(false, "", ""))).collect();
    Ok(xml::splice(src, edits))
}

fn row(tree: &Tree, node: usize, up: bool) -> Result<String, ShapeError> {
    let table = tree.nodes[node].up.ok_or(ShapeError::Refused)?;
    let rows: Vec<usize> = tree.nodes[table].kids.iter().copied().filter(|&k| tree.name(k) == "w:tr").collect();
    let at = rows.iter().position(|&r| r == node).ok_or(ShapeError::Refused)?;
    let other = if up { at.checked_sub(1) } else { Some(at + 1) }.and_then(|i| rows.get(i)).ok_or(ShapeError::Edge)?;
    let joined = |r: usize| {
        let cells = tree.nodes[r].kids.iter();
        cells.filter(|&&c| tree.name(c) == "w:tc").any(|&c| tree.path(c, &["w:tcPr", "w:vMerge"]).is_some())
    };
    if joined(node) || joined(*other) {
        return Err(ShapeError::Joined);
    }
    let (a, b) = (tree.marked(node.min(*other)), tree.marked(node.max(*other)));
    let (first, second) = (tree.text(a.clone()).to_string(), tree.text(b.clone()).to_string());
    Ok(xml::splice(tree.src, vec![(a, second), (b, first)]))
}

/// Adds to a number that stands as the text of a tag or in an attribute.
fn plus(tree: &Tree, at: Range<usize>, by: f32) -> Result<(Range<usize>, String), ShapeError> {
    let old: f64 = tree.text(at.clone()).trim().parse().map_err(|_| ShapeError::Refused)?;
    // Beyond this Word refuses the file.
    let new = (old + f64::from(by)).clamp(-2e7, 2e7).round();
    Ok((at, format!("{new:.0}")))
}

fn shift(tree: &Tree, node: usize, dx: f32, dy: f32) -> Result<Vec<(Range<usize>, String)>, ShapeError> {
    if tree.name(node) == "w:tbl" {
        let place = tree.placed(node).ok_or(ShapeError::Refused)?;
        let of = |name| tree.attribute(place, name).ok_or(ShapeError::Refused);
        let near = |at, by: f32| {
            let (at, new) = plus(tree, at, by * 20.0)?;
            // Twenty-two inches is the most that Word takes.
            let new: f64 = new.parse().map_err(|_| ShapeError::Refused)?;
            Ok::<_, ShapeError>((at, format!("{:.0}", new.clamp(-31_680.0, 31_680.0))))
        };
        return Ok(vec![near(of("w:tblpX")?, dx)?, near(of("w:tblpY")?, dy)?]);
    }
    let anchor = tree.kid(node, "wp:anchor").ok_or(ShapeError::Refused)?;
    let of = |side| {
        tree.path(anchor, &[side, "wp:posOffset"]).map(|i| tree.nodes[i].inside.clone()).ok_or(ShapeError::Refused)
    };
    Ok(vec![plus(tree, of("wp:positionH")?, dx * 12_700.0)?, plus(tree, of("wp:positionV")?, dy * 12_700.0)?])
}

/// A box with text at a place of the sheet.
fn frame(id: usize, chosen: usize, [x, y, width]: [f32; 3], text: &str, look: &str) -> String {
    let emu = |v: f32| (f64::from(v.clamp(-1500.0, 1500.0)) * 12_700.0).round();
    let size = 14.0 * text.lines().count().max(1) as f32 + 2.0;
    let (cx, cy) = (emu(width.max(40.0)), emu(size));
    let lines: String = text
        .lines()
        .map(|l| {
            format!(
                "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\"/></w:pPr><w:r>{look}\
                 <w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                xml::escape(l)
            )
        })
        .collect();
    format!(
        "<w:r><mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\">\
         <mc:Choice xmlns:wps=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\" Requires=\"wps\">\
         <?{CHOSEN} {chosen}?><w:drawing>\
         <wp:anchor xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
         distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{id}\" behindDoc=\"0\" \
         locked=\"0\" layoutInCell=\"0\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/>\
         <wp:positionH relativeFrom=\"page\"><wp:posOffset>{:.0}</wp:posOffset></wp:positionH>\
         <wp:positionV relativeFrom=\"page\"><wp:posOffset>{:.0}</wp:posOffset></wp:positionV>\
         <wp:extent cx=\"{cx:.0}\" cy=\"{cy:.0}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/>\
         <wp:docPr id=\"{id}\" name=\"Text {id}\"/><wp:cNvGraphicFramePr/>\
         <a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\
         <a:graphicData uri=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\"><wps:wsp>\
         <wps:cNvSpPr txBox=\"1\"/><wps:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx:.0}\" cy=\"{cy:.0}\"/></a:xfrm>\
         <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln></wps:spPr>\
         <wps:txbx><w:txbxContent>{lines}</w:txbxContent></wps:txbx>\
         <wps:bodyPr wrap=\"square\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\"><a:spAutoFit/></wps:bodyPr></wps:wsp>\
         </a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice></mc:AlternateContent></w:r>",
        emu(x),
        emu(y),
    )
}

/// The look of the text nearest to a place: of the last one before it, or of the first one after it.
fn model(tree: &Tree, at: usize) -> Option<usize> {
    let written = |&i: &usize| {
        tree.name(i) == "w:p"
            && tree
                .under(i)
                .any(|k| tree.name(k) == "w:t" && !tree.text(tree.nodes[k].inside.clone()).trim().is_empty())
    };
    let end = tree.nodes[at].whole.end;
    let all = || (0..tree.nodes.len()).filter(written);
    all().rfind(|&i| tree.nodes[i].whole.end <= end).or_else(|| all().next())
}

/// `chosen` marks the thing the text comes after, `new` the first added line.
fn add(
    package: &Package,
    part: &str,
    src: &str,
    chosen: usize,
    new: usize,
    act: (&str, Option<[f32; 3]>),
) -> Result<String, ShapeError> {
    let (text, place) = act;
    let tree = Tree::read(src)?;
    let node = thing(&tree, chosen).ok_or(ShapeError::Gone)?;
    let like = model(&tree, node);
    if let Some(place) = place {
        // The number of a thing is never used twice, in no part.
        let number = |t: &Tree, i: usize| t.attribute(i, "id").and_then(|r| t.text(r).parse::<usize>().ok());
        let mut id = 1;
        for name in package.text_parts() {
            let Ok(other) = package.part_str(&name).map_err(|_| ShapeError::Refused).and_then(Tree::read) else {
                continue;
            };
            let used =
                (0..other.nodes.len()).filter(|&i| other.name(i) == "wp:docPr").filter_map(|i| number(&other, i));
            id = id.max(used.max().unwrap_or(0) + 1);
        }
        let look = like
            .and_then(|p| tree.under(p).find(|&k| tree.name(k) == "w:r" && tree.kid(k, "w:t").is_some()))
            .and_then(|r| tree.kid(r, "w:rPr"))
            .map_or("", |s| tree.whole(s));
        // It hangs on the same line as the thing it stands beside.
        let line = match tree.name(node) {
            "w:tbl" => {
                let blocks = tree.blocks(tree.nodes[node].up.ok_or(ShapeError::Refused)?);
                let after = blocks.iter().copied().skip_while(|&b| b != node).find(|&b| tree.name(b) == "w:p");
                after.ok_or(ShapeError::Refused)?
            }
            _ => {
                let mut p = tree.above(node, "w:p").ok_or(ShapeError::Refused)?;
                // Word allows no box inside a box.
                while let Some(up) = tree.above(p, "w:txbxContent").and_then(|b| tree.above(b, "w:p")) {
                    p = up;
                }
                p
            }
        };
        let at = tree.nodes[line].inside.end;
        if at == tree.nodes[line].whole.end {
            return Err(ShapeError::Refused);
        }
        return Ok(xml::splice(src, vec![(at..at, frame(id, new, place, text, look))]));
    }
    let after = match tree.name(node) {
        "w:p" | "w:tbl" => node,
        "w:tr" => tree.nodes[node].up.ok_or(ShapeError::Refused)?,
        _ => tree.above(node, "w:p").ok_or(ShapeError::Refused)?,
    };
    if tree.name(after) == "w:p" && !tree.marks(after).section.is_empty() {
        return add(package, part, &split(&tree, after).ok_or(ShapeError::Refused)?, chosen, new, act);
    }
    let mut marked = Package { entries: package.entries.clone(), apart: package.apart };
    marked.set(part, src.as_bytes().to_vec());
    let placed = marked.placed_paragraphs().map_err(|_| ShapeError::Refused)?;
    let start = like.map(|p| tree.nodes[p].whole.start);
    let found = placed.iter().find(|(p, place)| p.part == part && Some(place.whole.start) == start);
    let lines: String = text
        .lines()
        .map(|l| match found {
            Some((p, place)) => p.like(src, place, l),
            None => format!("<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", xml::escape(l)),
        })
        .collect();
    let end = tree.nodes[after].whole.end;
    Ok(xml::splice(src, vec![(end..end, format!("<?{CHOSEN} {new}?>{lines}"))]))
}

/// Puts the marks into a part: the old numbers of its paragraphs, the pages that begin here, the chosen things.
fn mark(src: &str, items: &[(usize, &Item)], starts: &[(usize, usize)]) -> Result<String, ShapeError> {
    let tree = Tree::read(src)?;
    let named = |name: &str| -> Vec<usize> { (0..tree.nodes.len()).filter(|&i| tree.name(i) == name).collect() };
    let lines = named("w:p");
    let mut marks: BTreeMap<usize, [String; 3]> = BTreeMap::new();
    for (page, n) in starts {
        let Some(&p) = lines.get(*n) else { continue };
        let mut at = p;
        // A page that begins with a table begins before it.
        while let Some(table) = tree.above(at, "w:tbl") {
            let first = tree.under(table).find(|&k| tree.name(k) == "w:p");
            if first != Some(p) {
                break;
            }
            at = table;
        }
        marks.entry(tree.nodes[at].whole.start).or_default()[0].push_str(&format!("<?{BEGINS} {page}?>"));
    }
    for (i, item) in items {
        let node = *named(item.kind.tag()).get(item.n).ok_or(ShapeError::Gone)?;
        marks.entry(tree.nodes[node].whole.start).or_default()[1].push_str(&format!("<?{CHOSEN} {i}?>"));
    }
    for (n, &p) in lines.iter().enumerate() {
        marks.entry(tree.nodes[p].whole.start).or_default()[2] = format!("<?{WAS} {n}?>");
    }
    Ok(xml::splice(src, marks.into_iter().map(|(at, m)| (at..at, m.concat())).collect()))
}

type Found = (Vec<(usize, Item)>, Vec<Option<usize>>, Vec<(usize, usize)>);

/// Takes the marks out and says what they stood before.
fn clean(part: &str, src: &str) -> Result<(String, Found), ShapeError> {
    let (mut items, mut from, mut starts) = (Vec::new(), Vec::new(), Vec::new());
    let mut counts = [0usize; 4];
    let (mut chosen, mut was, mut begins) = (Vec::new(), None, Vec::new());
    let mut cuts = Vec::new();
    for t in Scanner::new(src) {
        let t = t?;
        if t.kind == TokenKind::Other {
            let own = src[t.range.clone()].strip_prefix("<?").and_then(|r| r.strip_suffix("?>"));
            let Some((name, number)) = own.and_then(|r| r.split_once(' ')) else { continue };
            let number = number.parse::<usize>().ok();
            match name {
                CHOSEN => chosen.extend(number),
                WAS => was = number,
                BEGINS => begins.extend(number),
                _ => continue,
            }
            cuts.push((t.range, String::new()));
            continue;
        }
        if !matches!(t.kind, TokenKind::Open | TokenKind::Empty) {
            continue;
        }
        let kinds = [Sort::Paragraph, Sort::Table, Sort::Row, Sort::Drawing];
        let Some(k) = kinds.iter().position(|k| k.tag() == t.name) else { continue };
        let n = counts[k];
        counts[k] += 1;
        items.extend(chosen.drain(..).map(|i| (i, Item { part: part.to_string(), kind: kinds[k], n })));
        if kinds[k] == Sort::Paragraph {
            from.push(was.take());
            starts.extend(begins.drain(..).map(|page| (page, n)));
        }
    }
    // Everything after the beginning of the page is gone.
    starts.extend(begins.into_iter().map(|page| (page, from.len())));
    Ok((xml::splice(src, cuts), (items, from, starts)))
}

/// Does one thing with everything that is chosen. `starts`: the paragraphs of the main part where the pages begin.
/// Either all of it is done or nothing.
pub(crate) fn change(
    package: &mut Package,
    main: &str,
    items: &[Item],
    act: &Act,
    starts: &[usize],
) -> Result<Done, ShapeError> {
    let mut parts: BTreeMap<&str, Vec<(usize, &Item)>> = BTreeMap::new();
    let mut list = items.to_vec();
    list.sort();
    list.dedup();
    if matches!(act, Act::Add { .. }) {
        list.drain(..list.len().saturating_sub(1));
    }
    if list.is_empty() || matches!(act, Act::Add { text, .. } if text.trim().is_empty()) {
        return Err(ShapeError::Gone);
    }
    for (i, item) in list.iter().enumerate() {
        parts.entry(&item.part).or_default().push((i, item));
    }
    let mut done = Done { items: vec![], from: BTreeMap::new(), starts: starts.to_vec(), gone: vec![] };
    let mut results = Vec::new();
    let mut edges = 0;
    for (part, items) in parts {
        let src = package.part_str(part).map_err(|_| ShapeError::Gone)?;
        // Other prefixes are allowed, but neither Word nor this program writes them.
        if !W_NS.iter().any(|ns| src.contains(&format!("xmlns:w=\"{ns}\""))) {
            return Err(ShapeError::Refused);
        }
        let pages: Vec<(usize, usize)> =
            if part == main { starts.iter().copied().enumerate().collect() } else { vec![] };
        let mut now = mark(src, &items, &pages)?;
        // In the order of the document, whatever the kinds are.
        let mut order: Vec<usize> = items.iter().map(|(i, _)| *i).collect();
        order.sort_by_key(|&i| find(&now, i));
        if *act == Act::Down {
            order.reverse();
        }
        let mut stuck: Vec<usize> = Vec::new();
        for (k, &i) in order.iter().enumerate() {
            let tree = Tree::read(&now)?;
            // Something inside a thing that has gone before.
            let Some(node) = thing(&tree, i) else { continue };
            now = match act {
                Act::Delete { first } => {
                    let (new, gone) = delete(&now, i, part, first + done.gone.len())?;
                    done.gone.push(gone);
                    new
                }
                Act::Up | Act::Down => {
                    let up = *act == Act::Up;
                    // The one before it could not move, and they must not change places.
                    if k > 0 && stuck.contains(&order[k - 1]) && touch(&tree, node, order[k - 1], up) {
                        stuck.push(i);
                        edges += 1;
                        continue;
                    }
                    match step(&now, i, up) {
                        Ok(new) => new,
                        Err(ShapeError::Edge) => {
                            stuck.push(i);
                            edges += 1;
                            continue;
                        }
                        Err(e) => return Err(e),
                    }
                }
                Act::Move { dx, dy } => xml::splice(&now, shift(&tree, node, *dx, *dy)?),
                // From here on the added text is the chosen one.
                Act::Add { text, at } => add(package, part, &now, i, list.len(), (text.trim_end(), *at))?
                    .replace(&format!("<?{CHOSEN} {i}?>"), ""),
            };
        }
        results.push((part.to_string(), finish(part, &now, &mut done)?));
    }
    if edges == list.len() {
        return Err(ShapeError::Edge);
    }
    settle(package, results, &mut done);
    Ok(done)
}

/// Puts removed things back. Either all of them come or nothing changes.
pub(crate) fn restore(package: &mut Package, main: &str, list: &[&Gone], starts: &[usize]) -> Result<Done, ShapeError> {
    let mut parts: BTreeMap<&str, Vec<&Gone>> = BTreeMap::new();
    for g in list {
        parts.entry(&g.part).or_default().push(g);
    }
    let mut done = Done { items: vec![], from: BTreeMap::new(), starts: starts.to_vec(), gone: vec![] };
    let mut results = Vec::new();
    for (part, list) in parts {
        let src = package.part_str(part).map_err(|_| ShapeError::Gone)?;
        let pages: Vec<(usize, usize)> =
            if part == main { starts.iter().copied().enumerate().collect() } else { vec![] };
        let mut now = mark(src, &[], &pages)?;
        for (i, gone) in list.into_iter().enumerate() {
            now = back(&now, gone, i)?;
        }
        results.push((part.to_string(), finish(part, &now, &mut done)?));
    }
    settle(package, results, &mut done);
    Ok(done)
}

/// Takes the marks out of a changed part and notes what they say.
fn finish(part: &str, now: &str, done: &mut Done) -> Result<String, ShapeError> {
    let (text, (found, from, begun)) = clean(part, now)?;
    for (page, n) in begun {
        done.starts[page] = n;
    }
    // A changed part that cannot be read would lose the document.
    Tree::read(&text)?;
    done.items.extend(found.into_iter().map(|(_, item)| item));
    done.from.insert(part.to_string(), from);
    Ok(text)
}

fn settle(package: &mut Package, results: Vec<(String, String)>, done: &mut Done) {
    // A page never begins before the one above it.
    for i in 1..done.starts.len() {
        done.starts[i] = done.starts[i].max(done.starts[i - 1]);
    }
    for (part, text) in results {
        package.set(&part, text.into_bytes());
    }
}

/// Whether another chosen thing is the next one in this direction.
fn touch(tree: &Tree, node: usize, other: usize, up: bool) -> bool {
    let Some(other) = thing(tree, other) else { return false };
    let block = |i: usize| if tree.name(i) == "w:drawing" { tree.above(i, "w:p").unwrap_or(i) } else { i };
    let (node, other) = (block(node), block(other));
    let Some(holder) = tree.nodes[node].up.filter(|h| tree.nodes[other].up == Some(*h)) else { return false };
    let all: Vec<usize> = if tree.name(node) == "w:tr" { tree.nodes[holder].kids.clone() } else { tree.blocks(holder) };
    let (Some(a), Some(b)) = (all.iter().position(|&k| k == node), all.iter().position(|&k| k == other)) else {
        return false;
    };
    let between = if up { all.get(b + 1..a) } else { all.get(a + 1..b) };
    between.is_some_and(|list| !list.iter().any(|&k| tree.seen(k) || tree.marks(k).any()))
}

/// Where every paragraph of a part begins, in the order of the document.
pub(crate) fn lines(src: &str) -> Vec<usize> {
    let opens = |k| matches!(k, TokenKind::Open | TokenKind::Empty);
    Scanner::new(src).flatten().filter(|t| t.name == "w:p" && opens(t.kind)).map(|t| t.range.start).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::word_rules;

    const MAIN: &str = "word/document.xml";
    const PAGE: &str = "<w:pageBreakBefore/>";
    const SECTION: &str = "<w:sectPr><w:pgSz w:w=\"1\"/></w:sectPr>";

    fn p(settings: &str, text: &str) -> String {
        format!(
            "<w:p><w:pPr>{settings}<w:jc w:val=\"center\"/></w:pPr>\
             <w:r><w:rPr><w:b/></w:rPr><w:t>{text}</w:t></w:r></w:p>"
        )
    }

    fn anchor(id: usize, x: i32) -> String {
        format!(
            "<w:r><w:drawing><wp:anchor><wp:simplePos x=\"0\" y=\"0\"/>\
             <wp:positionH relativeFrom=\"page\"><wp:posOffset>{x}</wp:posOffset></wp:positionH>\
             <wp:positionV relativeFrom=\"page\"><wp:posOffset>25400</wp:posOffset></wp:positionV>\
             <wp:extent cx=\"9\" cy=\"9\"/><wp:wrapNone/><wp:docPr id=\"{id}\" name=\"Stamp\"/></wp:anchor></w:drawing></w:r>"
        )
    }

    /// `^a` begins a cell joined over several rows, `^` goes on with it.
    fn table(rows: &[&[&str]]) -> String {
        let cell = |t: &&str| match t.strip_prefix('^') {
            Some("") => "<w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>".to_string(),
            Some(t) => format!("<w:tc><w:tcPr><w:vMerge w:val=\"restart\"/></w:tcPr>{}</w:tc>", p("", t)),
            None => format!("<w:tc>{}</w:tc>", p("", t)),
        };
        let row = |r: &&[&str]| format!("<w:tr>{}</w:tr>", r.iter().map(cell).collect::<String>());
        let grid = "<w:gridCol w:w=\"100\"/>".repeat(rows[0].len());
        format!("<w:tbl><w:tblPr/><w:tblGrid>{grid}</w:tblGrid>{}</w:tbl>", rows.iter().map(row).collect::<String>())
    }

    fn package(body: &str) -> Package {
        let mut out = Package::plain(&["x"]);
        let drawing = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
        let xml = format!(
            "<?xml version=\"1.0\"?><w:document xmlns:w=\"{}\" xmlns:wp=\"{drawing}\"><w:body>{body}<w:sectPr/></w:body></w:document>",
            W_NS[0]
        );
        out.set(MAIN, xml.into_bytes());
        out
    }

    fn item(kind: Sort, n: usize) -> Item {
        Item { part: MAIN.into(), kind, n }
    }

    fn xml(package: &Package) -> &str {
        package.part_str(MAIN).unwrap()
    }

    /// The texts in their order. `|`: a page begins or a section ends, `*`: a thing on the sheet, `/`: the end of a row.
    fn shown(package: &Package) -> String {
        let src = &cleaned(xml(package));
        let mut out = String::new();
        let mut text = false;
        for t in Scanner::new(src).flatten() {
            match (t.kind, t.name) {
                (TokenKind::Open, "w:t") => text = true,
                (TokenKind::Close, "w:t") => text = false,
                (TokenKind::Text, _) if text => out.push_str(&src[t.range]),
                (TokenKind::Empty, "w:pageBreakBefore") => out.push_str(" | "),
                (TokenKind::Close, "w:sectPr") => out.push_str(" | "),
                (TokenKind::Open, "wp:anchor") => out.push_str(" * "),
                (TokenKind::Close, "w:tr") => out.push_str(" / "),
                (TokenKind::Close, "w:p") => out.push(' '),
                (TokenKind::Other, _) => assert!(src[t.range].starts_with("<?xml"), "our marks are gone"),
                _ => {}
            }
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn clean_copy(package: &Package) -> Package {
        let mut out = package.clone();
        out.set(MAIN, cleaned(xml(package)).into_bytes());
        out
    }

    fn back_again(package: &mut Package, list: &[&Gone]) -> Done {
        restore(package, MAIN, list, &[0]).unwrap()
    }

    #[test]
    fn removed_things_come_back_in_any_order_and_after_other_changes() {
        let line = format!("<w:p>{}{}<w:r><w:t>B</w:t></w:r></w:p>", anchor(7, 12700), anchor(8, 25400));
        let body = [p("", "A"), line, table(&[&["^a", "1"], &["^", "2"]]), p("", "C"), p("", "D")].concat();
        let start = package(&body);
        let mut doc = package(&body);
        let mut gone: Vec<Gone> = Vec::new();
        // The stamp, the line it hangs on, a row, a line below.
        for x in [item(Sort::Drawing, 0), item(Sort::Paragraph, 1), item(Sort::Row, 0), item(Sort::Paragraph, 4)] {
            let done = act(&mut doc, &[x], Act::Delete { first: gone.len() + 1 }, &[0]).unwrap();
            gone.extend(done.gone);
        }
        assert_eq!(shown(&doc), "A * 2 / D");
        assert_eq!(
            gone.iter().map(|g| (g.id, g.kind, g.away)).collect::<Vec<_>>(),
            [(1, Sort::Drawing, true), (2, Sort::Paragraph, false), (3, Sort::Row, false), (4, Sort::Paragraph, false)]
        );
        let left = doc.clone();
        for order in [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2]] {
            let mut doc = left.clone();
            for i in order {
                let done = back_again(&mut doc, &[&gone[i]]);
                assert_eq!(done.items.len(), 1, "what has come back is chosen");
                word_rules::check(&clean_copy(&doc));
            }
            assert!(removed(xml(&doc)).is_empty());
            assert_eq!(shown(&doc), shown(&start), "{order:?}");
            assert_eq!(xml(&doc).matches("restart").count(), 1);
        }
        // The line above goes down before the stamp and the line come back.
        let mut doc = left;
        act(&mut doc, &[item(Sort::Paragraph, 0)], Act::Down, &[0]).unwrap();
        back_again(&mut doc, &[&gone[0], &gone[1]]);
        assert_eq!(shown(&doc).matches('*').count(), 2);
        assert_eq!(restore(&mut doc, MAIN, &[&gone[0]], &[0]).err(), Some(ShapeError::Gone), "only once");
    }

    #[test]
    fn a_line_for_a_stamp_is_written_at_its_place_and_taken_out_again() {
        let body = [p("", "A"), table(&[&["1", "2"]]), p("", "B"), p(PAGE, "C")].concat();
        let mut doc = package(&body);
        // Beside a cell, beside a line, two at the same place.
        let marked = mark_stamps(xml(&doc), &[(0, 2), (1, 3), (2, 3)]).unwrap();
        doc.set(MAIN, marked.clone().into_bytes());
        assert_eq!(stamps(&marked), (vec![0, 1, 2], vec![]));
        let words = |t: &str| -> Vec<(usize, String)> { (0..3).map(|n| (n, format!("[{t}{n}]"))).collect() };
        let done = write_stamps(&mut doc, MAIN, &words("s"), &[0, 4]).unwrap();
        assert_eq!(shown(&doc), "A 1 2 / [s0] B [s1] [s2] | C");
        assert_eq!((done.items.len(), done.starts), (3, vec![0, 7]));
        word_rules::check(&clean_copy(&doc));
        assert!(!cleaned(xml(&doc)).contains("sh-"));
        // It moves like any line and still knows what it is.
        act(&mut doc, &[item(Sort::Paragraph, 3)], Act::Up, &[0]).unwrap();
        assert_eq!(shown(&doc), "A [s0] 1 2 / B [s1] [s2] | C");
        assert_eq!(stamps(xml(&doc)).1.iter().map(|x| x.0).collect::<Vec<_>>(), [0, 1, 2]);
        clear_stamps(&mut doc, MAIN, &[2, 0], &[0]).unwrap();
        assert_eq!(shown(&doc), "A 1 2 / B [s1] | C");
        clear_stamps(&mut doc, MAIN, &[1], &[0]).unwrap();
        assert_eq!((shown(&doc).as_str(), stamps(xml(&doc)).0.len()), ("A 1 2 / B | C", 3));
        write_stamps(&mut doc, MAIN, &words("t")[1..2], &[0]).unwrap();
        assert_eq!(shown(&doc), "A 1 2 / B [t1] | C");
    }

    #[test]
    fn a_thing_removed_from_a_removed_table_waits_for_it() {
        let mut doc = package(&[p("", "A"), table(&[&["1", "2"], &["3", "4"]]), p("", "B")].concat());
        let first = act(&mut doc, &[item(Sort::Paragraph, 2)], Act::Delete { first: 1 }, &[0]).unwrap().gone;
        let second = act(&mut doc, &[item(Sort::Table, 0)], Act::Delete { first: 2 }, &[0]).unwrap().gone;
        assert_eq!((shown(&doc).as_str(), removed(xml(&doc))), ("A B", vec![2]));
        back_again(&mut doc, &[&second[0]]);
        assert_eq!((shown(&doc).as_str(), removed(xml(&doc))), ("A 1 / 3 4 / B", vec![1]));
        back_again(&mut doc, &[&first[0]]);
        assert_eq!(shown(&doc), "A 1 2 / 3 4 / B");
    }

    fn act(package: &mut Package, items: &[Item], act: Act, starts: &[usize]) -> Result<Done, ShapeError> {
        change(package, MAIN, items, &act, starts)
    }

    #[test]
    fn a_step_goes_over_the_border_of_a_page_and_the_border_stays() {
        let body = [p("", "A"), p("", "B"), p(PAGE, "C"), p("", "D")].concat();
        let mut doc = package(&body);
        let done = act(&mut doc, &[item(Sort::Paragraph, 2)], Act::Down, &[0, 2]).unwrap();
        assert_eq!(shown(&doc), "A B | D C", "the first line of a page goes down, the page begins where it began");
        assert_eq!(done.starts, [0, 2]);
        assert_eq!(done.from[MAIN], [Some(0), Some(1), None, Some(3), Some(2)]);

        let mut doc = package(&body);
        let done = act(&mut doc, &[item(Sort::Paragraph, 1)], Act::Down, &[0, 2]).unwrap();
        assert_eq!((shown(&doc).as_str(), &done.starts[..]), ("A | B C D", &[0, 1][..]));
        let done = act(&mut doc, &done.items, Act::Up, &done.starts).unwrap();
        assert_eq!((shown(&doc).as_str(), &done.starts[..]), ("A B | C D", &[0, 2][..]));
        let done = act(&mut doc, &done.items, Act::Up, &done.starts).unwrap();
        assert_eq!(shown(&doc), "B A | C D");
        assert_eq!(act(&mut doc, &done.items, Act::Up, &[0, 2]).err(), Some(ShapeError::Edge));
        assert_eq!(shown(&doc), "B A | C D");
    }

    #[test]
    fn a_section_keeps_its_end() {
        let end = format!("<w:p><w:pPr>{SECTION}</w:pPr><w:r><w:t>B</w:t></w:r></w:p>");
        let body = [p("", "A"), end, p("", "C")].concat();
        let mut doc = package(&body);
        act(&mut doc, &[item(Sort::Paragraph, 0)], Act::Down, &[0, 2]).unwrap();
        assert_eq!(shown(&doc), "B A | C");
        let mut doc = package(&body);
        let done = act(&mut doc, &[item(Sort::Paragraph, 2)], Act::Up, &[0, 2]).unwrap();
        assert_eq!((shown(&doc).as_str(), &done.starts[..]), ("A B C |", &[0, 4][..]));
        let mut doc = package(&body);
        act(&mut doc, &[item(Sort::Paragraph, 1)], Act::Delete { first: 1 }, &[0, 2]).unwrap();
        assert_eq!(shown(&doc), "A | C");
    }

    #[test]
    fn what_goes_takes_nothing_else_along() {
        let line = format!("<w:p>{}<w:r><w:t>B</w:t></w:r></w:p>", anchor(7, 12700));
        let body = [p("", "A"), line, table(&[&["1", "2"], &["3", "4"]]), p("", "C"), table(&[&["5"]])].concat();
        let mut doc = package(&body);
        act(&mut doc, &[item(Sort::Paragraph, 1)], Act::Delete { first: 1 }, &[0]).unwrap();
        assert_eq!(shown(&doc), "A * 1 2 / 3 4 / C 5 /", "the stamp on the sheet stays");
        // The tables must not touch, a cell keeps a paragraph, the last row goes with its table.
        act(&mut doc, &[item(Sort::Paragraph, 6), item(Sort::Paragraph, 2)], Act::Delete { first: 1 }, &[0]).unwrap();
        assert_eq!(shown(&doc), "A * 2 / 3 4 / 5 /");
        assert!(!xml(&doc).contains("</w:tbl><w:tbl>") && !xml(&doc).contains("<w:tc></w:tc>"));
        act(&mut doc, &[item(Sort::Row, 2)], Act::Delete { first: 1 }, &[0]).unwrap();
        assert_eq!(xml(&doc).matches("<w:tbl>").count(), 1);
        act(&mut doc, &[item(Sort::Drawing, 0)], Act::Delete { first: 1 }, &[0]).unwrap();
        assert!(!xml(&doc).contains("wp:anchor"));
        assert_eq!(
            act(&mut doc, &[item(Sort::Drawing, 0)], Act::Delete { first: 1 }, &[0]).err(),
            Some(ShapeError::Gone)
        );
    }

    #[test]
    fn rows_move_and_joined_cells_stay_whole() {
        let mut doc = package(&table(&[&["1"], &["2"], &["3"]]));
        let done = act(&mut doc, &[item(Sort::Row, 1), item(Sort::Row, 2)], Act::Up, &[0]).unwrap();
        assert_eq!(shown(&doc), "2 / 3 / 1 /");
        assert_eq!(done.items, [item(Sort::Row, 0), item(Sort::Row, 1)]);
        // They stand at the edge together and must not change places.
        assert_eq!(act(&mut doc, &done.items, Act::Up, &[0]).err(), Some(ShapeError::Edge));
        assert_eq!(shown(&doc), "2 / 3 / 1 /");
        let mut doc = package(&table(&[&["^a", "1"], &["^", "2"], &["^", "3"]]));
        assert_eq!(act(&mut doc, &[item(Sort::Row, 1)], Act::Up, &[0]).err(), Some(ShapeError::Joined));
        act(&mut doc, &[item(Sort::Row, 0)], Act::Delete { first: 1 }, &[0]).unwrap();
        assert_eq!((xml(&doc).matches("restart").count(), xml(&doc).matches("<w:vMerge/>").count()), (1, 1));
    }

    #[test]
    fn things_on_the_sheet_move_and_nothing_else_changes() {
        let mut doc = package(&format!("{}<w:p>{}{}</w:p>", p("", "A"), anchor(1, 12700), anchor(2, 0)));
        let old = xml(&doc).to_string();
        let done = act(&mut doc, &[item(Sort::Drawing, 1)], Act::Move { dx: 2.0, dy: -1.0 }, &[0]).unwrap();
        assert_eq!(done.items, [item(Sort::Drawing, 1)]);
        let place = |x: u32, y: u32| {
            format!(">{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{y}<")
        };
        assert!(old.contains(&place(0, 25400)));
        assert_eq!(xml(&doc), old.replace(&place(0, 25400), &place(25400, 12700)));
        let text = act(&mut doc, &[item(Sort::Paragraph, 0)], Act::Move { dx: 1.0, dy: 1.0 }, &[0]);
        assert_eq!(text.err(), Some(ShapeError::Refused));
    }

    #[test]
    fn an_added_text_looks_like_its_neighbour() {
        let mut doc = package(&[p(PAGE, "A"), table(&[&["1"]]), p("", "B")].concat());
        let add = |text: &str, at| Act::Add { text: text.into(), at };
        let done = act(&mut doc, &[item(Sort::Paragraph, 0)], add("x&y\nz", None), &[0]).unwrap();
        assert_eq!(shown(&doc), "| A x&amp;y z 1 / B");
        assert_eq!(done.items, [item(Sort::Paragraph, 1)]);
        assert_eq!(xml(&doc).matches("<w:b/>").count(), 5, "as bold as the line above");
        act(&mut doc, &[item(Sort::Row, 0)], add("t", None), &[0]).unwrap();
        assert_eq!(shown(&doc), "| A x&amp;y z 1 / t B");
        assert_eq!(act(&mut doc, &[item(Sort::Row, 0)], add(" \n", None), &[0]).err(), Some(ShapeError::Gone));

        // Beside a stamp: a box of its own, with a number that nothing else has.
        let mut doc = package(&format!("<w:p>{}</w:p>{}", anchor(41, 0), p("", "A")));
        let done = act(&mut doc, &[item(Sort::Drawing, 0)], add("new", Some([10.0, 20.0, 100.0])), &[0]).unwrap();
        assert_eq!(done.items, [item(Sort::Drawing, 1)]);
        assert!(xml(&doc).contains("<wp:docPr id=\"42\"") && xml(&doc).contains("<wp:posOffset>254000</wp:posOffset>"));
        assert!(doc.paragraphs().unwrap().iter().any(|p| p.text == "new"));
        act(&mut doc, &done.items, Act::Move { dx: 1.0, dy: 0.0 }, &[0]).unwrap();
        act(&mut doc, &done.items, Act::Delete { first: 1 }, &[0]).unwrap();
        assert!(!xml(&doc).contains("AlternateContent"));
    }

    fn whole(src: &str, at: usize) -> String {
        let t = Tree::read(src).unwrap();
        let i = (0..t.nodes.len()).find(|&i| t.nodes[i].whole.start == at).unwrap();
        t.whole(i).to_string()
    }

    /// Every action on every thing of a rich document: the file stays one that Word opens, and whatever was not touched
    /// is the same byte for byte.
    #[test]
    fn everything_untouched_stays_byte_for_byte() {
        let stamp = |t: &str| format!("<w:p>{}<w:r><w:t>{t}</w:t></w:r></w:p>", anchor(t.len(), 5));
        let body = [
            p("", "one"),
            stamp("two"),
            table(&[&["^a", "b"], &["^", "c"], &["d", "e"]]),
            husk(false, "", ""),
            table(&[&["f"], &["g"]]),
            p(PAGE, "three"),
            format!("<w:p><w:pPr>{SECTION}</w:pPr></w:p>"),
            stamp("a stamp"),
            p("", "five"),
        ]
        .concat();
        let start = package(&body);
        let src = xml(&start);
        let old = lines(src);
        let count = |tag: &str| Tree::read(src).unwrap().nodes.iter().filter(|n| n.name == tag).count();
        let new = Act::Add { text: "new".into(), at: None };
        let acts = [Act::Delete { first: 1 }, Act::Up, Act::Down, Act::Move { dx: 3.0, dy: 3.0 }, new];
        let mut tried = 0;
        for kind in [Sort::Paragraph, Sort::Table, Sort::Row, Sort::Drawing] {
            for (n, what) in (0..count(kind.tag())).flat_map(|n| acts.iter().map(move |a| (n, a))) {
                let why = format!("{kind:?} {n} {what:?}");
                let mut doc = package(&body);
                let Ok(done) = act(&mut doc, &[item(kind, n)], what.clone(), &[0, 11, 13]) else {
                    assert_eq!(xml(&doc), src, "refused, so nothing has changed");
                    continue;
                };
                tried += 1;
                let now = xml(&doc);
                let places = lines(now);
                let from = &done.from[MAIN];
                assert_eq!(from.len(), places.len(), "{why}");
                let pairs = from.iter().zip(&places).filter_map(|(f, at)| Some(((*f)?, *at)));
                let changed = pairs.filter(|(f, at)| whole(now, *at) != whole(src, old[*f])).count();
                assert!(changed <= 2, "{why}: {now}");
                let gone = (0..old.len()).filter(|o| !from.contains(&Some(*o))).count();
                assert!(matches!(what, Act::Delete { .. }) || gone == 0, "{why}");
                assert_eq!((now.matches("pgSz").count(), now.matches("pageBreakBefore").count()), (1, 1), "{why}");
                assert!(done.starts.is_sorted(), "{why}");
                word_rules::check(&clean_copy(&doc));
                if done.gone.is_empty() {
                    continue;
                }
                // And back, also after a restart.
                let kept: Vec<Gone> = serde_json::from_str(&serde_json::to_string(&done.gone).unwrap()).unwrap();
                assert_eq!(removed(now), [1], "{why}");
                restore(&mut doc, MAIN, &kept.iter().collect::<Vec<_>>(), &done.starts).unwrap();
                assert_eq!(shown(&doc), shown(&start), "{why}");
                assert!(removed(xml(&doc)).is_empty() && xml(&doc).matches("restart").count() == 1, "{why}");
                word_rules::check(&doc);
            }
        }
        assert!(tried > 60, "{tried}");
    }

    /// Real documents of the program: whatever is done with whatever thing in them, Word can open the result.
    /// `SHAPE_DOCS` is a list of files, separated by commas.
    #[test]
    #[ignore = "measurement"]
    fn every_thing_of_a_document() {
        for file in std::env::var("SHAPE_DOCS").unwrap().split(',') {
            let whole = Package::read(&std::fs::read(file).unwrap()).unwrap();
            let src = xml(&whole).to_string();
            let count = |names: &[&str]| {
                let opens = |k| matches!(k, TokenKind::Open | TokenKind::Empty);
                Scanner::new(&src).flatten().filter(|t| opens(t.kind) && names.contains(&t.name)).count()
            };
            let kinds = [
                (Sort::Paragraph, count(&["w:p"])),
                (Sort::Table, count(&["w:tbl"])),
                (Sort::Row, count(&["w:tr"])),
                (Sort::Drawing, count(&["w:drawing"])),
            ];
            for (kind, all) in kinds {
                let mut tally: BTreeMap<String, usize> = BTreeMap::new();
                for n in (0..all).step_by(all / 40 + 1) {
                    let add = Act::Add { text: "x".into(), at: None };
                    let acts = [
                        ("delete", Act::Delete { first: 1 }),
                        ("up", Act::Up),
                        ("down", Act::Down),
                        ("add", add),
                        ("move", Act::Move { dx: 3.0, dy: 3.0 }),
                    ];
                    for (name, act) in acts {
                        let mut p = whole.clone();
                        let result = match change(&mut p, MAIN, &[item(kind, n)], &act, &[0]) {
                            Ok(_) => {
                                word_rules::check(&clean_copy(&p));
                                "done".to_string()
                            }
                            Err(e) => format!("{e:?}"),
                        };
                        *tally.entry(format!("{name} {result}")).or_default() += 1;
                    }
                }
                println!("{kind:?} of {all}: {tally:?}");
            }
        }
    }
}
