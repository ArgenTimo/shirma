//! The pages of a finished file with the places of the translation on them. Hard pages leave as plain paragraphs and
//! come back into their boxes, so the translator's file looks nothing like what will be saved: the person sees the
//! saved one, and every place on it is known in both texts.

use super::{Answer, is_paper, not_word, places, sheets};
use crate::blocks::PLACED;
use crate::docx::{Package, Paragraph};
use crate::edit::{self, Hunk};
use crate::restore::{Mode, Restored};
use crate::vault::Case;
use serde_json::json;
use std::ops::Range;

/// A paragraph and bytes in it.
pub(super) type Place = (usize, Range<usize>);

pub(super) struct Finished {
    package: Package,
    pub ps: Vec<Paragraph>,
    pub numbers: Vec<Option<usize>>,
    groups: Vec<Group>,
}

/// Paragraphs of the finished file with one text from one or more paragraphs of the translation. Both sides are read as
/// one line, and the changes lead from one to the other.
struct Group {
    ours: Vec<Place>,
    theirs: Vec<Theirs>,
    there: Vec<Hunk>,
    back: Vec<Hunk>,
}

/// A paragraph of the translation: its bytes in the common line and the values written into it.
struct Theirs {
    paragraph: usize,
    at: Range<usize>,
    values: Vec<Hunk>,
    back: Vec<Hunk>,
}

/// Whether the program has placed the texts of this document one by one.
pub(super) fn is_hard(package: &Package) -> bool {
    package.part_str("word/document.xml").is_ok_and(|src| src.contains(PLACED))
}

/// One line of several texts, with the place of each.
fn joined<'a>(texts: impl Iterator<Item = &'a str>) -> (String, Vec<Range<usize>>) {
    let (mut line, mut at) = (String::new(), Vec::new());
    for text in texts {
        if !at.is_empty() {
            line.push('\n');
        }
        at.push(line.len()..line.len() + text.len());
        line.push_str(text);
    }
    (line, at)
}

fn inside(range: Range<usize>, of: &Range<usize>) -> Option<Range<usize>> {
    (of.start <= range.start && range.start <= of.end)
        .then(|| range.start - of.start..range.end.clamp(range.start, of.end) - of.start)
}

impl Group {
    fn new(ours: Vec<usize>, theirs: &[usize], ps: &[Paragraph], sent: &[Paragraph], r: &Restored) -> Self {
        let (new, at) = joined(ours.iter().map(|i| ps[*i].text.as_str()));
        let ours = ours.into_iter().zip(at).collect();
        let values = |t: usize| -> Vec<Hunk> {
            let mut end = 0;
            let own = r.spots.iter().filter(|s| s.paragraph == t);
            own.filter(|s| s.range.start >= std::mem::replace(&mut end, s.range.end))
                .map(|s| (s.range.clone(), s.shown.clone()))
                .collect()
        };
        let values: Vec<Vec<Hunk>> = theirs.iter().map(|t| values(*t)).collect();
        let texts: Vec<String> =
            theirs.iter().zip(&values).map(|(t, v)| crate::xml::splice(&sent[*t].text, v.clone())).collect();
        let (old, at) = joined(texts.iter().map(String::as_str));
        let there = edit::in_line(&old, &new);
        let back = edit::inverse(&old, &there);
        let theirs = theirs.iter().zip(at).zip(values).map(|((t, at), values)| {
            let back = edit::inverse(&sent[*t].text, &values);
            Theirs { paragraph: *t, at, values, back }
        });
        Self { ours, theirs: theirs.collect(), there, back }
    }
}

impl Finished {
    /// Nothing without the frame of the original: then the file received is what will be saved.
    pub(super) fn of(r: &Restored, source: &Package, sent: &[Paragraph]) -> Result<Option<Self>, String> {
        if r.mode != Mode::Frame || !is_hard(source) {
            return Ok(None);
        }
        let mut package = Package::read(&r.file).map_err(not_word)?;
        package.apart = source.apart;
        let ps = package.paragraphs().map_err(not_word)?;
        // Counted otherwise than it was written: no place on such a page could be trusted.
        if ps.len() != r.whence.len() {
            return Ok(None);
        }
        let all: Vec<usize> = (0..ps.len()).collect();
        let groups = all
            .chunk_by(|a, b| r.whence[*a] == r.whence[*b])
            .filter(|own| !r.whence[own[0]].is_empty())
            .map(|own| Group::new(own.to_vec(), &r.whence[own[0]], &ps, sent, r))
            .collect();
        Ok(Some(Self { numbers: places(&package)?, package, ps, groups }))
    }

    /// Where words of the translation stand on the page.
    pub(super) fn shown(&self, paragraph: usize, at: &Range<usize>) -> Option<Place> {
        self.groups.iter().find_map(|g| {
            let t = g.theirs.iter().find(|t| t.paragraph == paragraph)?;
            let new = edit::moved(at, &t.values);
            let new = edit::moved(&(new.start + t.at.start..new.end + t.at.start), &g.there);
            let place = g.ours.iter().rev().find_map(|(i, of)| Some((*i, inside(new.clone(), of)?)))?;
            (!place.1.is_empty()).then_some(place)
        })
    }

    /// Which words of the translation stand here. A piece of a value is the whole value.
    pub(super) fn sent(&self, paragraph: usize, at: &Range<usize>) -> Option<Place> {
        self.groups.iter().find_map(|g| {
            let (_, of) = g.ours.iter().find(|(i, _)| *i == paragraph)?;
            let old = edit::moved(&(at.start + of.start..at.end + of.start), &g.back);
            let (t, own) = g.theirs.iter().rev().find_map(|t| Some((t, inside(old.clone(), &t.at)?)))?;
            Some((t.paragraph, edit::moved(&own, &t.back)))
        })
    }

    /// The page for the window. Only words are put right on it: `own` is the line of the translation behind this one.
    pub(super) fn page(&self, case: &Case, sent: &[Paragraph]) -> Answer {
        let styled = case.own.is_some() || !is_paper(&case.title);
        let mut view = sheets(&self.package, &self.ps, &[], styled, &case.title)?;
        view["firm"] = json!(true);
        for g in &self.groups {
            for (i, _) in &g.ours {
                let line = &mut view["lines"][*i];
                line["fixed"] = json!(true);
                if let [t] = g.theirs.as_slice() {
                    let p = &sent[t.paragraph];
                    line["fixed"] = json!(!p.codes().is_empty());
                    line["own"] = json!({"i": t.paragraph, "text": p.text});
                }
            }
        }
        for line in view["lines"].as_array_mut().into_iter().flatten().filter(|l| l["own"].is_null()) {
            line["fixed"] = json!(true);
        }
        Ok(view)
    }
}
