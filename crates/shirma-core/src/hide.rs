//! First half of the way: a document with findings → a document with mocks.

use crate::docx::{DocxError, Package, Paragraph, ParagraphEdit};
use crate::lang::Lang;
use crate::mock::{Mocker, keeps, name_words, split};
use crate::rules::{self, Finding, Kind};
use crate::sanitize::{self, Report};
use crate::xml::{self, Scanner, TokenKind, splice};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ops::Range;

/// One replacement. This is enough to put everything back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replacement {
    pub paragraph: usize,
    /// Position in the original paragraph.
    pub range: Range<usize>,
    pub kind: Kind,
    pub original: String,
    pub mock: String,
}

#[derive(Debug)]
pub struct Hidden {
    pub file: Vec<u8>,
    pub lang: Lang,
    pub replacements: Vec<Replacement>,
    pub cleaned: Report,
    /// Paragraphs that still hold hidden data after replacement. Until this is empty, do not hand out the file.
    pub leaks: Vec<usize>,
}

/// A mock may happen to match real data from another place. Then we try other mocks.
const ATTEMPTS: u64 = 5;

pub fn hide(pkg: &Package, ps: &[Paragraph], findings: &[Vec<Finding>], seed: u64) -> Result<Hidden, DocxError> {
    hide_allowing(pkg, ps, findings, seed, &BTreeSet::new())
}

/// `allowed` holds what the person has explicitly left visible: it does not count as a leak.
pub fn hide_allowing(
    pkg: &Package,
    ps: &[Paragraph],
    findings: &[Vec<Finding>],
    seed: u64,
    allowed: &BTreeSet<String>,
) -> Result<Hidden, DocxError> {
    let mut best = hide_once(pkg, ps, findings, seed, allowed)?;
    for i in 1..ATTEMPTS {
        if best.leaks.is_empty() {
            break;
        }
        let next = hide_once(pkg, ps, findings, seed.wrapping_add(i.wrapping_mul(0x9e37_79b9_7f4a_7c15)), allowed)?;
        if next.leaks.len() < best.leaks.len() {
            best = next;
        }
    }
    Ok(best)
}

/// Every form in which a piece of text is compared with hidden data: each word and the whole without separators.
pub fn forms(text: &str) -> Vec<String> {
    let mut out: Vec<String> = tokens(text).iter().map(|t| t.to_lowercase()).collect();
    out.push(squash(text).into_iter().map(|(c, ..)| c).collect());
    out
}

/// Visible places that repeat hidden data: the same word elsewhere, the same number in another notation.
pub fn exposed(ps: &[Paragraph], findings: &[Vec<Finding>], allowed: &BTreeSet<String>) -> Vec<(usize, Range<usize>)> {
    let replacements: Vec<Replacement> = findings
        .iter()
        .enumerate()
        .flat_map(|(paragraph, fs)| {
            fs.iter().map(move |f| Replacement {
                paragraph,
                range: f.range.clone(),
                kind: f.kind,
                original: ps[paragraph].text[f.range.clone()].to_string(),
                mock: String::new(),
            })
        })
        .collect();
    let secrets = Secrets::new(&replacements, allowed);
    let mut out = Vec::new();
    for (i, p) in ps.iter().enumerate() {
        // Hidden places and laws turn into spaces, so positions stay the same.
        let closed = findings[i].iter().map(|f| f.range.clone()).chain(rules::law_numbers(&p.text));
        let text =
            splice(&p.text, merge(closed.collect()).into_iter().map(|r| (r.clone(), " ".repeat(r.len()))).collect());
        let mut found: Vec<Range<usize>> = secrets.places(&text);
        let mut start = None;
        for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
            if c.is_alphanumeric() || matches!(c, '\'' | '’') && start.is_some() {
                start.get_or_insert(at);
            } else if let Some(from) = start.take() {
                let word = &text[from..at];
                let secret = |t: &String| t.chars().next().is_some_and(char::is_uppercase) && secrets.word(t);
                if tokens(word).iter().any(secret) {
                    found.push(from..at);
                }
            }
        }
        out.extend(merge(found).into_iter().map(|r| (i, r)));
    }
    out
}

fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start < last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

fn hide_once(
    pkg: &Package,
    ps: &[Paragraph],
    findings: &[Vec<Finding>],
    seed: u64,
    allowed: &BTreeSet<String>,
) -> Result<Hidden, DocxError> {
    let whole = ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n");
    let lang = Lang::detect(&whole);
    let mut mocker = Mocker::new(lang, seed, &whole);
    let surface = |i: usize, f: &Finding| ps[i].text[f.range.clone()].to_string();
    let all: Vec<(Kind, String)> =
        findings.iter().enumerate().flat_map(|(i, fs)| fs.iter().map(move |f| (f.kind, surface(i, f)))).collect();
    mocker.learn(&all);

    let mut replacements = Vec::new();
    let mut edits = Vec::new();
    for (paragraph, fs) in findings.iter().enumerate() {
        let mut list = Vec::new();
        for f in fs {
            let original = surface(paragraph, f);
            let mock = mocker.mock(f.kind, &original);
            list.push((f.range.clone(), mock.clone()));
            replacements.push(Replacement { paragraph, range: f.range.clone(), kind: f.kind, original, mock });
        }
        if !list.is_empty() {
            edits.push(ParagraphEdit { paragraph, replacements: list });
        }
    }
    let mut out = pkg.clone();
    out.replace(ps, &edits)?;
    if !recorded(ps, findings, &replacements, &out.paragraphs()?) {
        return Err(DocxError::Unrecorded);
    }
    let cleaned = sanitize::sanitize(&mut out)?;
    let leaks = leaks(&out, &replacements, allowed)?;
    Ok(Hidden { file: out.write()?, lang, replacements, cleaned, leaks })
}

/// Every hidden place must have its own mock and position in the record, and the document must hold exactly these
/// mocks in exactly these positions. Otherwise the data could not be put back, and the file is not made.
fn recorded(ps: &[Paragraph], findings: &[Vec<Finding>], list: &[Replacement], out: &[Paragraph]) -> bool {
    let places = |i: usize| list.iter().filter(move |r| r.paragraph == i);
    let solid = |t: &str| t.split_whitespace().collect::<String>();
    out.len() == ps.len()
        && ps.iter().enumerate().all(|(i, p)| {
            places(i).map(|r| &r.range).eq(findings[i].iter().map(|f| &f.range))
                && places(i).all(|r| p.text[r.range.clone()] == r.original && !r.mock.trim().is_empty())
                && solid(&masked_text(p, i, list)) == solid(&out[i].text)
        })
}

/// Paragraph text with mocks: what the translator will see.
pub fn masked_text(p: &Paragraph, index: usize, replacements: &[Replacement]) -> String {
    let edits =
        replacements.iter().filter(|r| r.paragraph == index).map(|r| (r.range.clone(), r.mock.clone())).collect();
    splice(&p.text, edits)
}

/// The real data in a form convenient for searching.
#[derive(Default)]
struct Secrets {
    /// Words of names and titles in lower case.
    words: BTreeSet<String>,
    /// Stems of names and cities: they catch other grammatical cases.
    stems: BTreeSet<String>,
    /// Numbers, phones, dates and amounts without spaces and punctuation.
    values: BTreeSet<Vec<char>>,
    /// Left visible by the person.
    allowed: BTreeSet<String>,
}

impl Secrets {
    fn new(replacements: &[Replacement], allowed: &BTreeSet<String>) -> Self {
        let mut s = Self { allowed: allowed.clone(), ..Self::default() };
        for r in replacements {
            let named = matches!(r.kind, Kind::Person | Kind::City | Kind::Address | Kind::Other);
            let coded = matches!(r.kind, Kind::DocNumber | Kind::Account | Kind::Number | Kind::Amount);
            if named || coded || r.kind == Kind::Org {
                for t in tokens(&r.original) {
                    let capital = t.chars().next().is_some_and(char::is_uppercase);
                    if !capital || t.chars().count() < 4 || keeps(&t) || t.chars().any(|c| c.is_ascii_digit()) {
                        continue;
                    }
                    let stem = split(&t, false).1;
                    if named && stem.chars().count() >= 4 {
                        s.stems.insert(stem);
                    }
                    s.words.insert(t.to_lowercase());
                }
            }
            let digits = r.original.chars().filter(char::is_ascii_digit).count();
            if digits >= 5 || matches!(r.kind, Kind::Email | Kind::Url) {
                s.values.insert(squash(&r.original).into_iter().map(|(c, ..)| c).collect());
            }
            for t in tokens(&r.original).into_iter().filter(|t| t.chars().filter(char::is_ascii_digit).count() >= 5) {
                s.values.insert(squash(&t).into_iter().map(|(c, ..)| c).collect());
            }
        }
        s.words.retain(|w| !allowed.contains(w));
        s.values.retain(|v| v.len() >= 5 && !allowed.contains(&v.iter().collect::<String>()));
        s
    }

    fn word(&self, token: &str) -> bool {
        let low = token.to_lowercase();
        if self.allowed.contains(&low) {
            return false;
        }
        let length = low.chars().count();
        self.words.contains(&low)
            || self.stems.iter().any(|s| low.starts_with(s.as_str()) && length <= s.chars().count() + 3)
    }

    /// The whole value, from boundary to boundary: "10000" inside someone else's account number does not count.
    fn value(&self, text: &str, shortest: usize) -> bool {
        let chars = squash(text);
        self.values.iter().filter(|v| v.len() >= shortest).any(|v| {
            chars.windows(v.len()).any(|w| w[0].1 && w[v.len() - 1].2 && w.iter().zip(v).all(|((c, ..), k)| c == k))
        })
    }

    /// Where the values are, in bytes.
    fn places(&self, text: &str) -> Vec<Range<usize>> {
        let chars = squash(text);
        let mut out = Vec::new();
        for v in &self.values {
            for w in chars.windows(v.len()) {
                let last = w[v.len() - 1];
                if w[0].1 && last.2 && w.iter().zip(v).all(|((c, ..), k)| c == k) {
                    let end = last.3 + text[last.3..].chars().next().map_or(0, char::len_utf8);
                    // Pieces around a hidden place are not one value.
                    if !text[w[0].3..end].contains("    ") {
                        out.push(w[0].3..end);
                    }
                }
            }
        }
        out
    }

    fn in_text(&self, text: &str) -> bool {
        let capital = |t: &String| t.chars().next().is_some_and(char::is_uppercase);
        tokens(text).iter().filter(|t| capital(t)).any(|t| self.word(t)) || self.value(text, 5)
    }

    /// Attributes hold many sizes like `w:w="10000"`, so short numbers are not searched for there.
    fn in_attribute(&self, value: &str) -> bool {
        tokens(value).iter().any(|t| self.words.contains(&t.to_lowercase())) || self.value(value, 7)
    }
}

/// Letters and digits without separators: the character, whether it starts a word, whether it ends one, its byte.
fn squash(text: &str) -> Vec<(char, bool, bool, usize)> {
    let (bytes, chars): (Vec<usize>, Vec<char>) = text.char_indices().unzip();
    let solid = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(|c| c.is_alphanumeric());
    let mut out = Vec::new();
    for (i, c) in chars.iter().enumerate().filter(|(_, c)| c.is_alphanumeric()) {
        let (starts, ends) = (!solid(i.checked_sub(1)), !solid(Some(i + 1)));
        out.extend(c.to_lowercase().map(|c| (c, starts, ends, bytes[i])));
    }
    out
}

/// Looks for the originals in the finished file: in the text, the properties and any attributes.
fn leaks(pkg: &Package, replacements: &[Replacement], allowed: &BTreeSet<String>) -> Result<Vec<usize>, DocxError> {
    let secrets = Secrets::new(replacements, allowed);
    let mut out: BTreeSet<usize> = replacements.iter().filter(|r| r.mock == r.original).map(|r| r.paragraph).collect();
    for (i, p) in pkg.paragraphs()?.iter().enumerate() {
        // Numbers and dates of laws stay visible by the owner's decision.
        let laws = rules::law_numbers(&p.text).into_iter().map(|l| (l, " | ".to_string())).collect();
        if secrets.in_text(&splice(&p.text, laws)) {
            out.insert(i);
        }
    }
    let read = pkg.text_parts();
    for e in &pkg.entries {
        if e.data.is_empty() || !e.name.ends_with(".xml") && !e.name.ends_with(".rels") {
            continue;
        }
        let src = pkg.part_str(&e.name)?;
        for t in Scanner::new(src) {
            let t = t.map_err(|x| DocxError::BadXml { part: e.name.clone(), offset: x.offset })?;
            let found = match t.kind {
                TokenKind::Open | TokenKind::Empty => xml::attributes(src, t.range)
                    .into_iter()
                    .any(|(_, r)| secrets.in_attribute(&xml::unescape(&src[r]))),
                TokenKind::Text if !read.contains(&e.name) => secrets.in_text(&xml::unescape(&src[t.range])),
                _ => false,
            };
            if found {
                out.insert(usize::MAX);
            }
        }
    }
    Ok(out.into_iter().collect())
}

fn tokens(text: &str) -> Vec<String> {
    let mut out: Vec<String> =
        text.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(str::to_string).collect();
    out.extend(name_words(text).into_iter().filter(|w| w.contains(['\'', '’'])).map(str::to_string));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets(list: &[(Kind, &str)]) -> Secrets {
        let r = |(kind, o): &(Kind, &str)| Replacement {
            paragraph: 0,
            range: 0..o.len(),
            kind: *kind,
            original: (*o).to_string(),
            mock: String::new(),
        };
        Secrets::new(&list.iter().map(r).collect::<Vec<_>>(), &BTreeSet::new())
    }

    #[test]
    fn every_hidden_place_has_a_mock_and_a_position() {
        let lines = ["Сума 0,00 грн і X", "Ім’я: Оля\tтел. 7", "Разом 7, 7 та 0,00"];
        let ps = Package::plain(&lines).paragraphs().unwrap();
        let pkg = Package::plain(&lines);
        let words = [(0, "0,00"), (0, "X"), (1, "Оля\tтел. 7"), (2, "7"), (2, "0,00")];
        let mut findings = vec![vec![]; ps.len()];
        for (i, w) in words {
            let at = ps[i].text.find(w).unwrap();
            let kind = if w.starts_with(|c: char| c.is_ascii_digit()) { Kind::Number } else { Kind::Other };
            findings[i].push(Finding { range: at..at + w.len(), kind });
        }
        for f in &mut findings {
            f.sort_by_key(|f| f.range.start);
        }
        for seed in 0..50 {
            let h = hide(&pkg, &ps, &findings, seed).unwrap();
            assert_eq!(h.replacements.len(), words.len());
            for r in &h.replacements {
                assert!(r.mock != r.original && !r.mock.is_empty(), "{r:?}");
                assert_eq!(ps[r.paragraph].text[r.range.clone()], r.original);
            }
            // One record less, and the check refuses.
            let out = Package::read(&h.file).unwrap().paragraphs().unwrap();
            assert!(recorded(&ps, &findings, &h.replacements, &out));
            assert!(!recorded(&ps, &findings, &h.replacements[1..], &out));
        }
    }

    #[test]
    fn every_way_to_write_a_secret_is_noticed() {
        let s = secrets(&[
            (Kind::Person, "Мельникова Ольга"),
            (Kind::Phone, "+375 29 614-73-05"),
            (Kind::Date, "05.04.2024"),
            (Kind::Email, "info@sozh.by"),
            (Kind::Amount, "10 000"),
        ]);
        for t in
            ["МЕЛЬНИКОВА", "вручено Мельниковой", "тел. 375(29)6147305", "до 05/04/2024", "INFO@SOZH.BY", "10000 руб."]
        {
            assert!(s.in_text(t), "{t}");
        }
        for t in ["мельница", "счёт 4100007", "05.05.2024", "Продавец обязуется", "14 73"]
        {
            assert!(!s.in_text(t), "{t}");
        }
        assert!(s.in_attribute("melnik/мельникова.docx") && !s.in_attribute("10000"));
    }
}
