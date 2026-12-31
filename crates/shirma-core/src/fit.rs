//! Puts a translated paragraph into the runs of the original one, so that the counterparts of bold words are bold.
//!
//! The formatting follows the words, not their position. What the translator kept (runs, bold, links) is used first,
//! then the hidden data and the numbers, whose places are known on both sides, and only then the position.

use crate::docx::{Dressed, Paragraph, Segment};
use crate::hide::Replacement;
use crate::xml::{self, Scanner, TokenKind};
use std::collections::BTreeSet;
use std::ops::Range;

/// Visible text of a finished translation with the marks that help to dress it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Flow {
    pub text: String,
    /// How the translator's runs look; the same order as the text.
    looks: Vec<(Range<usize>, Look)>,
    /// Where the hidden data came back: the place and the number of the replacement.
    spots: Vec<(Range<usize>, usize)>,
    /// Runs deleted with tracked changes.
    deleted: Vec<String>,
}

/// Everything about a run that a reader can see, one word for each property.
type Look = BTreeSet<String>;

const TOGGLES: [&str; 9] = ["b", "i", "u", "strike", "dstrike", "caps", "smallCaps", "vertAlign", "vanish"];

impl Flow {
    /// `edits` holds the places in the paragraph received, the new text and the number of the replacement.
    /// Segments from `echoes` are left out.
    pub fn new(p: &Paragraph, edits: &[(Range<usize>, String, usize)], echoes: &[usize]) -> Self {
        let mut out = Self::default();
        for (n, s) in p.segments.iter().enumerate() {
            let mut new = String::new();
            let mut spots = Vec::new();
            let mut pos = s.text.start;
            for (r, text, index) in edits.iter().filter(|(r, ..)| r.start < s.text.end && s.text.start < r.end) {
                if r.start >= s.text.start {
                    new.push_str(&p.text[pos..r.start]);
                    spots.push((new.len()..new.len() + text.len(), *index));
                    new.push_str(text);
                }
                pos = r.end.min(s.text.end);
            }
            new.push_str(&p.text[pos..s.text.end]);
            if s.is_code() || echoes.contains(&n) {
                continue;
            }
            if s.deleted {
                out.deleted.push(new);
                continue;
            }
            let from = out.text.len();
            out.text.push_str(&new);
            for (r, i) in spots {
                let r = r.start + from..r.end + from;
                // Words of one name are found one by one.
                match out.spots.last_mut() {
                    Some((last, k))
                        if *k == i
                            && out.text.get(last.end..r.start).is_some_and(|t| !t.contains(char::is_alphanumeric)) =>
                    {
                        last.end = r.end;
                    }
                    _ => out.spots.push((r, i)),
                }
            }
            if !new.trim().is_empty() {
                out.looks.push((from..out.text.len(), look(s)));
            }
        }
        out
    }

    pub fn join(list: Vec<Self>, between: &str) -> Self {
        let mut out = Self::default();
        for (n, f) in list.into_iter().enumerate() {
            if n > 0 {
                out.text.push_str(between);
            }
            let from = out.text.len();
            let shift = |r: Range<usize>| r.start + from..r.end + from;
            out.text.push_str(&f.text);
            out.looks.extend(f.looks.into_iter().map(|(r, l)| (shift(r), l)));
            out.spots.extend(f.spots.into_iter().map(|(r, i)| (shift(r), i)));
            out.deleted.extend(f.deleted);
        }
        out
    }

    pub fn slice(&self, range: Range<usize>) -> Self {
        let text = &self.text[range.clone()];
        let start = range.start + text.len() - text.trim_start().len();
        let end = start + text.trim().len();
        let cut = |r: &Range<usize>| r.start.clamp(start, end) - start..r.end.clamp(start, end) - start;
        Self {
            text: self.text[start..end].to_string(),
            looks: self.looks.iter().map(|(r, l)| (cut(r), l.clone())).filter(|(r, _)| !r.is_empty()).collect(),
            spots: self.spots.iter().map(|(r, i)| (cut(r), *i)).filter(|(r, _)| !r.is_empty()).collect(),
            deleted: vec![],
        }
    }

    /// Cuts the text between paragraphs that the translator has merged. `None`: no place looks like a border.
    pub fn divide(&self, targets: &[Target], anywhere: bool) -> Option<Vec<Self>> {
        let cuts = cuts(self, 0..self.text.len(), targets);
        let mut from = 0;
        let border = |(n, c): (usize, usize)| {
            let (end, next) = (self.text[..c].trim_end(), self.text[c..].trim_start());
            let gap = &self.text[end.len()..self.text.len() - next.len()];
            // A title or a line of a form joined with the text after it: the original has no mark there either, but the
            // length, the start of the next one and the data inside say so.
            let own = targets[n].text.trim();
            let (wanted, long) = (own.chars().count(), end.get(from..).map_or(0, |t| t.trim().chars().count()));
            let start = |t: &str| {
                let first = t.trim_start().chars().next();
                (first.is_some_and(char::is_uppercase), first.filter(|c| !c.is_alphabetic()).map(char::is_numeric))
            };
            let holds = |i: &usize| self.spots.iter().any(|(r, k)| k == i && from <= r.start && r.end <= c);
            // «…, account | BY86…»: the next one starts with data, but in the original there are words around the data.
            let words = |t: &str| t.split_whitespace().count();
            let at = self.text.len() - next.len();
            let torn = self
                .spots
                .iter()
                .any(|(r, _)| r.start == at && words(&targets[n + 1].text) > words(&self.text[r.clone()]));
            let title = !own.ends_with(|c: char| is_mark(Some(c)))
                && long.abs_diff(wanted) <= 4 + wanted / 4
                && !start(next).eq(&(false, None))
                && start(next) == start(&targets[n + 1].text)
                && targets[n].hidden.iter().all(holds)
                && !torn;
            from = c;
            title || gap.contains(['\t', '\n']) || gap.len() > 1 || end.ends_with(['.', ':', ';', '!', '?', '|', '…'])
        };
        if !cuts.iter().copied().enumerate().all(border) && !anywhere {
            return None;
        }
        let edges: Vec<usize> = std::iter::once(0).chain(cuts).chain([self.text.len()]).collect();
        Some(edges.windows(2).map(|w| self.slice(w[0]..w[1])).collect())
    }
}

/// How a run looks, with the marks of a link, a field and a tracked change.
fn look(s: &Segment) -> Look {
    let mut out = Look::new();
    let properties = s.format.trim_start_matches(|c: char| c.is_ascii_digit());
    for t in Scanner::new(properties).flatten() {
        let name = t.name.rsplit(':').next().unwrap_or("");
        if name == "rPrChange" {
            break;
        }
        if !matches!(t.kind, TokenKind::Open | TokenKind::Empty) {
            continue;
        }
        let attributes = xml::attributes(properties, t.range);
        let value = |key: &str| {
            let hit = attributes.iter().find(|(k, _)| k.rsplit(':').next() == Some(key));
            hit.map(|(_, r)| &properties[r.clone()])
        };
        let word = match name {
            "rFonts" => value("ascii").or(value("hAnsi")).or(value("asciiTheme")).map(|f| format!("font {f}")),
            "shd" => value("fill").filter(|f| *f != "auto").map(|f| format!("shd {f}")),
            "color" | "highlight" => {
                value("val").filter(|v| !matches!(*v, "auto" | "none" | "000000")).map(|v| format!("{name} {v}"))
            }
            "sz" => value("val").map(|v| format!("sz {v}")),
            // The names of styles are changed before the file is sent.
            "rStyle" => Some("style".to_string()),
            "u" | "vertAlign" => value("val").filter(|v| !matches!(*v, "none" | "baseline")).map(|v| match name {
                "u" => "u".to_string(),
                _ => format!("vertAlign {v}"),
            }),
            n if TOGGLES.contains(&n) => {
                (!matches!(value("val"), Some("0" | "false" | "off"))).then(|| name.to_string())
            }
            _ => None,
        };
        out.extend(word);
    }
    out.extend(s.link.then(|| "link".to_string()));
    out.extend(s.result.then(|| "field".to_string()));
    out.extend(s.is_tracked().then(|| "tracked".to_string()));
    out
}

/// A property that is told apart even when fonts and sizes of the whole paragraph are different.
fn strong(word: &str) -> bool {
    TOGGLES.contains(&word.split(' ').next().unwrap_or("")) || matches!(word, "link" | "field" | "tracked")
}

/// A stretch of the original: a paragraph, a part between tabs or a run.
pub(crate) struct Target {
    /// Its text with mocks.
    pub text: String,
    /// Replacements that stand in it.
    pub hidden: Vec<usize>,
}

/// Neighbouring runs of the original that look the same.
struct Group {
    segments: Vec<usize>,
    range: Range<usize>,
    target: Target,
    look: Look,
    /// A page number or another field without words: Word counts it, the translation does not change it.
    counted: bool,
}

fn word(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

/// A place cuts a word only where the original does.
fn like_edges(text: &str, r: &Range<usize>, source: &str, own: &Range<usize>) -> bool {
    (is_edge(text, r.start) || !is_edge(source, own.start)) && (is_edge(text, r.end) || !is_edge(source, own.end))
}

/// Not in the middle of a word.
fn is_edge(text: &str, at: usize) -> bool {
    !(word(text[..at].chars().next_back()) && word(text[at..].chars().next()))
}

fn words(text: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, w) in text.split_whitespace().map(|w| (w.as_ptr() as usize - text.as_ptr() as usize, w)) {
        out.push(i..i + w.len());
    }
    out
}

const MARKS: [char; 15] = [':', '.', ',', ';', ')', '»', '"', '”', '“', '«', '(', '’', '—', '–', '/'];

/// Different quotation marks are one sign.
fn sign(c: Option<char>) -> Option<char> {
    c.map(|c| match c {
        '»' | '”' | '“' | '«' | '„' | '\'' | '’' => '"',
        '–' | '-' => '—',
        c => c,
    })
}

fn is_mark(c: Option<char>) -> bool {
    c.is_some_and(|c| MARKS.contains(&c))
}

/// Borders between the targets in a stretch of the text.
fn cuts(flow: &Flow, range: Range<usize>, targets: &[Target]) -> Vec<usize> {
    let text = &flow.text;
    let size = |t: &Target| t.text.trim().len().max(1) as f32;
    let place = |t: &Target| -> Vec<Range<usize>> {
        let own =
            |(r, i): &&(Range<usize>, usize)| range.start <= r.start && r.end <= range.end && t.hidden.contains(i);
        flow.spots.iter().filter(own).map(|(r, _)| r.clone()).collect()
    };
    let mut out = Vec::new();
    let mut from = range.start;
    for n in 1..targets.len() {
        let low = targets[..n].iter().flat_map(place).map(|r| r.end).max().unwrap_or(from).max(from);
        let high = targets[n..].iter().flat_map(place).map(|r| r.start).min().unwrap_or(range.end);
        let (low, high) = if low <= high { (low, high) } else { (from, range.end) };
        let part = size(&targets[n - 1]) / targets[n - 1..].iter().map(size).sum::<f32>();
        let want = (from + ((range.end - from) as f32 * part) as usize).clamp(low, high);
        let before = targets[n - 1].text.trim_end().chars().next_back();
        let after = targets[n].text.trim_start().chars().next();
        // A number that starts the next part says exactly where it is: «2.», «450».
        let head: String = targets[n].text.trim_start().chars().take_while(char::is_ascii_digit).collect();
        let window = (range.len() as f32 / 3.0).max(12.0);
        let cost = |at: usize| {
            let (left, right) = (text[..at].trim_end(), text[at..].trim_start());
            let gap = &text[left.len()..text.len() - right.len()];
            let mut cost = at.abs_diff(want) as f32;
            if is_mark(before) && sign(before) != sign(left.chars().next_back()) {
                cost += window;
            }
            if gap.contains(['\t', '\n']) || gap.len() > 1 {
                cost -= window * 2.0;
            }
            if !head.is_empty() && right.starts_with(&head) && !word(right[head.len()..].chars().next()) {
                cost -= window * 2.0;
            }
            if after.is_some_and(char::is_uppercase) && !right.chars().next().is_some_and(char::is_uppercase) {
                cost += 6.0;
            }
            // Spaces go to the same side as in the original.
            let spaces = (targets[n - 1].text.ends_with(' ') != text[..at].ends_with(' ')) as u8
                + (targets[n].text.starts_with(' ') != text[at..].starts_with(' ')) as u8;
            cost + f32::from(spaces) * 0.3
        };
        let edges = text[low..high].char_indices().map(|(i, _)| i + low).chain([high]);
        let best = edges.filter(|i| is_edge(text, *i)).min_by(|a, b| cost(*a).total_cmp(&cost(*b)));
        from = best.unwrap_or(want.max(from));
        while !text.is_char_boundary(from) {
            from += 1;
        }
        out.push(from);
    }
    out
}

/// New text for the segments of the paragraph. `hidden` holds its replacements with their numbers. `lost` gets the
/// links and insertions that the translation does not have: their original text stays.
pub(crate) fn fit(
    p: &Paragraph,
    hidden: &[(usize, &Replacement)],
    all: &[Replacement],
    flow: &Flow,
    lost: &mut Vec<String>,
) -> Dressed {
    let mut out = Dressed::new();
    let deleted: Vec<usize> = (0..p.segments.len()).filter(|i| p.segments[*i].deleted && !fixed(p, *i)).collect();
    if deleted.len() == flow.deleted.len() {
        out.extend(deleted.iter().zip(&flow.deleted).map(|(i, t)| (*i, vec![(t.clone(), *i)])));
    }
    let shown: Vec<usize> = (0..p.segments.len()).filter(|i| visible(&p.segments[*i])).collect();
    let now: String = shown.iter().map(|i| &p.text[p.segments[*i].text.clone()]).collect();
    if now == flow.text {
        return out;
    }
    let mut flow = flow.clone();
    own_numbers(hidden, all, &mut flow);
    // Tabs and line breaks split a paragraph into fields; they must not change, so the text is split the same way.
    let mut fields: Vec<Vec<Group>> = vec![Vec::new()];
    for i in shown {
        let s = &p.segments[i];
        if s.is_fixed() {
            fields.push(Vec::new());
        } else if !s.text.is_empty() {
            add(fields.last_mut().expect("there is at least one field"), p, hidden, i);
        }
    }
    let parts: Vec<Range<usize>> = {
        let mut from = 0;
        let mut list = Vec::new();
        for (i, _) in flow.text.match_indices(['\t', '\n']) {
            list.push(from..i);
            from = i + 1;
        }
        list.push(from..flow.text.len());
        list
    };
    let mut stray: Vec<(usize, String)> = Vec::new();
    // Text that went into a mock standing before it: «ПРИСТАНИ<break>И ПЕРЕПРАВЫ».
    let tail = |g: &Group| {
        g.target.text.trim().is_empty() && !g.target.hidden.is_empty() && !p.text[g.range.clone()].trim().is_empty()
    };
    for (f, q) in pair(&fields, &parts, &flow.text) {
        if q.is_empty() {
            for g in fields[f].iter().flat_map(|f| f.iter().filter(|g| !g.counted && !g.target.text.trim().is_empty()))
            {
                empty(&mut out, g);
            }
            continue;
        }
        let range = parts[q.start].start..parts[q.end - 1].end;
        // Tabs that the original does not have become spaces.
        let inner = flow.text[range.clone()].replace(['\t', '\n'], " ");
        flow.text.replace_range(range.clone(), &inner);
        // The second line of a title has its own part only when the title came back with its line break.
        let own = fields.len() == parts.len();
        let filled: Vec<&Vec<Group>> = fields[f.clone()]
            .iter()
            .filter(|f| f.iter().any(|g| !g.target.text.trim().is_empty() || own && tail(g)))
            .collect();
        match filled.as_slice() {
            [] if inner.trim().is_empty() => {}
            [] => stray.push((f.start, inner)),
            [one] if one.iter().all(|g| g.target.text.trim().is_empty()) => {
                // Nothing but the second line of a title: its text goes to its first run.
                for (n, g) in one.iter().filter(|g| tail(g)).enumerate() {
                    empty(&mut out, g);
                    if n == 0 {
                        out.retain(|(i, _)| *i != g.segments[0]);
                        out.push((g.segments[0], vec![(inner.clone(), g.segments[0])]));
                    }
                }
            }
            [one] => dress(p, one, hidden, &flow, range, &mut out, lost),
            many => {
                let targets: Vec<Target> = many.iter().map(|f| whole(f)).collect();
                let cuts = cuts(&flow, range.clone(), &targets);
                let edges: Vec<usize> = std::iter::once(range.start).chain(cuts).chain([range.end]).collect();
                for (field, w) in many.iter().zip(edges.windows(2)) {
                    dress(p, field, hidden, &flow, trimmed(&flow.text, w[0]..w[1]), &mut out, lost);
                }
            }
        }
    }
    // Such text must not stay next to the whole title.
    for g in fields.iter().flatten().filter(|g| tail(g)) {
        if !g.segments.iter().any(|i| out.iter().any(|(n, _)| n == i)) {
            empty(&mut out, g);
        }
    }
    // The text must not be lost even if the original has only blanks in its place: it joins the nearest words.
    let solid = |f: usize| fields[f].iter().filter(|g| !g.target.text.trim().is_empty());
    for (f, text) in stray {
        let before = (0..f).rev().find_map(|f| solid(f).next_back());
        let after = (f..fields.len()).find_map(|f| solid(f).next());
        let Some(g) = before.or(after).or(fields.iter().flatten().next()) else { continue };
        let written = out.iter().position(|(n, pieces)| g.segments.contains(n) && !pieces.is_empty());
        let at = written.or_else(|| out.iter().position(|(n, _)| *n == g.segments[0])).unwrap_or_else(|| {
            out.extend(g.segments.iter().map(|i| (*i, vec![(p.text[p.segments[*i].text.clone()].to_string(), *i)])));
            out.len() - g.segments.len()
        });
        let (i, pieces) = &mut out[at];
        let blank = pieces.iter().all(|(t, _)| t.trim().is_empty());
        let gap = if blank { "" } else { " " };
        if before.is_none() && !blank {
            pieces.insert(0, (format!("{text}{gap}"), *i));
        } else {
            pieces.push((format!("{gap}{text}"), *i));
        }
    }
    out
}

fn trimmed(text: &str, r: Range<usize>) -> Range<usize> {
    let part = &text[r.clone()];
    let start = r.start + part.len() - part.trim_start().len();
    start..start + part.trim().len()
}

fn fixed(p: &Paragraph, i: usize) -> bool {
    p.segments[i].is_fixed()
}

pub(crate) fn visible(s: &Segment) -> bool {
    !s.is_code() && !s.deleted
}

fn whole(field: &[Group]) -> Target {
    Target {
        text: field.iter().map(|g| g.target.text.as_str()).collect(),
        hidden: field.iter().flat_map(|g| g.target.hidden.iter().copied()).collect(),
    }
}

fn empty(out: &mut Dressed, g: &Group) {
    out.extend(g.segments.iter().map(|i| (*i, vec![])));
}

/// The same data may be hidden in many places and found under the number of another one.
fn own_numbers(hidden: &[(usize, &Replacement)], all: &[Replacement], flow: &mut Flow) {
    let mut free: Vec<usize> = hidden.iter().map(|(i, _)| *i).collect();
    flow.spots.sort_by_key(|(r, _)| r.start);
    for (_, i) in &mut flow.spots {
        // An edit without a number belongs to no value.
        let Some(r) = all.get(*i) else { continue };
        let same = |j: &usize| all[*j].kind == r.kind && all[*j].original == r.original;
        let own = free.iter().position(|j| j == i).or_else(|| free.iter().position(same));
        if let Some(n) = own {
            *i = free.remove(n);
        }
    }
}

/// Links, fields and insertions that a script did not see: they are still in the old language next to the translation
/// of the whole paragraph. `old` holds such pieces of the original.
pub(crate) fn echoes(p: &Paragraph, old: &BTreeSet<String>, foreign: impl Fn(&str) -> bool) -> Vec<usize> {
    let special = |s: &Segment| !s.is_code() && !s.deleted && (s.link || s.result || s.is_tracked());
    let text = |s: &Segment| &p.text[s.text.clone()];
    let list: Vec<usize> = (0..p.segments.len())
        .filter(|i| special(&p.segments[*i]) && foreign(text(&p.segments[*i])) && old.contains(text(&p.segments[*i])))
        .collect();
    let mut rest = p.segments.iter().enumerate().filter(|(i, s)| visible(s) && !list.contains(i));
    // A paragraph that is not translated at all stays as it is.
    if rest.any(|(_, s)| text(s).contains(char::is_alphabetic) && !foreign(text(s))) { list } else { vec![] }
}

/// The pieces `echoes` looks for.
pub(crate) fn special_texts(p: &Paragraph, hidden: &[(usize, &Replacement)]) -> Vec<String> {
    let special = |i: &usize| {
        let s = &p.segments[*i];
        !s.is_code() && !s.deleted && (s.link || s.result || s.is_tracked())
    };
    (0..p.segments.len()).filter(special).map(|i| masked(p, hidden, i).0).collect()
}

/// Text of a paragraph as a reader sees it, with mocks; deleted text only if there is no other.
pub(crate) fn seen(p: &Paragraph, hidden: &[(usize, &Replacement)], echoes: &[usize]) -> String {
    let text = |deleted: bool| -> String {
        let shown = (0..p.segments.len())
            .filter(|i| !p.segments[*i].is_code() && p.segments[*i].deleted == deleted && !echoes.contains(i));
        shown.map(|i| masked(p, hidden, i).0).collect()
    };
    let out = text(false);
    if out.trim().is_empty() { text(true) } else { out }
}

/// A paragraph as it was sent, and where each mock stands in it.
pub(crate) struct Whole {
    pub text: String,
    pub places: Vec<(usize, Range<usize>)>,
}

pub(crate) fn sent_whole(p: &Paragraph, hidden: &[(usize, &Replacement)]) -> Whole {
    let mut list: Vec<&(usize, &Replacement)> = hidden.iter().collect();
    list.sort_by_key(|(_, r)| r.range.start);
    let (mut text, mut places, mut pos) = (String::new(), vec![], 0);
    for (n, r) in list {
        text.push_str(p.text.get(pos..r.range.start).unwrap_or_default());
        places.push((*n, text.len()..text.len() + r.mock.len()));
        text.push_str(&r.mock);
        pos = r.range.end;
    }
    text.push_str(&p.text[pos..]);
    Whole { text, places }
}

/// This place never goes to the translation: a field code or a number that Word counts itself.
pub(crate) fn untouched(p: &Paragraph, r: &Range<usize>) -> bool {
    let mut touched = p.segments.iter().filter(|s| s.text.start < r.end && r.start < s.text.end).peekable();
    touched.peek().is_some()
        && touched.all(|s| s.is_code() || s.math || s.result && !p.text[s.text.clone()].contains(char::is_alphabetic))
}

/// Text of a segment with mocks: a mock stands in the first segment it touches.
fn masked(p: &Paragraph, hidden: &[(usize, &Replacement)], i: usize) -> (String, Vec<usize>) {
    let s = &p.segments[i];
    let (mut text, mut own, mut pos) = (String::new(), vec![], s.text.start);
    for (n, r) in hidden.iter().filter(|(_, r)| r.range.start < s.text.end && s.text.start < r.range.end) {
        if r.range.start >= s.text.start {
            text.push_str(&p.text[pos..r.range.start]);
            text.push_str(&r.mock);
        }
        own.push(*n);
        pos = r.range.end.min(s.text.end);
    }
    text.push_str(&p.text[pos..s.text.end]);
    (text, own)
}

/// Adds a segment to the last group if it looks the same.
fn add(field: &mut Vec<Group>, p: &Paragraph, hidden: &[(usize, &Replacement)], i: usize) {
    let s = &p.segments[i];
    let (text, own) = masked(p, hidden, i);
    let look = look(s);
    let special = is_special(&look) || s.math;
    let source = &p.text[s.text.clone()];
    if let Some(g) = field.last_mut() {
        // A field code or deleted text between them is a border, and so is a formula.
        let joined = g.range.end == s.text.start && p.segments[g.segments[0]].math == s.math;
        let same = joined && g.look == look && (!special || p.segments[g.segments[0]].format == s.format);
        // A blank between two words has no look of its own; an underlined line of spaces does.
        let blank = source.trim().is_empty() && source.chars().count() < 3 && !special;
        if same || joined && blank && !g.counted {
            g.segments.push(i);
            g.range.end = s.text.end;
            g.target.text.push_str(&text);
            g.target.hidden.extend(own);
            g.counted = g.counted && (s.math || !source.contains(char::is_alphabetic));
            return;
        }
    }
    let counted = s.math || s.result && !source.contains(char::is_alphabetic);
    field.push(Group { segments: vec![i], range: s.text.clone(), target: Target { text, hidden: own }, look, counted });
}

/// Which parts of the translation go to which fields: one to one if their numbers are equal, otherwise the cheapest
/// way without losing a part.
fn pair(fields: &[Vec<Group>], parts: &[Range<usize>], text: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let (n, m) = (fields.len(), parts.len());
    if n == m {
        return (0..n).map(|i| (i..i + 1, i..i + 1)).collect();
    }
    if n * m > 20_000 {
        return vec![(0..n, 0..m)];
    }
    let digits = |t: &str| -> Vec<String> {
        t.split(|c: char| !c.is_ascii_digit()).filter(|w| !w.is_empty()).map(str::to_string).collect()
    };
    let a: Vec<(f32, Vec<String>)> =
        fields.iter().map(|f| whole(f).text).map(|t| (t.trim().chars().count() as f32, digits(&t))).collect();
    let b: Vec<(f32, Vec<String>)> =
        parts.iter().map(|r| text[r.clone()].trim()).map(|t| (t.chars().count() as f32, digits(t))).collect();
    let cost = |f: Range<usize>, q: Range<usize>| {
        let sum = |l: &[(f32, Vec<String>)]| l.iter().map(|x| x.0).sum::<f32>();
        let (x, y) = (sum(&a[f.clone()]), sum(&b[q.clone()]));
        let shared = a[f.clone()].iter().flat_map(|x| &x.1).filter(|w| b[q.clone()].iter().any(|y| y.1.contains(w)));
        let joints = (f.len() + q.len()).saturating_sub(2) as f32;
        (x - y).abs() + joints * 2.0 - 8.0 * shared.count() as f32
    };
    let mut best = vec![vec![(f32::INFINITY, 0, 0); m + 1]; n + 1];
    best[n][m].0 = 0.0;
    for i in (0..n).rev() {
        for j in (0..=m).rev() {
            let ways = (0..=m - j).map(|q| (1, q)).chain((2..=n - i).filter(|_| j < m).map(|f| (f, 1)));
            for (f, q) in ways {
                let value = best[i + f][j + q].0 + cost(i..i + f, j..j + q);
                if value < best[i][j].0 {
                    best[i][j] = (value, f, q);
                }
            }
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n {
        let (_, f, q) = best[i][j];
        out.push((i..i + f, j..j + q));
        (i, j) = (i + f, j + q);
    }
    out
}

/// Who gets which piece of a field. The pieces cover the range without gaps.
struct Owners {
    pieces: Vec<(Range<usize>, Option<usize>)>,
}

impl Owners {
    /// Gives a place to a group, whoever had it.
    fn give(&mut self, r: Range<usize>, group: usize) {
        if r.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(self.pieces.len() + 2);
        for (p, owner) in std::mem::take(&mut self.pieces) {
            for part in [p.start..p.end.min(r.start), p.start.max(r.end)..p.end] {
                if part.start < part.end {
                    out.push((part, owner));
                }
            }
        }
        out.push((r, Some(group)));
        out.sort_by_key(|(p, _)| p.start);
        self.pieces = out;
    }

    /// Gives a group everything in the range that nobody has.
    fn give_free(&mut self, r: Range<usize>, group: usize) {
        let free = self.pieces.iter().filter(|(p, o)| o.is_none() && p.start < r.end && r.start < p.end);
        let list: Vec<Range<usize>> = free.map(|(p, _)| p.start.max(r.start)..p.end.min(r.end)).collect();
        list.into_iter().for_each(|p| self.give(p, group));
    }

    fn free(&self, r: &Range<usize>, base: &[usize]) -> bool {
        let taken = |o: &Option<usize>| o.is_some_and(|g| !base.contains(&g));
        !r.is_empty() && !self.pieces.iter().any(|(p, o)| taken(o) && p.start < r.end && r.start < p.end)
    }
}

/// Spreads one field over its groups of runs.
fn dress(
    p: &Paragraph,
    groups: &[Group],
    hidden: &[(usize, &Replacement)],
    flow: &Flow,
    range: Range<usize>,
    out: &mut Dressed,
    lost: &mut Vec<String>,
) {
    let text = &flow.text;
    let mut owners = Owners { pieces: vec![(range.clone(), None)] };
    if range.is_empty() {
        owners.pieces.clear();
    }
    let mut kept: Vec<usize> = Vec::new();
    for (n, g) in groups.iter().enumerate() {
        let blank = g.target.text.trim().is_empty() && g.target.hidden.is_empty();
        // Page numbers and empty lines to fill in are found by their own look.
        if g.counted || blank && p.text[g.range.clone()].chars().count() > 2 {
            kept.push(n);
            let from = owners.pieces.iter().filter(|(_, o)| o.is_some()).map(|(r, _)| r.end).max();
            if let Some(r) = same_text(text, from.unwrap_or(range.start)..range.end, &p.text, &g.range) {
                owners.give(r, n);
            }
        }
    }
    let mut live: Vec<usize> = (0..groups.len()).filter(|n| !kept.contains(n)).collect();
    for n in not_there(groups, &live, flow, &range) {
        kept.push(n);
        live.retain(|k| *k != n);
        lost.push(p.text[groups[n].range.clone()].trim().to_string());
    }
    if live.len() > 1 {
        share(p, groups, &live, hidden, flow, &range, &mut owners);
    } else if let Some(only) = live.first().or(kept.last()) {
        owners.pieces.iter_mut().for_each(|(_, o)| *o = o.or(Some(*only)));
    }
    write(p, groups, &kept, text, owners, out);
}

/// Links and insertions that the translator's script did not see. A guess here is worse than a report, so the
/// evidence must be clear: the runs around them are all there, or the text is too short to hold a large piece.
fn not_there(groups: &[Group], live: &[usize], flow: &Flow, range: &Range<usize>) -> Vec<usize> {
    let special = |n: &usize| is_special(&groups[*n].look) && groups[*n].target.text.contains(char::is_alphabetic);
    let own: Vec<usize> = live.iter().copied().filter(special).collect();
    if own.is_empty() || own.len() == live.len() || range.is_empty() {
        return vec![];
    }
    let mut looks: Vec<&Look> =
        flow.looks.iter().filter(|(r, _)| range.start <= r.start && r.end <= range.end).map(|(_, l)| l).collect();
    if looks.iter().any(|l| is_special(l)) {
        return vec![];
    }
    looks.dedup();
    let size = |list: &[usize]| list.iter().map(|n| groups[*n].target.text.trim().chars().count()).sum::<usize>();
    let rest: Vec<usize> = live.iter().copied().filter(|n| !own.contains(n)).collect();
    let (whole, part) = (size(live) as f32, size(&rest) as f32);
    let now = flow.text[range.clone()].trim().chars().count() as f32;
    let mut filled: Vec<&Look> =
        rest.iter().map(|n| &groups[*n]).filter(|g| !g.target.text.trim().is_empty()).map(|g| &g.look).collect();
    filled.dedup();
    let kept_runs = looks.len() > 2 && looks == filled && now < (whole + part) / 2.0;
    // «published on  and binding»: a hole where the link was.
    let hole = |t: &str| t.contains("  ") || t.contains(" ,") || t.contains(" .");
    let holes = hole(flow.text[range.clone()].trim()) && !groups.iter().any(|g| hole(&g.target.text));
    let short = part < whole * 0.85 && now < (whole + part) / 2.0 || holes && now < whole;
    if kept_runs || short { own } else { vec![] }
}

fn is_special(look: &Look) -> bool {
    look.iter().any(|w| matches!(w.as_str(), "link" | "field" | "tracked"))
}

/// The first place with exactly this text. `own` is its place in the original: «м²» has no border before the digit.
fn same_text(text: &str, range: Range<usize>, source: &str, own: &Range<usize>) -> Option<Range<usize>> {
    let what = &source[own.clone()];
    let what = if what.trim().is_empty() { what } else { what.trim() };
    let hits = text[range.clone()].match_indices(what).map(|(i, w)| range.start + i..range.start + i + w.len());
    hits.into_iter().find(|r| !what.is_empty() && like_edges(text, r, source, own))
}

#[allow(clippy::too_many_arguments)]
fn share(
    p: &Paragraph,
    groups: &[Group],
    live: &[usize],
    hidden: &[(usize, &Replacement)],
    flow: &Flow,
    range: &Range<usize>,
    owners: &mut Owners,
) {
    let text = &flow.text;
    // The look of the longest part of the text is the ordinary one.
    let ordinary = {
        let size = |look: &Look| -> usize {
            live.iter().filter(|n| groups[**n].look == *look).map(|n| groups[*n].target.text.trim().len()).sum()
        };
        let best = live.iter().max_by_key(|n| (size(&groups[**n].look), usize::MAX - **n)).expect("not empty");
        groups[*best].look.clone()
    };
    let base: Vec<usize> = live.iter().copied().filter(|n| groups[*n].look == ordinary).collect();
    let spots: Vec<&(Range<usize>, usize)> =
        flow.spots.iter().filter(|(r, _)| range.start <= r.start && r.end <= range.end).collect();
    let source = groups[0].range.start..groups[groups.len() - 1].range.end;

    by_runs(p, groups, live, &ordinary, &base, hidden, flow, range, owners);

    // A name cut by a border of bold text: «**Мельникова** Ольга».
    for (r, i) in &spots {
        let Some((_, h)) = hidden.iter().find(|(n, _)| n == i) else { continue };
        let across: Vec<usize> = live.iter().copied().filter(|n| groups[*n].target.hidden.contains(i)).collect();
        if across.len() < 2 {
            continue;
        }
        let (old, new) = (words(&h.original), words(&text[r.clone()]));
        if old.len() != new.len() {
            continue;
        }
        let owner = |w: &Range<usize>| across.iter().copied().find(|n| groups[*n].range.end > h.range.start + w.start);
        for (k, (o, w)) in old.iter().zip(&new).enumerate() {
            if let Some(n) = owner(o) {
                let end =
                    new.get(k + 1).filter(|_| old.get(k + 1).and_then(owner) == Some(n)).map_or(w.end, |x| x.start);
                owners.give(r.start + w.start..r.start + end, n);
            }
        }
    }

    // Hidden data and equal text: their places are known exactly.
    let mut known: Vec<(usize, usize)> = vec![(source.start, range.start), (source.end, range.end)];
    for (r, i) in &spots {
        if let Some((_, h)) = hidden.iter().find(|(n, _)| n == i) {
            known.push((h.range.start, r.start));
            known.push((h.range.end, r.end));
        }
    }
    known.sort_unstable();
    let mut steady: Vec<(usize, usize)> = Vec::new();
    for k in known {
        if steady.last().is_none_or(|l| l.0 < k.0 && l.1 <= k.1) && k.1 <= range.end {
            steady.push(k);
        }
    }
    if steady.last().is_none_or(|l| l.0 < source.end) {
        steady.push((source.end, range.end));
    }
    let expected = |at: usize| {
        let n = steady.iter().position(|k| k.0 >= at).unwrap_or(steady.len() - 1).max(1).min(steady.len() - 1);
        let (Some(a), Some(b)) = (steady.get(n.saturating_sub(1)), steady.get(n)) else { return range.start };
        let share = at.saturating_sub(a.0) as f32 / b.0.saturating_sub(a.0).max(1) as f32;
        a.1 + (b.1.saturating_sub(a.1) as f32 * share.min(1.0)) as usize
    };
    let absent = |owners: &Owners| -> Vec<usize> {
        let has = |n: usize| owners.pieces.iter().any(|(_, o)| *o == Some(n));
        live.iter()
            .copied()
            .filter(|n| !base.contains(n) && !has(*n) && !groups[*n].target.text.trim().is_empty())
            .collect()
    };
    for n in absent(owners) {
        let g = &groups[n];
        let own = trimmed(&p.text, g.range.clone());
        let inside: Vec<&Replacement> =
            hidden.iter().filter(|(i, _)| g.target.hidden.contains(i)).map(|(_, r)| *r).collect();
        let places = spots.iter().filter(|(_, i)| g.target.hidden.contains(i)).map(|(r, _)| r.clone());
        let hit = places.reduce(|a, b| a.start.min(b.start)..a.end.max(b.end));
        let first = inside.iter().map(|r| r.range.start).min().unwrap_or(own.end).max(own.start);
        let last = inside.iter().map(|r| r.range.end).max().unwrap_or(own.start).min(own.end);
        let found = match hit {
            // Data with punctuation and perhaps some words around it: «ООО «Сож»,».
            Some(r) if first <= last => {
                let (head, tail) = (&p.text[own.start..first], &p.text[last..own.end]);
                let bare = |t: &str| !t.contains(char::is_alphanumeric);
                let r =
                    with_marks(text, r, if bare(head) { head } else { "" }, if bare(tail) { tail } else { "" }, range);
                if bare(head) && bare(tail) {
                    Some(r)
                } else {
                    let want =
                        (r.start.saturating_sub(head.len()).max(range.start), (r.end + tail.len()).min(range.end));
                    by_place(p, &own, &source, text, range, want, |x| {
                        let left = if bare(head) { x.start == r.start } else { x.start < r.start };
                        let right = if bare(tail) { x.end == r.end } else { x.end > r.end };
                        left && right && owners.free(x, &base)
                    })
                    .or(Some(r))
                }
            }
            _ => {
                let what = g.target.text.trim();
                let near = expected(own.start);
                let sure = what.contains(|c: char| c.is_ascii_digit()) || what.chars().count() > 1;
                let cut = |r: &Range<usize>| usize::from(is_edge(text, r.start) != is_edge(&p.text, own.start));
                let hits = text[range.clone()]
                    .match_indices(what)
                    .map(|(i, w)| range.start + i..range.start + i + w.len())
                    .filter(|r| sure && like_edges(text, r, &p.text, &own) && owners.free(r, &base));
                hits.min_by_key(|r| (cut(r), r.start.abs_diff(near)))
            }
        };
        if let Some(r) = found.filter(|r| owners.free(r, &base)) {
            owners.give(r, n);
        }
    }
    for n in absent(owners) {
        let own = trimmed(&p.text, groups[n].range.clone());
        if let Some(r) =
            by_place(p, &own, &source, text, range, (expected(own.start), expected(own.end)), |r| owners.free(r, &base))
        {
            owners.give(r, n);
        }
    }
    fill(groups, &base, flow, owners);
}

/// Adds quotation marks and other signs around a found place, as many as the original has.
fn with_marks(text: &str, r: Range<usize>, head: &str, tail: &str, range: &Range<usize>) -> Range<usize> {
    let (mut start, mut end) = (r.start, r.end);
    let sign = |c: &char| !c.is_alphanumeric();
    for _ in head.chars() {
        start -= text[range.start..start].chars().next_back().filter(sign).map_or(0, char::len_utf8);
    }
    for _ in tail.chars() {
        end += text[end..range.end].chars().next().filter(sign).map_or(0, char::len_utf8);
    }
    trimmed(text, start..end)
}

/// Every run was translated in its place: as many runs with the same looks. The file for the AI has no links and
/// insertions, so these signs are not compared.
fn run_by_run(
    p: &Paragraph,
    groups: &[Group],
    live: &[usize],
    hidden: &[(usize, &Replacement)],
    flow: &Flow,
    range: &Range<usize>,
    owners: &mut Owners,
) -> bool {
    let bare = |l: &Look| -> Look {
        l.iter().filter(|w| !matches!(w.as_str(), "link" | "field" | "tracked")).cloned().collect()
    };
    let runs: Vec<(Range<usize>, Look)> = flow
        .looks
        .iter()
        .filter(|(r, _)| range.start <= r.start && r.end <= range.end && owners.free(r, &[]))
        .map(|(r, l)| (r.clone(), bare(l)))
        .collect();
    let own: Vec<(usize, usize)> = live
        .iter()
        .flat_map(|n| groups[*n].segments.iter().map(move |i| (*n, *i)))
        .filter(|(_, i)| !masked(p, hidden, *i).0.trim().is_empty())
        .collect();
    if runs.len() < 2 || runs.len() != own.len() {
        return false;
    }
    if !runs.iter().zip(&own).all(|((_, l), (_, i))| *l == bare(&look(&p.segments[*i]))) {
        return false;
    }
    let mut from = range.start;
    for (k, (n, i)) in own.iter().enumerate() {
        let mut end = runs.get(k + 1).map_or(range.end, |(r, _)| r.start);
        // A border in the middle of a word is a mistake if the original has none.
        if k + 1 < own.len() && own[k + 1].0 != *n && is_edge(&p.text, p.segments[*i].text.end) {
            while !is_edge(&flow.text, end) {
                end += flow.text[end..].chars().next().map_or(1, char::len_utf8);
            }
        }
        let end = end.max(from);
        // Page numbers in between have their owners already.
        owners.give_free(from..end, *n);
        from = end;
    }
    true
}

/// Uses the runs of the file received.
#[allow(clippy::too_many_arguments)]
fn by_runs(
    p: &Paragraph,
    groups: &[Group],
    live: &[usize],
    ordinary: &Look,
    base: &[usize],
    hidden: &[(usize, &Replacement)],
    flow: &Flow,
    range: &Range<usize>,
    owners: &mut Owners,
) {
    let text = &flow.text;
    // Runs of the translator, joined while they look the same; blanks go with the run before them.
    if run_by_run(p, groups, live, hidden, flow, range, owners) {
        return;
    }
    let mut runs: Vec<(Range<usize>, &Look)> = Vec::new();
    for (r, look) in &flow.looks {
        let r = r.start.max(range.start)..r.end.min(range.end);
        if r.start >= r.end || text[r.clone()].trim().is_empty() || !owners.free(&r, &[]) {
            continue;
        }
        match runs.last_mut() {
            Some((last, l)) if *l == look => last.end = r.end,
            _ => runs.push((r, look)),
        }
    }
    let filled: Vec<usize> = live.iter().copied().filter(|n| !groups[*n].target.text.trim().is_empty()).collect();
    if runs.len() < 2 || filled.len() < 2 {
        return;
    }
    let give = |owners: &mut Owners, n: usize, r: Range<usize>| {
        let r = r.start.max(range.start)..r.end;
        if owners.free(&r, &[]) {
            owners.give(r, n);
        }
    };
    if runs.len() == filled.len() && runs.iter().zip(&filled).all(|((_, l), n)| **l == groups[*n].look) {
        // The runs were kept. A border in the middle of a word is a mistake if the original has none.
        let mut from = range.start;
        for (k, n) in filled.iter().enumerate() {
            let mut end = runs.get(k + 1).map_or(range.end, |(r, _)| r.start);
            if k + 1 < filled.len() && is_edge(&p.text, groups[*n].range.end) {
                while !is_edge(text, end) {
                    end += text[end..].chars().next().map_or(1, char::len_utf8);
                }
            }
            give(owners, *n, from..end);
            from = end;
        }
        return;
    }
    let differs = |list: &mut dyn Iterator<Item = &Look>, of: &dyn Fn(&Look) -> Look| {
        let all: BTreeSet<Look> = list.map(of).collect();
        all.len() > 1
    };
    // What the translator dropped everywhere (underlining does not exist in Markdown) tells nothing.
    let carried: Look = runs.iter().flat_map(|(_, l)| l.iter().cloned()).collect();
    let strong_only = |l: &Look| l.iter().filter(|w| strong(w) && carried.contains(*w)).cloned().collect::<Look>();
    let plain = |l: &Look| l.clone();
    // Bold against ordinary text says more than fonts; fonts count only if nothing else differs.
    let key: &dyn Fn(&Look) -> Look =
        if differs(&mut filled.iter().map(|n| &groups[*n].look), &strong_only) { &strong_only } else { &plain };
    if !differs(&mut runs.iter().map(|(_, l)| *l), key) {
        return;
    }
    let looks: Vec<Look> = groups.iter().map(|g| key(&g.look)).collect();
    let ordinary = key(ordinary);
    let near = |a: &Look, b: &Look| a.intersection(b).count() as f32 * 0.5 - a.symmetric_difference(b).count() as f32;
    // The most fitting look for every run, then the group with this look.
    let chosen: Vec<&Look> = runs
        .iter()
        .map(|(_, l)| {
            let l = key(l);
            let list = std::iter::once(&ordinary).chain(filled.iter().map(|n| &looks[*n]));
            list.fold((f32::MIN, &ordinary), |best, x| if near(&l, x) > best.0 { (near(&l, x), x) } else { best }).1
        })
        .collect();
    let source = groups[0].range.start..groups[groups.len() - 1].range.end;
    for (k, (r, _)) in runs.iter().enumerate() {
        if *chosen[k] == ordinary {
            continue;
        }
        let twins: Vec<usize> = filled.iter().copied().filter(|n| looks[*n] == *chosen[k]).collect();
        let alike = chosen.iter().filter(|l| *l == &chosen[k]).count();
        let order = chosen[..k].iter().filter(|l| *l == &chosen[k]).count();
        let holds = |n: &usize| {
            let own = |(s, i): &(Range<usize>, usize)| {
                r.start < s.end && s.start < r.end && groups[*n].target.hidden.contains(i)
            };
            flow.spots.iter().any(own)
        };
        let at = (r.start - range.start) as f32 / range.len().max(1) as f32;
        let far = |n: &usize| {
            let from = (groups[*n].range.start - source.start) as f32 / source.len().max(1) as f32;
            ((from - at).abs() * 1000.0) as usize
        };
        let group =
            twins.iter().copied().find(holds).or_else(|| {
                if alike == twins.len() { Some(twins[order]) } else { twins.iter().copied().min_by_key(far) }
            });
        if let Some(n) = group.filter(|n| !base.contains(n)) {
            give(owners, n, trimmed(text, r.clone()));
        }
    }
}

/// A place for a group about which nothing is known but its position, length and the signs around it.
fn by_place(
    p: &Paragraph,
    own: &Range<usize>,
    source: &Range<usize>,
    text: &str,
    range: &Range<usize>,
    want: (usize, usize),
    free: impl Fn(&Range<usize>) -> bool,
) -> Option<Range<usize>> {
    let list = words(&text[range.clone()]);
    let starts: Vec<usize> = {
        let mut all: Vec<usize> = list
            .iter()
            .flat_map(|w| {
                let inner = &text[range.start + w.start..range.start + w.end];
                let bare = inner.len() - inner.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
                [range.start + w.start, range.start + w.start + bare]
            })
            .collect();
        all.dedup();
        all
    };
    let ends: Vec<usize> = {
        let mut all: Vec<usize> = list
            .iter()
            .flat_map(|w| {
                let inner = &text[range.start + w.start..range.start + w.end];
                let bare = inner.trim_end_matches(|c: char| !c.is_alphanumeric()).len();
                [range.start + w.start + bare, range.start + w.end]
            })
            .collect();
        all.dedup();
        all
    };
    let count = words(&p.text[own.clone()]).len();
    let (before, after) = (
        p.text[source.start..own.start].trim_end().chars().next_back(),
        p.text[own.end..source.end].trim_start().chars().next(),
    );
    let (first, last) = (p.text[own.clone()].chars().next(), p.text[own.clone()].chars().next_back());
    let differ = |a: Option<char>, b: Option<char>| (is_mark(a) || is_mark(b)) && sign(a) != sign(b);
    let near = |list: &[usize], at: usize| {
        let mut list = list.to_vec();
        list.sort_by_key(|i| i.abs_diff(at));
        list.truncate(40);
        list
    };
    let size = own.len() as f32;
    let mut best: (f32, Option<Range<usize>>) = (f32::INFINITY, None);
    for a in near(&starts, want.0) {
        for b in near(&ends, want.1) {
            let r = a..b;
            if a >= b || !free(&r) {
                continue;
            }
            let left = text[range.start..a].trim_end().chars().next_back();
            let right = text[b..range.end].trim_start().chars().next();
            let inner = &text[r.clone()];
            let mut cost = a.abs_diff(want.0) as f32 + (r.len() as f32 - size).abs() * 0.5;
            cost += words(inner).len().abs_diff(count) as f32 * 3.0;
            for wrong in [
                differ(before, left),
                differ(after, right),
                differ(first, inner.chars().next()),
                differ(last, inner.chars().next_back()),
            ] {
                cost += if wrong { 14.0 } else { 0.0 };
            }
            // The first and the last words of a sentence keep their places more often than others.
            cost += if (own.start == source.start) == (a == range.start) { 0.0 } else { 25.0 };
            cost += if (own.end == source.end) == (b == range.end) { 0.0 } else { 25.0 };
            if cost < best.0 {
                best = (cost, Some(r));
            }
        }
    }
    best.1
}

/// Everything that is left goes to runs with the ordinary look, the nearest ones.
fn fill(groups: &[Group], base: &[usize], flow: &Flow, owners: &mut Owners) {
    let mut out: Vec<(Range<usize>, Option<usize>)> = Vec::new();
    let pieces = std::mem::take(&mut owners.pieces);
    for (k, (r, owner)) in pieces.iter().enumerate() {
        if owner.is_some() {
            out.push((r.clone(), *owner));
            continue;
        }
        let left = pieces[..k].iter().rev().find_map(|(_, o)| *o);
        let right = pieces[k + 1..].iter().find_map(|(_, o)| *o);
        let from = left.map_or(0, |n| n + 1);
        let between: Vec<usize> = base.iter().copied().filter(|n| *n >= from && right.is_none_or(|o| *n < o)).collect();
        let blank = flow.text[r.clone()].trim().is_empty();
        match between.as_slice() {
            // A space between two bold words.
            [] if blank => out.push((r.clone(), left.or(right))),
            [] => out.push((r.clone(), base.iter().copied().min_by_key(|n| n.abs_diff(from)))),
            [one] => out.push((r.clone(), Some(*one))),
            many => {
                let copy = |n: &usize| Target {
                    text: groups[*n].target.text.clone(),
                    hidden: groups[*n].target.hidden.clone(),
                };
                let targets: Vec<Target> = many.iter().map(copy).collect();
                let cuts = cuts(flow, r.clone(), &targets);
                let edges: Vec<usize> = std::iter::once(r.start).chain(cuts).chain([r.end]).collect();
                out.extend(many.iter().zip(edges.windows(2)).map(|(n, w)| (w[0]..w[1], Some(*n))));
            }
        }
    }
    owners.pieces = out;
}

/// Turns the pieces into text of the segments. Pieces that changed their order get runs of their own.
fn write(p: &Paragraph, groups: &[Group], kept: &[usize], text: &str, owners: Owners, out: &mut Dressed) {
    let mut pieces: Vec<(Range<usize>, usize)> = Vec::new();
    for (r, owner) in owners.pieces {
        let Some(n) = owner.filter(|_| !r.is_empty()) else { continue };
        match pieces.last_mut() {
            Some((last, g)) if *g == n => last.end = r.end,
            _ => pieces.push((r, n)),
        }
    }
    let special = |n: usize| is_special(&groups[n].look);
    // The heaviest chain of groups in their own order stays in its places.
    let weight = |k: usize| pieces[k].0.len() + if special(pieces[k].1) { 10_000 } else { 0 };
    let mut best: Vec<(usize, Option<usize>)> = Vec::new();
    for k in 0..pieces.len() {
        let before = (0..k).filter(|j| pieces[*j].1 < pieces[k].1).max_by_key(|j| best[*j].0);
        best.push((weight(k) + before.map_or(0, |j| best[j].0), before));
    }
    let mut anchored = vec![false; pieces.len()];
    let mut at = (0..pieces.len()).max_by_key(|k| best[*k].0);
    while let Some(k) = at {
        anchored[k] = true;
        at = best[k].1;
    }
    let first = |n: usize| {
        let list = &groups[n].segments;
        let solid = |i: &&usize| p.segments[**i].can_be_cut();
        list.iter().find(solid).copied().unwrap_or(list[0])
    };
    let mut content: Vec<Vec<(String, usize)>> = vec![vec![]; groups.len()];
    let mut early: Vec<(String, usize)> = Vec::new();
    for (k, (r, n)) in pieces.iter().enumerate() {
        let piece = (text[r.clone()].to_string(), first(*n));
        if anchored[k] {
            content[*n].append(&mut early);
            content[*n].push(piece);
            continue;
        }
        let left = pieces[..k].iter().zip(&anchored).rev().find(|(_, a)| **a).map(|((_, n), _)| *n);
        let right = (k + 1..pieces.len()).find(|j| anchored[*j]).map(|j| pieces[j].1);
        match left {
            Some(l) if !special(l) || right.is_none_or(special) => content[l].push(piece),
            _ => early.push(piece),
        }
    }
    for (n, g) in groups.iter().enumerate() {
        if content[n].is_empty() {
            if !kept.contains(&n) {
                empty(out, g);
            }
            continue;
        }
        let new: String = content[n].iter().map(|(t, _)| t.as_str()).collect();
        let own = content[n].iter().all(|(_, like)| *like == first(n));
        if own && new == p.text[g.range.clone()] {
            continue;
        }
        let place = first(n);
        for i in &g.segments {
            out.push((*i, if *i == place { std::mem::take(&mut content[n]) } else { vec![] }));
        }
    }
}
