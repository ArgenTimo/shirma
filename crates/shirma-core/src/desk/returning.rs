//! The table of a returned translation: what stood in the document, the stand-in and what goes to its place, with
//! every place in both texts. Whatever a person changes here is stored at once.

use super::finished::{Finished, is_hard};
use super::{
    Answer, Desk, Reshaped, Rewritten, apply, asked, corrected, in_place, lock, merge, name, not_word, places, print,
    reshape, rewrite, sheets, state, utf16, without_marks,
};
use crate::docx::{Package, Paragraph};
use crate::hide::Replacement;
use crate::restore::{self, Origin, Pin, Restored, Source, Spelling, Spot, Way};
use crate::rules::Kind;
use crate::texts;
use crate::vault::{Back, BackStep, Case, TRANSLATION, Vault};
use crate::{edit, guard};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

/// What a person has decided about the translation of a case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hand {
    /// Values put somewhere or taken away, in the paragraphs of the translation as [`sent`] gives it.
    #[serde(default)]
    pub places: Vec<Pin>,
    /// Rows that need no more attention, by their ids.
    #[serde(default)]
    pub accepted: BTreeSet<String>,
    /// The state before the last command, for one step back.
    #[serde(default)]
    pub before: Option<Before>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Before {
    places: Vec<Pin>,
    accepted: BTreeSet<String>,
    spellings: Vec<Spelling>,
}

/// The original as it was sent and the translation as it came.
pub(super) struct Pair {
    pub package: Package,
    pub ps: Vec<Paragraph>,
    pub sent: Package,
}

/// Ranges by their paragraphs.
type Places = Vec<(usize, Range<usize>)>;

/// The search in a long document takes seconds, and the same state is asked about several times.
pub(super) struct Searched {
    key: String,
    /// What saving writes.
    pub restored: Restored,
    /// The pages of that file, when they are shown instead of those of the translation.
    finished: Option<Finished>,
    look: Vec<(String, Places)>,
    sent: Vec<Paragraph>,
    numbers: Vec<Option<usize>>,
}

/// The only way to read a stored translation: all its paragraphs are counted as they stand here. What the person has
/// removed has its marks in it.
fn sent(vault: &Vault, id: &str, case: &Case) -> Result<Package, String> {
    let package = corrected(vault, id, case, case.base.as_ref().unwrap_or(&case.patches))?;
    let ps = package.paragraphs().map_err(|_| texts::GONE.to_string())?;
    let source = Source { package: &package, paragraphs: &ps, replacements: &case.replacements, lang: case.lang };
    apply(received(vault, id, &source)?, &case.back.patches)
}

/// As it came. A text pasted with marks of Markdown is cleaned of them before the person sees or changes it.
fn received(vault: &Vault, id: &str, source: &Source) -> Result<Package, String> {
    let data = vault.get(id, TRANSLATION).map_err(|_| texts::PICK_AGAIN.to_string())?;
    let sent = Package::read(&data).map_err(not_word)?;
    restore::readable(source, &sent).map_err(not_word)
}

impl Searched {
    /// A paragraph as the person sees it.
    fn text(&self, paragraph: usize) -> Result<&str, String> {
        let ps = self.finished.as_ref().map_or(&self.sent, |f| &f.ps);
        Ok(&ps.get(paragraph).ok_or(texts::REVIEW_CHANGED)?.text)
    }

    /// Where the person sees words of the translation.
    fn place(&self, paragraph: usize, at: &Range<usize>) -> Option<(usize, Range<usize>)> {
        self.finished.as_ref().map_or(Some((paragraph, at.clone())), |f| f.shown(paragraph, at))
    }
}

impl Back {
    /// The person has removed, moved or added something: then the translation keeps its own structure.
    pub(super) fn reshaped(&self) -> bool {
        self.steps.iter().any(|s| s.shape)
    }
}

fn row_id(kind: Kind, original: &str) -> String {
    let full = print(format!("{}|{original}", name(kind)).as_bytes());
    full.split('-').next().unwrap_or_default().to_string()
}

fn look_id(word: &str) -> String {
    let full = print(format!("look|{word}").as_bytes());
    format!("l{}", full.split('-').next().unwrap_or_default())
}

fn part(name: &str) -> &'static str {
    let file = name.rsplit('/').next().unwrap_or(name);
    match file {
        _ if file.starts_with("document") => "body",
        _ if file.starts_with("header") => "header",
        _ if file.starts_with("footer") => "footer",
        _ if file.starts_with("footnotes") || file.starts_with("endnotes") => "note",
        _ => "other",
    }
}

/// Sixty characters before and after a place.
fn around<'a>(text: &'a str, at: &Range<usize>) -> (&'a str, &'a str) {
    let start = text[..at.start].char_indices().rev().nth(59).map_or(0, |(i, _)| i);
    let end = text[at.end..].char_indices().nth(60).map_or(text.len(), |(i, _)| at.end + i);
    (&text[start..at.start], &text[at.end..end])
}

/// The same person: the words of one name are among the words of the other.
fn part_of(small: &str, large: &str) -> bool {
    let words = |s: &str| -> BTreeSet<String> {
        let list = s.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty() && !crate::mock::is_title(w));
        list.map(str::to_lowercase).collect()
    };
    let (small, large) = (words(small), words(large));
    let has =
        |w: &String| large.contains(w) || w.chars().count() == 1 && large.iter().any(|l| l.starts_with(w.as_str()));
    !small.is_empty() && small.iter().any(|w| w.chars().count() > 1) && small.iter().all(has)
}

struct Row {
    value: Value,
    rank: usize,
    first: usize,
    words: usize,
    kind: Kind,
    original: String,
}

impl Desk {
    /// The two texts of a returned document.
    pub(super) fn pair(&self, id: &str, case: &Case) -> Result<Pair, String> {
        // The file may have been sent before a correction that does not fit it: it comes back to the text it was made
        // from.
        let package = self.leaving(id, case, case.base.as_ref().unwrap_or(&case.patches))?;
        let ps = package.paragraphs().map_err(|_| texts::GONE.to_string())?;
        if case.base.is_none() {
            self.document(id, case)?;
        }
        if !in_place(&case.replacements, &ps) {
            return Err(texts::OTHER_VERSION.into());
        }
        let source = Source { package: &package, paragraphs: &ps, replacements: &case.replacements, lang: case.lang };
        let first = received(&self.vault, id, &source)?;
        let sent = without_marks(apply(first.clone(), &case.back.patches)?, &case.back.gone, || Ok(first))?;
        Ok(Pair { package, ps, sent })
    }

    pub(super) fn searched(
        &self,
        id: &str,
        case: &Case,
        pair: &Pair,
        tell: &dyn Fn(usize),
    ) -> Result<Arc<Searched>, String> {
        let (to, list) = case.spellings.as_ref().ok_or(texts::GONE)?;
        let choices =
            serde_json::to_vec(&(id, case.lang, to, list, &case.hand.places, &case.replacements, case.back.reshaped()));
        let choices = choices.unwrap_or_default();
        let both = [&pair.package, &pair.sent].map(state);
        let key = format!("{} {} {}", print(&choices), both[0], both[1]);
        if let Some(known) = lock(&self.shared.returned).as_ref().filter(|s| s.key == key) {
            return Ok(Arc::clone(known));
        }
        let source =
            Source { package: &pair.package, paragraphs: &pair.ps, replacements: &case.replacements, lang: case.lang };
        let r = restore::restore_pinned(&source, &pair.sent, *to, list, tell, &case.hand.places, case.back.reshaped())
            .map_err(|_| texts::NOT_RESTORED.to_string())?;
        let look = r.leftovers.iter().enumerate().map(|(n, word)| {
            let here = r.look.iter().filter(|(i, ..)| *i == n).map(|(_, p, at)| (*p, at.clone()));
            (word.clone(), here.collect())
        });
        let look = look.collect();
        let sent = pair.sent.paragraphs().map_err(not_word)?;
        let done = Arc::new(Searched {
            key,
            look,
            finished: Finished::of(&r, &pair.package, &sent)?,
            restored: r,
            sent,
            numbers: places(&pair.sent)?,
        });
        *lock(&self.shared.returned) = Some(Arc::clone(&done));
        Ok(done)
    }

    pub(super) fn returning(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        let pair = self.pair(id, &case)?;
        self.table(id, &case, &pair)
    }

    /// The whole table. Everything a person may need stands in it, so every command answers with it.
    pub(super) fn table(&self, id: &str, case: &Case, pair: &Pair) -> Answer {
        let found = self.searched(id, case, pair, &|_| ())?;
        let (to, list) = case.spellings.as_ref().ok_or(texts::GONE)?;
        let mut order: Vec<(Kind, &str)> = Vec::new();
        let mut values: BTreeMap<(Kind, &str), Vec<usize>> = BTreeMap::new();
        for (i, r) in case.replacements.iter().enumerate() {
            let key = (r.kind, r.original.as_str());
            let list = values.entry(key).or_default();
            if list.is_empty() {
                order.push(key);
            }
            list.push(i);
        }
        let mut rows = Vec::new();
        for key in order {
            let own = &values[&key];
            let spelling = list.iter().find(|s| (s.kind, s.original.as_str()) == key);
            let spots: Vec<&Spot> = found.restored.spots.iter().filter(|s| own.contains(&s.index)).collect();
            let missing: Vec<usize> = found.restored.missing.iter().copied().filter(|i| own.contains(i)).collect();
            // A field code or a number that stands in the frame of the original was never in the translation.
            if spots.is_empty() && missing.is_empty() {
                continue;
            }
            rows.push(row(case, pair, &found, key, own[0], spelling, &spots, &missing));
        }
        let look: Vec<Value> = found
            .look
            .iter()
            .filter(|(word, _)| !case.hand.accepted.contains(&look_id(word)))
            .map(|(word, at)| {
                let places: Vec<Value> = at.iter().map(|(p, at)| spot(&found, *p, at)).collect();
                json!({"id": look_id(word), "word": word, "places": places})
            })
            .collect();
        let count = |rank: usize| rows.iter().filter(|r| r.rank == rank).count();
        let (missing, check, ready) = (count(0), count(1), count(2));
        let counts = json!({"missing": missing, "check": check, "ready": ready, "look": look.len()});
        let rows = grouped(rows);
        Ok(json!({
            "id": id, "title": case.title, "from": case.lang.code(), "to": to.code(), "counts": counts,
            "can_save": missing == 0 && look.is_empty(), "rows": rows, "look": look,
            "can_undo": case.hand.before.is_some(), "untranslated": found.restored.untranslated, "added": found.restored.added,
        }))
    }

    /// One change of the table: stored at once, with the state before it.
    fn by_hand(&self, id: &str, change: impl FnOnce(&mut Case, &Searched) -> Result<(), String>) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let pair = self.pair(id, &case)?;
        let found = self.searched(id, &case, &pair, &|_| ())?;
        let spellings = case.spellings.as_ref().map(|(_, list)| list.clone()).ok_or(texts::GONE)?;
        let before = Before { places: case.hand.places.clone(), accepted: case.hand.accepted.clone(), spellings };
        change(&mut case, &found)?;
        case.hand.before = Some(before);
        self.update(id, &case)?;
        self.table(id, &case, &pair)
    }

    pub(super) fn returning_change(&self, id: &str, row: &str, text: &str) -> Answer {
        self.by_hand(id, |case, _| {
            let text = text.trim();
            if text.is_empty() {
                return Err(texts::EMPTY_FIELD.into());
            }
            let (kind, original) = value_of(case, row)?;
            let (_, list) = case.spellings.as_mut().ok_or(texts::GONE)?;
            let known = list.iter().position(|s| s.kind == kind && s.original == original);
            let index = known.unwrap_or_else(|| {
                let text = original.clone();
                list.push(Spelling { kind, original, text, check: false, origin: Origin::Known, other: None });
                list.len() - 1
            });
            restore::correct(list, index, text);
            Ok(())
        })
    }

    pub(super) fn returning_accept(&self, id: &str, rows: &[&str]) -> Answer {
        self.by_hand(id, |case, found| {
            for row in rows {
                if !found.look.iter().any(|(word, _)| look_id(word) == *row) {
                    let key = value_of(case, row)?;
                    let same = |i: &usize| {
                        let r = &case.replacements[*i];
                        (r.kind, &r.original) == (key.0, &key.1)
                    };
                    // There is nothing to agree with: the value is not in the text.
                    if found.restored.missing.iter().any(same) {
                        return Err(texts::REVIEW_CHANGED.into());
                    }
                }
                case.hand.accepted.insert((*row).to_string());
            }
            Ok(())
        })
    }

    pub(super) fn returning_put(&self, id: &str, row: &str, paragraph: usize, from: usize, to: usize) -> Answer {
        self.by_hand(id, |case, found| {
            let (kind, original) = value_of(case, row)?;
            let text = found.text(paragraph)?;
            let ends = restore::byte_of(text, from).zip(restore::byte_of(text, to)).filter(|(a, b)| a <= b);
            let (a, b) = ends.ok_or(texts::REVIEW_CHANGED)?;
            let at = if a == b { word_at(text, a) } else { trimmed(text, a..b) };
            if at.is_empty() {
                return Err(texts::EMPTY_FIELD.into());
            }
            let (paragraph, at) = match &found.finished {
                // A line that the translation does not have takes nothing.
                Some(f) => f.sent(paragraph, &at).filter(|(_, at)| !at.is_empty()).ok_or(texts::NOT_EDITED)?,
                None => (paragraph, at),
            };
            let text = &found.sent[paragraph].text;
            let (from, to) = (utf16(text, at.start), utf16(text, at.end));
            case.hand.places.retain(|p| p.paragraph != paragraph || p.to <= from || to <= p.from);
            case.hand.places.push(Pin { kind, original, paragraph, from, to, away: false });
            Ok(())
        })
    }

    pub(super) fn returning_take(&self, id: &str, row: &str, paragraph: usize, from: usize) -> Answer {
        self.by_hand(id, |case, found| {
            let (kind, original) = value_of(case, row)?;
            let text = found.text(paragraph)?;
            let here = found.restored.spots.iter().find(|s| {
                let r = &case.replacements[s.index];
                let shown = found.place(s.paragraph, &s.range);
                shown.is_some_and(|(p, at)| p == paragraph && utf16(text, at.start) == from)
                    && (r.kind, &r.original) == (kind, &original)
            });
            let spot = here.ok_or(texts::REVIEW_CHANGED)?;
            let (paragraph, text) = (spot.paragraph, &found.sent[spot.paragraph].text);
            let (from, to) = (utf16(text, spot.range.start), utf16(text, spot.range.end));
            case.hand.places.retain(|p| p.paragraph != paragraph || p.to <= from || to <= p.from);
            case.hand.places.push(Pin { kind, original, paragraph, from, to, away: true });
            Ok(())
        })
    }

    pub(super) fn returning_undo(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let pair = self.pair(id, &case)?;
        if let Some(before) = case.hand.before.take() {
            case.hand.places = before.places;
            case.hand.accepted = before.accepted;
            if let Some((_, list)) = &mut case.spellings {
                *list = before.spellings;
            }
            self.update(id, &case)?;
        }
        self.table(id, &case, &pair)
    }

    /// The page of the translation.
    pub(super) fn returning_page(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        if let Some(view) = self.finished_page(id, &case)? {
            return Ok(view);
        }
        let package = sent(&self.vault, id, &case)?;
        let ps = package.paragraphs().map_err(not_word)?;
        page(id, &case, &package, &ps)
    }

    /// Hard pages are shown as they will be saved. Nothing for all others: they are shown as they came.
    fn finished_page(&self, id: &str, case: &Case) -> Result<Option<Value>, String> {
        if !is_hard(&corrected(&self.vault, id, case, &[])?) {
            return Ok(None);
        }
        let found = self.searched(id, case, &self.pair(id, case)?, &|_| ())?;
        let Some(f) = &found.finished else { return Ok(None) };
        let mut view = f.page(case, &found.sent)?;
        merge(&mut view, json!({"id": id, "undo": !case.back.steps.is_empty()}));
        Ok(Some(view))
    }

    /// Puts the text of a paragraph of the translation right.
    pub(super) fn returned_edit(&self, id: &str, paragraph: usize, text: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let mut package = sent(&self.vault, id, &case)?;
        let old = package.paragraphs().map_err(not_word)?;
        let Some(Rewritten { hunks, wanted, ps, patch }) = rewrite(&mut package, &old, paragraph, text)? else {
            return self.returning_page(id);
        };
        // A value that was put into these words by hand goes with them.
        let was = &old[paragraph].text;
        let places = case.hand.places.iter().filter_map(|p| {
            if p.paragraph != paragraph {
                return Some(p.clone());
            }
            let at = edit::moved(&(restore::byte_of(was, p.from)?..restore::byte_of(was, p.to)?), &hunks);
            let inside = wanted.get(at.clone()).is_some_and(|t| !t.trim().is_empty());
            inside.then(|| Pin { from: utf16(&wanted, at.start), to: utf16(&wanted, at.end), ..p.clone() })
        });
        let places = places.collect();
        step(&mut case, false, vec![patch], places);
        self.update(id, &case)?;
        self.finished_page(id, &case)?.map_or_else(|| page(id, &case, &package, &ps), Ok)
    }

    /// Removes, moves, adds or brings back things of the translation.
    pub(super) fn returned_change(&self, id: &str, args: &Value) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let mut package = sent(&self.vault, id, &case)?;
        if args["state"].as_str() != Some(state(&package).as_str()) {
            return Err(texts::SHAPE_STALE.into());
        }
        let old = package.paragraphs().map_err(not_word)?;
        let act = asked(args, &case, &package, case.back.gone.iter().map(|g| g.id).max().unwrap_or(0) + 1)?;
        let (items, back) = (act.items(args)?, act.back(&case.back.gone));
        let Reshaped { patches, from, ps, gone, items, .. } = reshape(&mut package, &old, &act, (&items, &back), &[])?;
        guard::disk(&self.data, 0).map_err(|_| texts::NO_DISK.to_string())?;
        let places = case.hand.places.iter().filter_map(|p| {
            let paragraph = from.iter().position(|o| *o == Some(p.paragraph))?;
            (!ps[paragraph].text.is_empty()).then(|| Pin { paragraph, ..p.clone() })
        });
        let places = places.collect();
        step(&mut case, true, patches, places);
        case.back.gone.extend(gone);
        self.update(id, &case)?;
        let mut view = page(id, &case, &package, &ps)?;
        view["items"] = json!(items);
        Ok(view)
    }

    pub(super) fn returned_undo(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let texts = |case: &Case| -> Result<Vec<Paragraph>, String> {
            sent(&self.vault, id, case)?.paragraphs().map_err(not_word)
        };
        let now = texts(&case)?;
        if let Some(BackStep { patches, places, .. }) = case.back.steps.pop() {
            case.back.patches.truncate(patches);
            let before = texts(&case)?;
            // Values put by hand since then stay where their paragraph is plainly the same one.
            let since = std::mem::replace(&mut case.hand.places, places);
            for pin in since {
                let same: Vec<usize> = (0..before.len())
                    .filter(|&i| now.get(pin.paragraph).is_some_and(|p| p.text == before[i].text))
                    .collect();
                let clear =
                    |p: &Pin| Some(p.paragraph) != same.first().copied() || p.to <= pin.from || pin.to <= p.from;
                if same.len() == 1 && case.hand.places.iter().all(clear) {
                    case.hand.places.push(Pin { paragraph: same[0], ..pin });
                }
            }
            case.hand.before = None;
            self.update(id, &case)?;
        }
        self.returning_page(id)
    }

    /// The translation itself, with the values marked in it.
    pub(super) fn returning_text(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        let pair = self.pair(id, &case)?;
        let found = self.searched(id, &case, &pair, &|_| ())?;
        let table = self.table(id, &case, &pair)?;
        let mut states: BTreeMap<&str, &str> = BTreeMap::new();
        let rows = table["rows"].as_array().into_iter().flatten();
        for r in rows.flat_map(|r| std::iter::once(r).chain(r["forms"].as_array().into_iter().flatten())) {
            if let (Some(id), Some(state)) = (r["id"].as_str(), r["state"].as_str()) {
                states.insert(id, state);
            }
        }
        let paragraphs: Vec<Value> = found
            .sent
            .iter()
            .enumerate()
            .map(|(n, p)| {
                let mut marks: Vec<Value> = Vec::new();
                for s in found.restored.spots.iter().filter(|s| s.paragraph == n) {
                    let r = &case.replacements[s.index];
                    let row = row_id(r.kind, &r.original);
                    let state = states.get(row.as_str()).copied().unwrap_or("ready");
                    marks.push(json!({"from": utf16(&p.text, s.range.start), "to": utf16(&p.text, s.range.end), "row": row, "state": state, "shown": s.shown}));
                }
                for (word, at) in &found.look {
                    let row = look_id(word);
                    if case.hand.accepted.contains(&row) {
                        continue;
                    }
                    for (_, at) in at.iter().filter(|(p, _)| *p == n) {
                        marks.push(json!({"from": utf16(&p.text, at.start), "to": utf16(&p.text, at.end), "row": row, "state": "look"}));
                    }
                }
                marks.sort_by_key(|m| m["from"].as_u64());
                json!({"paragraph": n, "part": part(&p.part), "name": p.part, "n": found.numbers.get(n), "text": p.text, "marks": marks})
            })
            .collect();
        Ok(json!({ "paragraphs": paragraphs }))
    }
}

fn page(id: &str, case: &Case, package: &Package, ps: &[Paragraph]) -> Answer {
    let mut view = sheets(package, ps, &case.back.gone, true, &case.title)?;
    merge(&mut view, json!({"id": id, "undo": !case.back.steps.is_empty()}));
    Ok(view)
}

/// Notes a change of the translation. The step back of the table belongs to the text before it.
fn step(case: &mut Case, shape: bool, patches: Vec<crate::vault::Patch>, places: Vec<Pin>) {
    let before = std::mem::replace(&mut case.hand.places, places);
    case.back.steps.push(BackStep { patches: case.back.patches.len(), shape, places: before });
    case.back.patches.extend(patches);
    case.hand.before = None;
}

fn value_of(case: &Case, row: &str) -> Result<(Kind, String), String> {
    let of = |r: &&Replacement| row_id(r.kind, &r.original) == row;
    case.replacements.iter().find(of).map(|r| (r.kind, r.original.clone())).ok_or(texts::REVIEW_CHANGED.into())
}

fn word_at(text: &str, at: usize) -> Range<usize> {
    let inside = |c: &char| c.is_alphanumeric() || matches!(c, '-' | '\'' | '’' | 'ʼ');
    let start = text[..at].chars().rev().take_while(inside).map(char::len_utf8).sum::<usize>();
    let end = text[at..].chars().take_while(inside).map(char::len_utf8).sum::<usize>();
    trimmed(text, at - start..at + end)
}

fn trimmed(text: &str, at: Range<usize>) -> Range<usize> {
    let piece = &text[at.clone()];
    let start = at.start + piece.len() - piece.trim_start().len();
    start..(start + piece.trim().len())
}

/// A place in the translation, without the original. Its numbers are those of the page that the person sees.
fn spot(found: &Searched, paragraph: usize, at: &Range<usize>) -> Value {
    let place = found.place(paragraph, at);
    let (p, at, n) = match (&found.finished, &place) {
        (Some(f), Some((i, at))) => (&f.ps[*i], at, f.numbers.get(*i)),
        _ => (&found.sent[paragraph], at, found.numbers.get(paragraph)),
    };
    let (before, after) = around(&p.text, at);
    let mut value = json!({
        "part": part(&p.part), "name": p.part, "n": n, "paragraph": place.as_ref().map(|(i, _)| i),
        "from": utf16(&p.text, at.start), "to": utf16(&p.text, at.end),
        "before": before, "found": &p.text[at.clone()], "after": after,
    });
    if place.is_none() {
        merge(&mut value, json!({"n": null, "from": null, "to": null}));
    }
    value
}

#[allow(clippy::too_many_arguments)]
fn row(
    case: &Case,
    pair: &Pair,
    found: &Searched,
    (kind, original): (Kind, &str),
    first: usize,
    spelling: Option<&Spelling>,
    spots: &[&Spot],
    missing: &[usize],
) -> Row {
    let id = row_id(kind, original);
    let to = case.spellings.as_ref().map_or(case.lang, |(to, _)| *to);
    let (alone, certain) = restore::unlisted(&case.replacements[first], case.lang, to);
    let mut why = BTreeSet::new();
    let mut unsure = false;
    for s in spots {
        let (code, doubt) = match s.way {
            Way::Letters => continue,
            Way::Sound { sure } => ("sound", !sure),
            Way::Place => ("place", true),
            Way::Real => ("real", true),
            Way::Hand => ("by_hand", false),
        };
        why.insert(code);
        unsure |= doubt;
    }
    if let Some(s) = spelling {
        let (code, doubt) = match s.origin {
            Origin::Known => (None, false),
            Origin::Rules => (Some("rules"), true),
            Origin::Model => (Some("model"), true),
            Origin::Person => (Some("by_hand"), false),
        };
        why.extend(code);
        unsure |= doubt || s.other.is_some();
        if s.other.is_some() {
            why.insert("differ");
        }
    }
    if spelling.is_none() && !certain {
        why.insert("rules");
        unsure = true;
    }
    if !missing.is_empty() {
        why.insert("not_found");
    }
    let (rank, state) = match () {
        () if !missing.is_empty() => (0, "missing"),
        () if unsure && !case.hand.accepted.contains(&id) => (1, "check"),
        () => (2, "ready"),
    };
    let from_source = |place: &mut Value, index: usize| {
        let r = &case.replacements[index];
        let (before, after) = around(&pair.ps[r.paragraph].text, &r.range);
        place["source_paragraph"] = json!(r.paragraph);
        place["source_before"] = json!(before);
        place["source_after"] = json!(after);
    };
    let mut list: Vec<Value> = Vec::new();
    for i in missing {
        let p = &pair.ps[case.replacements[*i].paragraph];
        let mut place = json!({"part": part(&p.part), "name": p.part, "n": null, "paragraph": null, "from": null, "to": null, "before": "", "found": null, "after": "", "by_hand": false});
        from_source(&mut place, *i);
        list.push(place);
    }
    for s in spots {
        let mut place = spot(found, s.paragraph, &s.range);
        place["by_hand"] = json!(s.way == Way::Hand);
        place["shown"] = json!(s.shown);
        from_source(&mut place, s.index);
        list.push(place);
    }
    let result = spelling.map_or(alone, |s| s.text.clone());
    let mut value = json!({
        "id": id, "kind": name(kind), "original": original, "stand_in": case.replacements[first].mock,
        "result": result, "state": state, "why": why, "places": list,
    });
    if let Some(other) = spelling.and_then(|s| s.other.as_ref()) {
        value["other"] = json!(other);
    }
    let words = original.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).count();
    Row { value, rank, first, words, kind, original: original.to_string() }
}

/// The same person once, with the other forms of the name below. A short form that fits two people stays alone.
fn grouped(rows: Vec<Row>) -> Vec<Value> {
    let mut parent: Vec<Option<usize>> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let larger = |j: &usize| {
            let o = &rows[*j];
            *j != i
                && o.kind == Kind::Person
                && part_of(&r.original, &o.original)
                && (!part_of(&o.original, &r.original) || (o.words, i) > (r.words, *j))
        };
        let all: Vec<usize> = if r.kind == Kind::Person { (0..rows.len()).filter(larger).collect() } else { vec![] };
        // Only names of one person contain each other.
        let top = all.iter().copied().max_by_key(|j| (rows[*j].words, rows.len() - j));
        parent.push(top.filter(|t| all.iter().all(|j| part_of(&rows[*j].original, &rows[*t].original))));
    }
    let top = |mut i: usize| {
        // Parents are always longer, so this ends; the limit is for names that only look alike.
        for _ in 0..rows.len() {
            match parent[i] {
                Some(p) => i = p,
                None => break,
            }
        }
        i
    };
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..rows.len() {
        groups.entry(top(i)).or_default().push(i);
    }
    let mut out: Vec<(usize, usize, Value)> = groups
        .into_iter()
        .map(|(head, list)| {
            let mut value = rows[head].value.clone();
            let forms: Vec<Value> = list.iter().filter(|i| **i != head).map(|i| rows[*i].value.clone()).collect();
            value["forms"] = json!(forms);
            let rank = list.iter().map(|i| rows[*i].rank).min().unwrap_or(2);
            let first = list.iter().map(|i| rows[*i].first).min().unwrap_or(0);
            (rank, first, value)
        })
        .collect();
    out.sort_by_key(|(rank, first, _)| (*rank, *first));
    out.into_iter().map(|(.., value)| value).collect()
}
