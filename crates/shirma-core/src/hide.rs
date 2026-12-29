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
    let mut best = hide_once(pkg, ps, findings, seed)?;
    for i in 1..ATTEMPTS {
        if best.leaks.is_empty() {
            break;
        }
        let next = hide_once(pkg, ps, findings, seed.wrapping_add(i.wrapping_mul(0x9e37_79b9_7f4a_7c15)))?;
        if next.leaks.len() < best.leaks.len() {
            best = next;
        }
    }
    Ok(best)
}

fn hide_once(pkg: &Package, ps: &[Paragraph], findings: &[Vec<Finding>], seed: u64) -> Result<Hidden, DocxError> {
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
            // "0,00" gives nobody away, and reports have hundreds of such cells.
            let has_letters = original.chars().any(char::is_alphabetic);
            if !has_letters && !original.chars().any(|c| ('1'..='9').contains(&c)) {
                continue;
            }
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
    let cleaned = sanitize::sanitize(&mut out)?;
    let leaks = leaks(&out, &replacements)?;
    Ok(Hidden { file: out.write()?, lang, replacements, cleaned, leaks })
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
}

impl Secrets {
    fn new(replacements: &[Replacement]) -> Self {
        let mut s = Self::default();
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
        s.values.retain(|v| v.len() >= 5);
        s
    }

    fn word(&self, token: &str) -> bool {
        let low = token.to_lowercase();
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

    fn in_text(&self, text: &str) -> bool {
        let capital = |t: &String| t.chars().next().is_some_and(char::is_uppercase);
        tokens(text).iter().filter(|t| capital(t)).any(|t| self.word(t)) || self.value(text, 5)
    }

    /// Attributes hold many sizes like `w:w="10000"`, so short numbers are not searched for there.
    fn in_attribute(&self, value: &str) -> bool {
        tokens(value).iter().any(|t| self.words.contains(&t.to_lowercase())) || self.value(value, 7)
    }
}

/// Letters and digits without separators: the character, whether it starts a word, whether it ends one.
fn squash(text: &str) -> Vec<(char, bool, bool)> {
    let chars: Vec<char> = text.chars().collect();
    let solid = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(|c| c.is_alphanumeric());
    let mut out = Vec::new();
    for (i, c) in chars.iter().enumerate().filter(|(_, c)| c.is_alphanumeric()) {
        let (starts, ends) = (!solid(i.checked_sub(1)), !solid(Some(i + 1)));
        out.extend(c.to_lowercase().map(|c| (c, starts, ends)));
    }
    out
}

/// Looks for the originals in the finished file: in the text, the properties and any attributes.
fn leaks(pkg: &Package, replacements: &[Replacement]) -> Result<Vec<usize>, DocxError> {
    let secrets = Secrets::new(replacements);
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
        Secrets::new(&list.iter().map(r).collect::<Vec<_>>())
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
