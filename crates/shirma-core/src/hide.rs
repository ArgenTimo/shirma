//! First half of the way: a document with findings → a document with mocks.

use crate::comb::{self, View};
use crate::detect;
use crate::docx::{DocxError, Package, Paragraph, ParagraphEdit};
use crate::lang::{self, Lang, distance, is_cyrillic, plain_latin, skeleton, to_latin};
use crate::mock::{Mocker, keeps, keeps_in_name, split};
use crate::ocr::plain_digit;
use crate::restore::{self, Source};
use crate::rules::{self, Finding, Kind, overlaps};
use crate::sanitize::{self, Report};
use crate::xml::{self, Scanner, TokenKind, splice};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use twins::Twins;

#[path = "hide/twins.rs"]
mod twins;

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
    /// Paragraphs that did not come back exactly when the file was restored on the spot. The person decides about them.
    pub unsure: Vec<usize>,
    /// The file could not be restored on the spot at all: nothing is known about it.
    pub unchecked: bool,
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
    hide_with(pkg, ps, findings, seed, (allowed, &BTreeSet::new()))
}

/// `keyed` holds the values for which the person wants a key and no made-up words, as [`identity`] writes them.
pub(crate) fn hide_with(
    pkg: &Package,
    ps: &[Paragraph],
    findings: &[Vec<Finding>],
    seed: u64,
    (allowed, keyed): (&BTreeSet<String>, &BTreeSet<String>),
) -> Result<Hidden, DocxError> {
    let mut keyed = keyed.clone();
    let mut best = hide_safely(pkg, ps, findings, seed, allowed, &keyed)?;
    for i in 1.. {
        // A file that leaks is not handed out at all, so there is nothing to restore.
        if !best.leaks.is_empty() {
            break;
        }
        // The check may only help: a mistake in it must not stop the work.
        let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| not_back(pkg, ps, &best)));
        let Ok(Ok(unsure)) = checked else {
            best.unchecked = true;
            break;
        };
        best.unsure = unsure;
        if best.unsure.is_empty() || i > OTHER_WORDS + KEYED {
            break;
        }
        // Other words first: they read better in a translation than a key. Then each value of the place is one key.
        if i > OTHER_WORDS {
            let places = best.replacements.iter().filter(|r| best.unsure.contains(&r.paragraph));
            // Numbers come back by themselves more often than words do, and a key in one half of a paper looks like
            // another number beside the mock in the other half.
            let all = i > OTHER_WORDS + 1;
            let values = places.map(|r| (r.kind, r.original.clone()));
            keyed.extend(values.filter(|(k, v)| all || !twins::has_numbers(*k, v)).map(|(k, v)| identity(k, &v)));
        }
        let next = hide_safely(pkg, ps, findings, seed.wrapping_add(i.wrapping_mul(OTHER_SEED)), allowed, &keyed)?;
        if next.leaks.is_empty() {
            best = next;
        }
    }
    Ok(best)
}

/// How many times other words are tried for a file that does not come back, and how many times keys are.
const OTHER_WORDS: u64 = 2;
const KEYED: u64 = 3;
const OTHER_SEED: u64 = 0xd1b5_4a32_d192_ed03;

/// One name for all spellings of a number: they are treated in the same way.
pub(crate) fn identity(kind: Kind, value: &str) -> String {
    let value = &plain(&comb::solid(value));
    if twins::has_numbers(kind, value) { twins::same_number(kind, value) } else { value.to_string() }
}

/// The file is restored at once, untranslated, and compared with the original. Whatever is lost here would be lost
/// after a translation too, and nobody would notice.
pub(crate) fn not_back(pkg: &Package, ps: &[Paragraph], hidden: &Hidden) -> Result<Vec<usize>, DocxError> {
    let list = &hidden.replacements;
    if list.is_empty() {
        return Ok(vec![]);
    }
    let source = Source { package: pkg, paragraphs: ps, replacements: list, lang: hidden.lang };
    let words = restore::spellings(list, hidden.lang, hidden.lang, &mut restore::NoPhrases);
    let back = restore::restore_with(
        &source,
        &Package::read(&hidden.file)?,
        hidden.lang,
        &words,
        &|_| (),
        restore::Wish::default(),
    )?;
    let back = Package::read(&back.file)?.paragraphs()?;
    if back.len() != ps.len() {
        return Ok(list.iter().map(|r| r.paragraph).collect::<BTreeSet<_>>().into_iter().collect());
    }
    // All paragraphs: an ordinary word taken for a mock changes a place where nothing was hidden.
    Ok((0..ps.len()).filter(|i| back[*i].text != ps[*i].text).collect())
}

/// Tries other mocks while one of them happens to match real data.
fn hide_safely(
    pkg: &Package,
    ps: &[Paragraph],
    findings: &[Vec<Finding>],
    seed: u64,
    allowed: &BTreeSet<String>,
    keyed: &BTreeSet<String>,
) -> Result<Hidden, DocxError> {
    let mut best = hide_once(pkg, ps, findings, seed, allowed, false, keyed)?;
    for i in 1..ATTEMPTS {
        if best.leaks.is_empty() {
            break;
        }
        let seed = seed.wrapping_add(i.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        // The last attempt puts numbered keys where a mock still repeats real data, so there is always a way out.
        let next = hide_once(pkg, ps, findings, seed, allowed, i + 1 == ATTEMPTS, keyed)?;
        if next.leaks.len() < best.leaks.len() {
            best = next;
        }
    }
    Ok(best)
}

/// Every form in which a piece of text is compared with hidden data: each word and the whole without separators.
pub fn forms(text: &str) -> Vec<String> {
    let text = &comb::solid(text);
    let mut out: Vec<String> = tokens(text).into_iter().map(|(_, t)| t.to_lowercase()).collect();
    out.push(squash(text).into_iter().map(|(c, ..)| c).collect());
    out
}

/// Visible places that repeat hidden data: the same word elsewhere, the same number in another notation.
pub fn exposed(ps: &[Paragraph], findings: &[Vec<Finding>], allowed: &BTreeSet<String>) -> Vec<(usize, Range<usize>)> {
    // «И В А Н О В» repeats a hidden name too.
    let view = View::new(ps);
    let found = exposed_words(&view.ps, &view.findings_there(findings), allowed);
    found.into_iter().map(|(i, r)| (i, view.back(i, &r))).collect()
}

fn exposed_words(
    ps: &[Paragraph],
    findings: &[Vec<Finding>],
    allowed: &BTreeSet<String>,
) -> Vec<(usize, Range<usize>)> {
    let secrets = Secrets::new(&hidden(ps, findings), allowed);
    let mut out = Vec::new();
    for (i, p) in ps.iter().enumerate() {
        // Hidden places and laws turn into spaces, so positions stay the same.
        let closed = findings[i].iter().map(|f| f.range.clone()).chain(rules::law_numbers(&p.text));
        let text =
            splice(&p.text, merge(closed.collect()).into_iter().map(|r| (r.clone(), " ".repeat(r.len()))).collect());
        let found = secrets.hits(&text, true);
        out.extend(merge(found).into_iter().map(|r| (i, r)));
    }
    out
}

/// The hidden places without mocks: enough to know what is secret.
fn hidden(ps: &[Paragraph], findings: &[Vec<Finding>]) -> Vec<Replacement> {
    let place = |paragraph: usize, f: &Finding| Replacement {
        paragraph,
        range: f.range.clone(),
        kind: f.kind,
        original: ps[paragraph].text[f.range.clone()].to_string(),
        mock: String::new(),
    };
    findings.iter().enumerate().flat_map(|(i, fs)| fs.iter().map(move |f| place(i, f))).collect()
}

/// Raised digits as ordinary ones: «284756¹» may be a number read wrongly. Letters with separate marks as whole ones and
/// no invisible characters: the same name gets the same mock.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| !is_invisible(*c)) {
        let whole = out.chars().next_back().and_then(|base| composed(base, c));
        if whole.is_some() {
            out.pop();
        }
        out.push(whole.unwrap_or_else(|| plain_digit(c).unwrap_or(c)));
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

/// A name or an address over a line break becomes one place in each line: their words have mocks of their own, so the
/// break keeps its place. A title is one whole and stays so.
fn on_one_line(ps: &[Paragraph], findings: &[Vec<Finding>]) -> Vec<Vec<Finding>> {
    let split = |text: &str, f: &Finding| -> Vec<Finding> {
        let whole = !matches!(f.kind, Kind::Person | Kind::City | Kind::Address | Kind::Other);
        if whole || !text[f.range.clone()].contains(['\n', '\t']) || comb::is_loose(&text[f.range.clone()]) {
            return vec![f.clone()];
        }
        let mut at = f.range.start;
        let mut out = Vec::new();
        for line in text[f.range.clone()].split(['\n', '\t']) {
            let start = at + line.len() - line.trim_start().len();
            if line.contains(char::is_alphanumeric) {
                out.push(Finding { range: start..start + line.trim().len(), ..f.clone() });
            }
            at += line.len() + 1;
        }
        out
    };
    ps.iter().zip(findings).map(|(p, l)| l.iter().flat_map(|f| split(&p.text, f)).collect()).collect()
}

/// The language of each paragraph. Papers of two countries say everything twice, one half after the other; a short line
/// belongs to the half it stands in.
fn tongues(ps: &[Paragraph], whole: Lang) -> Vec<Lang> {
    // Only letters that the other languages do not have count: a wrong guess would mix two spellings in one text.
    let sure = |text: &str| -> Option<Lang> {
        let text = text.to_lowercase();
        let has = |list: &str| text.contains(|c: char| list.contains(c));
        match (has("і"), has("и")) {
            _ if text.chars().filter(|c| is_cyrillic(*c)).count() < 40 => None,
            (true, false) if has("ўыэ") => Some(Lang::Be),
            (true, true) if has("їєґ") || !has("ыэъў") => Some(Lang::Uk),
            (false, true) if !has("ўїєґ") && has("ыэъёщ") => Some(Lang::Ru),
            _ => None,
        }
    };
    let found: Vec<Option<Lang>> = ps.iter().map(|p| sure(&p.text)).collect();
    if !whole.is_slavic() || found.iter().flatten().all(|l| *l == whole) {
        return vec![whole; ps.len()];
    }
    // A column of a table is one half: its short cells speak like the long ones.
    type Columns<'a> = BTreeMap<(&'a str, usize, usize), Vec<(usize, Lang)>>;
    let mut columns: Columns = BTreeMap::new();
    for (i, (p, l)) in ps.iter().zip(&found).enumerate() {
        if let (Some(c), Some(l)) = (p.cell, l) {
            columns.entry((&p.part, c.table, c.column)).or_default().push((i, *l));
        }
    }
    let column = |i: usize| {
        let c = ps[i].cell?;
        let list = columns.get(&(ps[i].part.as_str(), c.table, c.column))?;
        list.iter().min_by_key(|(k, _)| k.abs_diff(i)).map(|(_, l)| *l)
    };
    // The lines before the first long one belong to it.
    let mut now = found.iter().flatten().next().copied().unwrap_or(whole);
    let mut out = Vec::new();
    for (i, l) in found.iter().enumerate() {
        now = l.unwrap_or(now);
        out.push(l.or_else(|| column(i)).unwrap_or(now));
    }
    out
}

fn hide_once(
    pkg: &Package,
    ps: &[Paragraph],
    findings: &[Vec<Finding>],
    seed: u64,
    allowed: &BTreeSet<String>,
    keys: bool,
    keyed: &BTreeSet<String>,
) -> Result<Hidden, DocxError> {
    let findings = &on_one_line(ps, findings)[..];
    let whole = ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n");
    let lang = Lang::detect(&whole);
    let mut mocker = Mocker::new(lang, seed, &whole);
    let surface = |i: usize, f: &Finding| ps[i].text[f.range.clone()].to_string();
    let word = |i: usize, f: &Finding| plain(&comb::solid(&ps[i].text[f.range.clone()]));
    let tongues = tongues(ps, lang);
    let all: Vec<(Kind, String)> =
        findings.iter().enumerate().flat_map(|(i, fs)| fs.iter().map(move |f| (f.kind, word(i, f)))).collect();
    let langs: Vec<Lang> = findings.iter().zip(&tongues).flat_map(|(fs, l)| fs.iter().map(|_| *l)).collect();
    mocker.learn_in(&all, &langs);
    for (p, fs) in ps.iter().zip(findings) {
        mocker.stays_visible(&splice(&p.text, fs.iter().map(|f| (f.range.clone(), " ".to_string())).collect()));
    }
    let secrets = Secrets::new(&hidden(ps, findings), allowed);

    // Whole numbers first: a part of one, met earlier in the text, takes its digits from the mock of the whole.
    let mut twins = Twins::default();
    let mut codes: Vec<((Kind, String), Lang)> =
        all.iter().cloned().zip(langs).filter(|((k, v), _)| twins::has_numbers(*k, v)).collect();
    let size = |v: &str| (v.chars().filter(char::is_ascii_digit).count(), v.chars().count());
    codes.sort_by_key(|((_, v), _)| std::cmp::Reverse(size(v)));
    for ((kind, value), lang) in codes {
        if !keyed.contains(&identity(kind, &value)) {
            mocker.speaks(lang);
            let own = mocker.mock(kind, &value);
            twins.fit(kind, &value, own);
        }
    }

    let mut replacements: Vec<Replacement> = Vec::new();
    let mut edits = Vec::new();
    let mut own_keys: BTreeMap<(Kind, String), String> = BTreeMap::new();
    // Two streets may have the same numbers, so an address has a key of its own in each spelling.
    let own_name =
        |kind: Kind, value: &str| (kind, if kind == Kind::Address { value.to_string() } else { identity(kind, value) });
    for (paragraph, fs) in findings.iter().enumerate() {
        mocker.speaks(tongues[paragraph]);
        let mut list = Vec::new();
        for f in fs {
            let original = surface(paragraph, f);
            let value = word(paragraph, f);
            let own_key = own_keys.get(&own_name(f.kind, &value)).cloned();
            let mut mock = own_key.clone().unwrap_or_else(|| {
                let own = mocker.mock(f.kind, &value);
                let fitted = twins.fit(f.kind, &value, own.clone());
                // Another spelling of a number may bring digits that are real in this one.
                if mocker.is_real(f.kind, &fitted) { own } else { fitted }
            });
            if ps[paragraph].comb || comb::is_loose(&original) {
                // A box for every letter. The same letters must not stand for somebody else.
                let good = |m: &String| {
                    m.as_str() != original
                        && comb::holds(m)
                        && secrets.hits(&comb::solid(m), false).is_empty()
                        && !replacements.iter().any(|r| r.original != original && r.mock == *m)
                };
                let shape = |n: usize| comb::shaped(&mock, &original, n);
                mock = (0..60).map(shape).find(good).unwrap_or_else(|| shape(0));
            } else {
                let repeats = keys && !secrets.hits(&mock, false).is_empty();
                if own_key.is_none() && (repeats || keyed.contains(&identity(f.kind, &value))) {
                    mock = mocker.key(f.kind, &value);
                    own_keys.insert(own_name(f.kind, &value), mock.clone());
                }
                // The break itself stays in the document after the mock.
                mock = mock.replace(['\n', '\t'], " ");
            }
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
    let mut leaks = leaks(&out, &replacements, &secrets)?;
    // The same search that asks the person, so nothing is refused without a question.
    leaks.extend(exposed(ps, findings, allowed).into_iter().map(|(i, _)| i));
    leaks.sort_unstable();
    leaks.dedup();
    Ok(Hidden { file: out.write()?, lang, replacements, cleaned, leaks, unsure: vec![], unchecked: false })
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
    /// Words and stems of people and towns: they are noticed in lower case too.
    names: BTreeSet<String>,
    name_stems: BTreeSet<String>,
    /// Stems of organisations: «Берёзкой».
    org_stems: BTreeSet<String>,
    /// Surnames of three letters in all their forms: only exact matches count.
    short: BTreeSet<String>,
    /// Consonants → the Latin spelling, separately for names written in Cyrillic and in Latin letters.
    sounds: [BTreeMap<String, String>; 2],
    /// Numbers, phones, dates and amounts without spaces and punctuation.
    values: BTreeSet<Vec<char>>,
    /// Numbers with letters as they sound: «ТУ 5130-417-ШУ» and "TU 5130-417-SHU" are one number.
    codes: BTreeSet<Vec<char>>,
    /// Names, firms and addresses of several words without spaces and punctuation: together the words are secret though
    /// each may be an ordinary one. Only the document is searched for them, not the finished file: a mock may keep a part.
    wholes: BTreeSet<Vec<char>>,
    /// Firms called by one word.
    firms: BTreeSet<String>,
    /// Left visible by the person.
    allowed: BTreeSet<String>,
}

/// Mail services used by everybody: they say nothing about the person.
const MAIL: &str = "gmail.com mail.ru yandex.ru yandex.by ya.ru tut.by bk.ru list.ru inbox.ru rambler.ru ukr.net i.ua \
    meta.ua outlook.com hotmail.com icloud.com yahoo.com yahoo.it libero.it virgilio.it tiscali.it alice.it proton.me \
    gmx.com example.org example.com example.net";

impl Secrets {
    fn new(replacements: &[Replacement], allowed: &BTreeSet<String>) -> Self {
        let solid = |t: &str| squash(t).into_iter().map(|(c, ..)| c).collect::<String>();
        let mut s = Self::default();
        for a in allowed {
            s.allowed.extend(tokens(a).into_iter().map(|(_, t)| t.to_lowercase()));
            s.allowed.insert(solid(a));
        }
        for r in replacements {
            let r = &Replacement { original: comb::solid(&r.original), ..r.clone() };
            let person = matches!(r.kind, Kind::Person | Kind::City);
            let named = person || matches!(r.kind, Kind::Address | Kind::Other);
            let coded = matches!(r.kind, Kind::DocNumber | Kind::Account | Kind::Number | Kind::Amount);
            if named || coded || r.kind == Kind::Org {
                for (_, t) in tokens(&r.original) {
                    let capital = t.chars().next().is_some_and(char::is_uppercase);
                    let low = t.to_lowercase();
                    let size = low.chars().count();
                    if t.chars().any(|c| c.is_ascii_digit()) {
                        // The name inside a login: «melnikova85».
                        if !matches!(r.kind, Kind::Account | Kind::DocNumber | Kind::Address) && size >= 5 {
                            let runs = low.split(|c: char| !c.is_alphabetic()).filter(|x| x.chars().count() >= 5);
                            s.names.extend(runs.map(str::to_string));
                        }
                        continue;
                    }
                    let ordinary = matches!(r.kind, Kind::Org | Kind::Address) && detect::is_ordinary(&t);
                    let kept = if r.kind == Kind::Person { keeps_in_name(&t, &r.original) } else { keeps(&t) };
                    if kept || ordinary || !(capital || r.kind == Kind::Person) {
                        continue;
                    }
                    if size == 3 && r.kind == Kind::Person {
                        s.short.extend(forms_of_three(&low));
                    }
                    if size < 4 {
                        continue;
                    }
                    let stem = split(&t, false).1;
                    let long = stem.chars().count() >= 4;
                    if named && long {
                        s.stems.insert(stem.clone());
                    }
                    if r.kind == Kind::Org && stem.chars().count() >= 5 {
                        s.org_stems.insert(stem.clone());
                    }
                    if person {
                        s.names.insert(low.clone());
                        if long {
                            s.name_stems.insert(stem.clone());
                        }
                    }
                    if person || r.kind == Kind::Org {
                        let cyrillic = low.chars().any(is_cyrillic);
                        let base = if cyrillic { to_latin(&stem, Lang::Ru) } else { low.clone() };
                        s.sounds[usize::from(!cyrillic)].insert(skeleton(&stem), base);
                    }
                    s.words.insert(low);
                }
            }
            let digits = plain(&r.original).chars().filter(char::is_ascii_digit).count();
            if digits >= 5 || matches!(r.kind, Kind::Email | Kind::Url) {
                s.values.insert(solid(&r.original).chars().collect());
                // It may also be a real mark: the same number without it is secret too.
                let own: String = r.original.chars().filter(|&c| plain_digit(c).is_none()).collect();
                s.values.insert(solid(&own).chars().collect());
            }
            if is_code(&r.original) {
                s.codes.insert(sounded(&r.original).into_iter().map(|(c, ..)| c).collect());
            }
            for (_, t) in tokens(&r.original) {
                let digits = t.chars().filter(char::is_ascii_digit).count();
                if digits >= 5 || digits > 0 && t.chars().filter(|c| c.is_alphabetic()).count() >= 4 {
                    s.values.insert(solid(&t).chars().collect());
                }
            }
            if named || r.kind == Kind::Org {
                for part in several_words(r) {
                    s.wholes.insert(solid(part).chars().collect());
                }
            }
            if r.kind == Kind::Org
                && let [one] = tokens(without_form(&r.original)).as_slice()
                && one.1.chars().count() >= 3
            {
                s.firms.insert(one.1.to_lowercase());
            }
            if let Some(domain) = domain(r) {
                s.values.insert(solid(&domain).chars().collect());
            }
        }
        let open = s.allowed.clone();
        for list in [&mut s.words, &mut s.names, &mut s.short] {
            list.retain(|w| !open.contains(w));
        }
        s.firms.retain(|w| !open.contains(w));
        // Whoever leaves a whole address visible is not asked about its street.
        s.wholes.retain(|v| {
            let own: String = v.iter().collect();
            !open.iter().any(|a| a.contains(&own))
        });
        s.values.retain(|v| v.len() >= 5 && !open.contains(&v.iter().collect::<String>()));
        s
    }

    /// Whether a word is secret. `weak`: also the signs that need a person's opinion.
    fn word(&self, token: &str, weak: bool) -> bool {
        let low = token.to_lowercase();
        if self.allowed.contains(&low) {
            return false;
        }
        let length = low.chars().count();
        let capital = token.chars().next().is_some_and(char::is_uppercase);
        // «Знакомство с затоном» gives nobody away, though the workshop is called «Озёрский затон».
        if !capital && detect::is_ordinary(token) {
            return false;
        }
        let grows = |stems: &BTreeSet<String>| {
            stems.iter().any(|s| low.starts_with(s.as_str()) && length <= s.chars().count() + 3)
        };
        if capital && (self.words.contains(&low) || grows(&self.stems)) {
            return true;
        }
        if !weak {
            return false;
        }
        if token.contains(|c: char| c.is_ascii_digit()) {
            let runs = token.split(|c: char| !c.is_alphabetic());
            return runs.filter(|r| r.chars().count() >= 5).any(|r| self.word(r, true));
        }
        if self.names.contains(&low)
            || grows(&self.name_stems)
            || capital && (self.short.contains(&low) || grows(&self.org_stems))
        {
            return true;
        }
        // The same name in the other alphabet.
        let cyrillic = low.chars().any(is_cyrillic);
        let sound = skeleton(&low);
        let size = sound.chars().count();
        let Some(known) = self.sounds[usize::from(cyrillic)].get(&sound).filter(|_| length >= 4) else { return false };
        let spelled = if cyrillic { to_latin(&low, Lang::Ru) } else { low };
        (capital || size >= 5) && size >= 3 && distance(known, &spelled) <= if size >= 5 { 5 } else { 3 }
    }

    /// Where the secrets are, in bytes. Values are compared whole: "10000" inside another number does not count.
    fn hits(&self, text: &str, weak: bool) -> Vec<Range<usize>> {
        let mut out = self.places(text);
        let mut named: Vec<Range<usize>> =
            tokens(text).into_iter().filter(|(_, t)| self.word(t, weak)).map(|(r, _)| r).collect();
        if !named.is_empty() {
            // «5 Липня 2026», "5 March": the month stays though Mr March is hidden.
            let dates: Vec<Range<usize>> = lang::dates(text).into_iter().map(|d| d.range).collect();
            named.retain(|r| !dates.iter().any(|d| overlaps(d, r)));
        }
        out.extend(named);
        if weak {
            let mut wholes = Self::find(&self.wholes, &squash(text), text);
            if !wholes.is_empty() {
                // «до 8 марта 2027 года» is a date, though a hidden firm is called «8 Марта».
                let dates: Vec<Range<usize>> = lang::dates(text).into_iter().map(|d| d.range).collect();
                let date = |r: &Range<usize>| dates.iter().any(|d| d.start <= r.start && r.end <= d.end);
                wholes.retain(|r| !date(r) || is_called(text, r));
            }
            out.extend(wholes);
            out.extend(self.firms_in(text));
        }
        out
    }

    /// «ООО РОМАШКА», «"Ромашка"»: the word that a hidden firm is called by, where it is written as a firm.
    fn firms_in(&self, text: &str) -> Vec<Range<usize>> {
        if self.firms.is_empty() {
            return vec![];
        }
        let own = tokens(text).into_iter().filter(|(_, t)| self.firms.contains(&t.to_lowercase()));
        own.map(|(r, _)| r).filter(|r| is_called(text, r)).collect()
    }

    fn places(&self, text: &str) -> Vec<Range<usize>> {
        let mut out = Self::find(&self.values, &squash(text), text);
        if !self.codes.is_empty() {
            let open = |r: &Range<usize>| {
                let own: String = squash(&text[r.clone()]).into_iter().map(|(c, ..)| c).collect();
                self.allowed.contains(&own)
            };
            out.extend(Self::find(&self.codes, &sounded(text), text).into_iter().filter(|r| !open(r)));
        }
        out
    }

    fn find(values: &BTreeSet<Vec<char>>, chars: &[Sign], text: &str) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let longest = values.iter().map(Vec::len).max().unwrap_or(0);
        let letters: Vec<char> = chars.iter().map(|(c, ..)| *c).collect();
        // From each start of a word to each end of one: a long paper has thousands of values.
        for (a, first) in chars.iter().enumerate().filter(|(_, first)| first.1) {
            for (b, last) in chars.iter().enumerate().skip(a).take(longest).filter(|(_, last)| last.2) {
                let place = first.3.start..last.3.end;
                // Pieces around a hidden place are not one value.
                if values.contains(&letters[a..=b]) && !text[place.clone()].contains("    ") {
                    out.push(place);
                }
            }
        }
        out
    }

    fn in_text(&self, text: &str) -> bool {
        !self.hits(text, false).is_empty()
    }

    /// Attributes hold many sizes like `w:w="10000"`, so short numbers are not searched for there.
    fn in_attribute(&self, value: &str) -> bool {
        tokens(value).iter().any(|(_, t)| self.words.contains(&t.to_lowercase()))
            || self.places(value).iter().any(|r| squash(&value[r.clone()]).len() >= 7)
    }
}

/// Whether the place is written as the title of a firm: in quotes or after a legal form.
fn is_called(text: &str, r: &Range<usize>) -> bool {
    const OPEN: [char; 5] = ['«', '"', '“', '„', '”'];
    let before = text[..r.start].trim_end();
    before.ends_with(OPEN) && text[r.end..].trim_start().starts_with(['»', '"', '”', '“'])
        || rules::ends_with_form(before.trim_end_matches(OPEN))
}

/// «Северный причал» of «ООО «Северный причал»».
fn without_form(firm: &str) -> &str {
    let bare = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).count();
    let rest = rules::after_form(firm).trim_matches(|c: char| !c.is_alphanumeric());
    if bare(rest) > 0 { rest } else { firm }
}

/// The value and its parts, as far as each holds several words and one of them is more than a word of any address:
/// «ул. Лесная, д. 5» gives «ул. Лесная» too, but not «д. 5». A part with one word and a number says nothing alone:
/// «стр. 2» is a page elsewhere, «1 Мая» is a date.
fn several_words(r: &Replacement) -> Vec<&str> {
    const UNITS: &str = " building floor room block office interno int scala piano palazzo квартира кватэра офис корпус \
        будинок будынак помещение этаж подъезд комната lit лит ";
    let whole = r.original.as_str();
    let mut out = vec![whole];
    match r.kind {
        Kind::Org => out.push(without_form(whole)),
        Kind::Address => {
            let word = |t: &str| t.chars().filter(|c| c.is_alphabetic()).count() >= 2 || keeps(&t.to_lowercase());
            for part in whole.split([',', ';', '\n', '\t']) {
                if tokens(part).iter().filter(|(_, t)| word(t)).count() >= 2 {
                    out.extend([part, part.trim_matches(|c: char| !c.is_alphabetic())]);
                }
            }
        }
        _ => {}
    }
    out.retain(|t| {
        let all = tokens(t);
        let name = |w: &str| {
            let low = w.to_lowercase();
            w.chars().filter(|c| c.is_alphabetic()).count() >= 3 && !keeps(&low) && !UNITS.contains(&format!(" {low} "))
        };
        all.len() >= 2 && all.iter().any(|(_, w)| name(w))
    });
    out
}

/// «Цой» → «Цоя», «Ким» → «Кима».
fn forms_of_three(word: &str) -> Vec<String> {
    let mut out = vec![word.to_string()];
    if let Some(stem) = word.strip_suffix('й') {
        out.extend(["я", "ю", "ем", "е"].map(|e| format!("{stem}{e}")));
    } else if word.chars().all(is_cyrillic) && !word.ends_with(['а', 'я', 'о', 'е', 'и', 'у', 'ь']) {
        out.extend(["а", "у", "ом", "ем", "е", "ым"].map(|e| format!("{word}{e}")));
    }
    out
}

/// The site a hidden address belongs to, unless it is a common mail service.
fn domain(r: &Replacement) -> Option<String> {
    let low = r.original.trim().to_lowercase();
    let host = match r.kind {
        Kind::Email => low.rsplit_once('@')?.1.to_string(),
        Kind::Url => {
            let rest = low.split_once("://").map_or(low.as_str(), |(_, x)| x);
            rest.split(['/', '?', '#', ':']).next()?.trim_start_matches("www.").to_string()
        }
        _ => return None,
    };
    (host.contains('.') && !MAIL.split_whitespace().any(|m| m == host)).then_some(host)
}

fn is_invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}')
}

/// A letter written as two characters: «и» and a separate breve.
fn composed(base: char, mark: char) -> Option<char> {
    Some(match (base, mark) {
        ('и', '\u{306}') => 'й',
        ('И', '\u{306}') => 'Й',
        ('у', '\u{306}') => 'ў',
        ('У', '\u{306}') => 'Ў',
        ('і', '\u{308}') => 'ї',
        ('І', '\u{308}') => 'Ї',
        _ => return None,
    })
}

/// Text as a person sees it: without invisible characters, with composed letters and without the dots of «ё».
/// Each character comes with its bytes in the source.
fn folded(text: &str) -> Vec<(char, Range<usize>)> {
    let mut out: Vec<(char, Range<usize>)> = Vec::new();
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        if is_invisible(c) {
            continue;
        }
        let c = plain_digit(c).map_or(c, |digit| {
            let raised = |c: char| plain_digit(c).is_some();
            let word = text[..i].trim_end_matches(raised).ends_with(char::is_alphabetic);
            let goes_on = text[end..].trim_start_matches(raised).starts_with(char::is_alphanumeric);
            // «Лапшина¹» is a name with a mark, everything else counts as a digit.
            if word && !goes_on { ' ' } else { digit }
        });
        if ('\u{300}'..='\u{36f}').contains(&c) {
            if let Some((base, at)) = out.last_mut() {
                *base = composed(*base, c).unwrap_or(*base);
                at.end = end;
            }
            continue;
        }
        let c = match c {
            'ё' => 'е',
            'Ё' => 'Е',
            '’' | 'ʼ' | '`' => '\'',
            c if c.is_ascii() || is_cyrillic(c) => c,
            c if c.is_uppercase() => {
                let small = c.to_lowercase().next().unwrap_or(c);
                let plain = plain_latin(small);
                if plain == small { c } else { plain.to_ascii_uppercase() }
            }
            c => plain_latin(c),
        };
        out.push((c, i..end));
    }
    out
}

const LOOK_ALIKE: [(char, char); 26] = [
    ('А', 'A'),
    ('В', 'B'),
    ('Е', 'E'),
    ('К', 'K'),
    ('М', 'M'),
    ('Н', 'H'),
    ('О', 'O'),
    ('Р', 'P'),
    ('С', 'C'),
    ('Т', 'T'),
    ('Х', 'X'),
    ('У', 'Y'),
    ('І', 'I'),
    ('Ј', 'J'),
    ('Ѕ', 'S'),
    ('а', 'a'),
    ('е', 'e'),
    ('о', 'o'),
    ('р', 'p'),
    ('с', 'c'),
    ('х', 'x'),
    ('у', 'y'),
    ('і', 'i'),
    ('к', 'k'),
    ('ј', 'j'),
    ('ѕ', 's'),
];

/// A letter or a digit, whether it starts a word, whether it ends one, and its bytes.
type Sign = (char, bool, bool, Range<usize>);

/// Letters and digits without separators.
fn squash(text: &str) -> Vec<Sign> {
    let chars = folded(text);
    let solid = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(|(c, _)| c.is_alphanumeric());
    let mut out = Vec::new();
    for (i, (c, at)) in chars.iter().enumerate().filter(|(_, (c, _))| c.is_alphanumeric()) {
        let mark = |(_, at): &(char, Range<usize>)| text[at.clone()].starts_with(|c| plain_digit(c).is_some());
        let (starts, ends) = (!solid(i.checked_sub(1)), !solid(Some(i + 1)) || chars.get(i + 1).is_some_and(mark));
        // Capitals look alike in more letters than small ones: «НВ» and "HB".
        for upper in c.to_uppercase() {
            let c = LOOK_ALIKE.iter().find(|(from, _)| *from == upper).map_or(upper, |(_, to)| *to);
            out.extend(c.to_lowercase().map(|c| (c, starts, ends, at.clone())));
        }
    }
    out
}

/// A number with letters that is long enough to be one of its kind.
fn is_code(text: &str) -> bool {
    text.chars().filter(char::is_ascii_digit).count() >= 4
        && text.chars().any(char::is_alphabetic)
        && !text.contains(['@', '\n'])
        && text.split(|c: char| !c.is_alphabetic()).all(|w| w.chars().count() <= 5)
}

/// Letters as they sound in Latin, one spelling for all the ways to write a sound: «ШУ», "SHU" and "SCHU".
fn sound(letters: &str) -> String {
    let mut out = String::new();
    for c in letters.to_lowercase().chars() {
        let known = match c {
            'а' => "a",
            'б' => "b",
            'в' | 'w' => "v",
            'г' | 'ґ' | 'х' | 'g' => "h",
            'д' => "d",
            'е' | 'э' | 'є' => "e",
            'ж' => "z",
            'з' => "z",
            'и' | 'і' | 'ї' | 'й' | 'ы' | 'y' | 'j' => "i",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' | 'ш' | 'щ' => "s",
            'т' => "t",
            'у' | 'ў' => "u",
            'ф' => "f",
            'ц' | 'ч' => "c",
            'ю' => "iu",
            'я' => "ia",
            'ъ' | 'ь' => "",
            c => {
                out.push(c);
                continue;
            }
        };
        out.push_str(known);
    }
    for (from, to) in [("shch", "s"), ("sch", "s"), ("sh", "s"), ("ch", "c"), ("kh", "h"), ("zh", "z"), ("ts", "c")] {
        out = out.replace(from, to);
    }
    out
}

/// The same as `squash`, but every run of letters is written as it sounds.
fn sounded(text: &str) -> Vec<Sign> {
    let chars = folded(text);
    let solid = |i: usize| chars.get(i).is_some_and(|(c, _)| c.is_alphanumeric());
    let letter = |i: usize| chars.get(i).is_some_and(|(c, _)| c.is_alphabetic());
    let mut out: Vec<Sign> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let mut end = i + 1;
        while letter(i) && letter(end) {
            end += 1;
        }
        let run: String = chars[i..end].iter().map(|(c, _)| *c).filter(|c| c.is_alphanumeric()).collect();
        let place = chars[i].1.start..chars[end - 1].1.end;
        let first = out.len();
        out.extend(sound(&run).chars().map(|c| (c, false, false, place.clone())));
        if out.len() > first {
            out[first].1 = i == 0 || !solid(i - 1);
            out[first..].last_mut().expect("not empty").2 = !solid(end);
        }
        i = end;
    }
    out
}

/// Looks for the originals in the finished file: in the text, the properties and any attributes.
fn leaks(pkg: &Package, replacements: &[Replacement], secrets: &Secrets) -> Result<Vec<usize>, DocxError> {
    let mut out: BTreeSet<usize> = replacements.iter().filter(|r| r.mock == r.original).map(|r| r.paragraph).collect();
    for (i, p) in View::new(&pkg.paragraphs()?).ps.iter().enumerate() {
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

/// Words of the text and their places. A word broken by a hyphen or with an apostrophe comes both in parts and whole.
fn tokens(text: &str) -> Vec<(Range<usize>, String)> {
    let chars = folded(text);
    let mut parts: Vec<Range<usize>> = Vec::new();
    for (i, (c, _)) in chars.iter().enumerate() {
        match parts.last_mut() {
            Some(p) if c.is_alphanumeric() && p.end == i => p.end = i + 1,
            _ if c.is_alphanumeric() => parts.push(i..i + 1),
            _ => {}
        }
    }
    let bytes = |r: &Range<usize>| chars[r.start].1.start..chars[r.end - 1].1.end;
    let word = |r: &Range<usize>| one_alphabet(&chars[r.clone()].iter().map(|(c, _)| *c).collect::<String>());
    let mut out: Vec<(Range<usize>, String)> = parts.iter().map(|r| (bytes(r), word(r))).collect();
    let letter = |i: usize| chars[i].0.is_alphabetic();
    for w in parts.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if !letter(a.end - 1) || !letter(b.start) {
            continue;
        }
        let between: String = chars[a.end..b.start].iter().map(|(c, _)| *c).collect();
        let whole = bytes(&(a.start..b.end));
        // A hidden place turned into a long row of spaces does not join its neighbours.
        if between.len() > 4 {
            continue;
        }
        if between == "'" {
            out.push((whole, word(a) + "'" + &word(b)));
        } else if between.starts_with(['-', '‐', '¬', '\n'])
            && between.trim_start_matches(['-', '‐', '¬']).trim().is_empty()
            && chars[b.start].0.is_lowercase()
        {
            out.push((whole, one_alphabet(&(word(a) + &word(b)))));
        }
    }
    out
}

/// A word that mixes alphabets («Мeльникова» with a Latin "e") is rewritten in the one most of its letters belong to.
fn one_alphabet(word: &str) -> String {
    let cyrillic = word.chars().filter(|c| is_cyrillic(*c)).count();
    let latin = word.chars().filter(char::is_ascii_alphabetic).count();
    if cyrillic == 0 || latin == 0 {
        return word.to_string();
    }
    let swap = |c: char| {
        let pair = LOOK_ALIKE.iter().find(|(a, b)| if cyrillic >= latin { *b == c } else { *a == c });
        pair.map_or(c, |(a, b)| if cyrillic >= latin { *a } else { *b })
    };
    word.chars().map(swap).collect()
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

    /// Every value of the lines is one finding; the mocks, line by line.
    fn mocks(cells: &[(&str, &[(Kind, &str)])], seed: u64) -> Hidden {
        let pkg = Package::plain(&cells.iter().map(|(t, _)| *t).collect::<Vec<_>>());
        let ps = pkg.paragraphs().unwrap();
        let place = |t: &str, v: &str| t.find(v).map(|at| at..at + v.len()).unwrap();
        let findings: Vec<_> =
            cells.iter().map(|(t, f)| f.iter().map(|(k, v)| Finding::new(place(t, v), *k)).collect()).collect();
        hide(&pkg, &ps, &findings, seed).unwrap()
    }

    /// The Russian half stays as it was, though the paper counts as an English one: no keys are needed.
    #[test]
    fn a_passport_in_both_halves_gets_one_treatment() {
        let ru = "ООО «Семь Лип» в лице директора Плескача Тимура Аркадьевича, паспорт КН 2618043, заключили договор:";
        let en = "Sem Lip LLC, represented by its director Timur Arkadievich Pleskach, passport KH 2618043, hereinafter \
                  the Supplier, have concluded this contract with the Buyer:";
        for seed in 0..10 {
            let h = mocks(
                &[
                    (ru, &[(Kind::Person, "Плескача Тимура Аркадьевича"), (Kind::DocNumber, "КН 2618043")]),
                    (en, &[(Kind::Person, "Timur Arkadievich Pleskach"), (Kind::DocNumber, "KH 2618043")]),
                ],
                seed,
            );
            let m: Vec<&str> = h.replacements.iter().map(|r| r.mock.as_str()).collect();
            assert!(h.unsure.is_empty() && !m.iter().any(|m| m.starts_with("X0")), "{m:?}");
            assert_eq!(m[1][m[1].len() - 7..], m[3][m[3].len() - 7..], "{m:?}");
        }
    }

    #[test]
    fn a_key_stands_for_all_spellings_of_a_number() {
        let pkg = Package::plain(&["паспорт КН 2618043", "passport KH2618043"]);
        let ps = pkg.paragraphs().unwrap();
        let at = |i: usize, v: &str| ps[i].text.find(v).map(|a| Finding::new(a..a + v.len(), Kind::DocNumber)).unwrap();
        let findings = vec![vec![at(0, "КН 2618043")], vec![at(1, "KH2618043")]];
        let keyed = [identity(Kind::DocNumber, "КН 2618043")].into();
        let h = hide_safely(&pkg, &ps, &findings, 1, &BTreeSet::new(), &keyed).unwrap();
        assert_eq!((h.replacements[0].mock.as_str(), h.replacements[1].mock.as_str()), ("X0001", "X0001"));
        assert!(not_back(&pkg, &ps, &h).unwrap().is_empty());
    }

    #[test]
    fn a_phone_dialled_in_two_ways_is_one_phone() {
        for (a, b, same) in [
            ("+375 44 718-20-93", "8 044 718 20 93", 9),
            ("+380 67 418 20 95", "067 418 20 95", 9),
            ("+44 1584 496 213", "01584 496213", 10),
            ("+7 915 308-14-72", "8 (915) 308 14 72", 10),
        ] {
            for seed in 0..5 {
                let h = mocks(&[(a, &[(Kind::Phone, a)]), (b, &[(Kind::Phone, b)])], seed);
                assert!(h.leaks.is_empty() && h.unsure.is_empty(), "{h:?}");
                let digits = |t: &str| t.chars().filter(char::is_ascii_digit).rev().take(same).collect::<String>();
                let (x, y) = (&h.replacements[0].mock, &h.replacements[1].mock);
                assert_eq!(digits(x), digits(y), "{x} / {y}");
                assert_ne!(digits(x), digits(a));
            }
        }
    }

    #[test]
    fn the_same_town_and_house_in_both_halves() {
        let be = "Арэндадавец перадае гараж плошчай 21,5 кв. м па адрасе: 231300, г. Ліда, вул. Качана, д. 18.";
        let ru = "Арендодатель передаёт гараж площадью 21,5 кв. м по адресу: 231300, г. Лида, ул. Качана, д. 18.";
        for seed in 0..20 {
            let h = mocks(
                &[
                    (be, &[(Kind::Address, "231300, г. Ліда"), (Kind::Address, "вул. Качана, д. 18")]),
                    (ru, &[(Kind::Address, "231300, г. Лида"), (Kind::Address, "ул. Качана, д. 18")]),
                ],
                seed,
            );
            let m: Vec<&str> = h.replacements.iter().map(|r| r.mock.as_str()).collect();
            assert!(!m[0].contains('и') && !m[2].contains(['і', 'ў']), "{m:?}");
            let house = |t: &str| t.rsplit(' ').next().map(str::to_string);
            assert_eq!(house(m[1]), house(m[3]), "{m:?}");
            assert!(!m[3].contains(['і', 'ў']), "{m:?}");
        }
    }

    /// A bilingual contract: the same number twice, and the mocks fit each other.
    #[test]
    fn mocks_of_one_number_fit_in_both_halves() {
        let pairs = [
            ("ТУ 5130-417-ШУ", "TU 5130-417-SHU", Kind::DocNumber),
            ("190834527", "190834527", Kind::DocNumber),
            ("МР 3904715", "MP3904715", Kind::DocNumber),
            ("BY12 ALFA 3014 3719 2800", "BY12ALFA301437192800", Kind::Account),
            ("26 361,00", "26,361.00", Kind::Amount),
            ("ТУ 5130-417-ШУ", "5130-417-SHU", Kind::DocNumber),
            ("220030, г. Минск, ул. Заречная, д. 87", "87 Zarechnaya Street, Minsk 220030", Kind::Address),
        ];
        let digits = |t: &str| t.chars().filter(char::is_ascii_digit).collect::<String>();
        let looks = |t: &str| squash(t).into_iter().map(|(c, ..)| c).collect::<String>();
        for (ru, en, kind) in pairs {
            for lines in [[ru, en], [en, ru]] {
                let pkg = Package::plain(&lines.map(|l| format!("Номер {l} тут")).each_ref().map(String::as_str));
                let ps = pkg.paragraphs().unwrap();
                let at = "Номер ".len();
                let findings: Vec<_> = lines.iter().map(|l| vec![Finding::new(at..at + l.len(), kind)]).collect();
                for seed in 0..6 {
                    let h = hide(&pkg, &ps, &findings, seed).unwrap();
                    assert!(h.leaks.is_empty() && h.unsure.is_empty(), "{lines:?}: {h:?}");
                    let (a, b) = (&h.replacements[0].mock, &h.replacements[1].mock);
                    if kind == Kind::Address {
                        let code =
                            |t: &str| t.split(|c: char| !c.is_ascii_digit()).find(|g| g.len() == 6).map(str::to_string);
                        assert!(code(a).is_some() && code(a) == code(b), "{a} / {b}");
                        let sorted = |t: &str| {
                            let mut all: Vec<char> = digits(t).chars().collect();
                            all.sort_unstable();
                            all
                        };
                        assert_eq!(sorted(a), sorted(b), "{a} / {b}");
                    } else {
                        assert_eq!(digits(a), digits(b), "{a} / {b}");
                        let (a, b) = (looks(a), looks(b));
                        assert!(
                            a.ends_with(&b)
                                || b.ends_with(&a)
                                || sound(&a) == sound(&b)
                                || a.replace("ty", "tu") == b.replace("ty", "tu")
                                || a.replace("ty", "").replace("tu", "") == b.replace("ty", "").replace("tu", ""),
                            "{a} / {b}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_part_of_a_number_takes_its_digits_from_the_whole() {
        let pkg = Package::plain(&["Номер 0417 тут", "Номер ББ № 0417-бис тут"]);
        let ps = pkg.paragraphs().unwrap();
        let at = "Номер ".len();
        let findings = ["0417", "ББ № 0417-бис"].map(|l| vec![Finding::new(at..at + l.len(), Kind::DocNumber)]);
        let h = hide(&pkg, &ps, &findings, 2).unwrap();
        assert!(h.replacements[1].mock.contains(&h.replacements[0].mock), "{:?}", h.replacements);
        assert!(h.unsure.is_empty() && h.leaks.is_empty());
    }

    #[test]
    fn every_hidden_place_has_a_mock_and_a_position() {
        let lines = ["Сума 0,00 грн і X", "Ім’я: Оля\tтел. 7", "Разом 7, 7 та 0,00"];
        let ps = Package::plain(&lines).paragraphs().unwrap();
        let pkg = Package::plain(&lines);
        let words = [(0, "0,00"), (0, "X"), (1, "Оля"), (1, "тел. 7"), (2, "7"), (2, "0,00")];
        let mut findings = vec![vec![]; ps.len()];
        for (i, w) in words {
            let at = ps[i].text.find(w).unwrap();
            let kind = if w.starts_with(|c: char| c.is_ascii_digit()) { Kind::Number } else { Kind::Other };
            findings[i].push(Finding::new(at..at + w.len(), kind));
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

    #[test]
    fn raised_digits_are_digits() {
        // One digit of a passport and of a date was taken for a footnote mark.
        for (text, whole) in [("Паспорт МР 284756¹ выдан", "2847561"), ("родился 14.07.198⁵ в г. Минске", "14.07.1985")]
        {
            let pkg = Package::plain(&[text]);
            let ps = pkg.paragraphs().unwrap();
            let findings = vec![rules::find(text)];
            let h = hide(&pkg, &ps, &findings, 3).unwrap();
            let out = Package::read(&h.file).unwrap().paragraphs().unwrap();
            assert!(!out[0].text.contains(['¹', '⁵']), "{}", out[0].text);
            assert_ne!(rules::find(whole).len(), 0);
            // The number itself is noticed in any spelling, with the mark and without it.
            let s = Secrets::new(&hidden(&ps, &findings), &BTreeSet::new());
            assert!(s.in_text(whole) && s.in_text(&text.replace(['¹', '⁵'], "")), "{text}");
        }
        let s = secrets(&[(Kind::Amount, "10 000"), (Kind::Person, "Лапшина")]);
        assert!(s.in_text("10 000² рублей") && s.in_text("Лапшина¹, директор") && !s.in_text("рублей¹"));
    }

    type Marked = (String, Vec<Paragraph>, Package, Vec<Vec<Finding>>);

    fn corpora() -> Vec<Marked> {
        let mut out = Vec::new();
        for raw in [
            include_str!("../../../tests/fixtures/synthetic/corpus.json"),
            include_str!("../../../tests/fixtures/synthetic/control.json"),
        ] {
            let docs: BTreeMap<String, String> = serde_json::from_str(raw).unwrap();
            for (code, doc) in docs {
                let (mut lines, mut findings) = (vec![], vec![]);
                for line in doc.lines().filter(|l| !l.trim().is_empty()) {
                    let (mut text, mut found) = (String::new(), vec![]);
                    for (i, part) in line.split("[[").enumerate() {
                        let Some((mark, rest)) = part.split_once("]]").filter(|_| i > 0) else {
                            text.push_str(part);
                            continue;
                        };
                        let (kind, value) = mark.split_once('|').unwrap();
                        let kind = match kind {
                            "PERSON" => Kind::Person,
                            "ORG" => Kind::Org,
                            "ADDRESS" => Kind::Address,
                            "CITY" => Kind::City,
                            "DATE" => Kind::Date,
                            "BIRTH" => Kind::Birth,
                            "AMOUNT" => Kind::Amount,
                            "ACCOUNT" => Kind::Account,
                            "DOCNUM" => Kind::DocNumber,
                            "PHONE" => Kind::Phone,
                            "EMAIL" => Kind::Email,
                            "POSITION" => Kind::Position,
                            _ => Kind::Number,
                        };
                        found.push(Finding::new(text.len()..text.len() + value.len(), kind));
                        text.push_str(value);
                        text.push_str(rest);
                    }
                    lines.push(text);
                    findings.push(found);
                }
                let pkg = Package::plain(&lines.iter().map(String::as_str).collect::<Vec<_>>());
                out.push((code, pkg.paragraphs().unwrap(), pkg, findings));
            }
        }
        out
    }

    /// With everything marked in the corpora hidden, the last check asks about nothing.
    #[test]
    fn there_are_no_false_questions_about_the_corpora() {
        let mut asked = Vec::new();
        for (code, ps, _, findings) in corpora() {
            for (i, r) in exposed(&ps, &findings, &BTreeSet::new()) {
                asked.push(format!("{code}: {}", &ps[i].text[r]));
            }
        }
        assert!(asked.is_empty(), "{asked:?}");
    }

    /// Whatever stops the file is also asked about, so "Hide all" always leads to a file.
    #[test]
    fn a_refusal_always_comes_with_a_question() {
        let mut questions = 0;
        for (code, ps, pkg, mut findings) in corpora() {
            // The model missed every third place.
            let mut n = 0;
            for list in &mut findings {
                list.retain(|_| {
                    n += 1;
                    n % 3 != 0
                });
            }
            let mut done = false;
            for round in 0..4 {
                let h = hide(&pkg, &ps, &findings, 7 + round).unwrap();
                let asked = exposed(&ps, &findings, &BTreeSet::new());
                assert!(h.leaks.is_empty() == asked.is_empty(), "{code}: {:?} {asked:?}", h.leaks);
                questions += asked.len();
                if asked.is_empty() {
                    done = true;
                    break;
                }
                for (i, r) in asked {
                    findings[i].push(Finding::new(r, Kind::Other));
                    findings[i].sort_by_key(|f| f.range.start);
                }
            }
            assert!(done, "{code}: questions without end");
        }
        assert!(questions > 0);
    }
}
