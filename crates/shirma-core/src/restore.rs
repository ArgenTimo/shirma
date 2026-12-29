//! Second half of the way: a translation with mocks → a translation with real data in the original's formatting.
//!
//! The translator changes mocks: writes names in Latin letters, inflects them, swaps day and month. So
//! we search for the meaning, not the string, and show a person everything that was not found.

use crate::detect::words;
use crate::docx::{DocxError, Package, Paragraph, ParagraphEdit};
use crate::hide::{Replacement, masked_text};
use crate::lang::{Date, Lang, dates, distance, is_cyrillic, like_case, skeleton, to_cyrillic, to_latin, year_word};
use crate::mock::{Class, is_wordy, join, keeps, known_name, name_words, split, translations};
use crate::rules::{Kind, written_dates};
use crate::xml::splice;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::LazyLock;

/// A row of the "How to write it in the translation" table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spelling {
    pub kind: Kind,
    pub original: String,
    pub text: String,
    /// A person must look at this: the program is not sure.
    pub check: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// The text was put into the original's formatting.
    Frame,
    /// The translation has a different structure: the data was put back into the file received.
    AsSent,
}

#[derive(Debug)]
pub struct Restored {
    pub file: Vec<u8>,
    pub mode: Mode,
    /// What was not found in the translation: replacement numbers.
    pub missing: Vec<usize>,
    /// Paragraphs of the finished file that still have words resembling mocks.
    pub leftovers: Vec<String>,
}

/// Translates short pieces: job titles, numbers in words. Without it the question is left to a person.
pub trait Phrases {
    fn translate(&mut self, text: &str, from: Lang, to: Lang) -> Option<String>;
}

pub struct NoPhrases;
impl Phrases for NoPhrases {
    fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
        None
    }
}

// ------------------------------------------------------------ spelling

/// Suggests how to write each piece of data in the target language.
pub fn spellings(replacements: &[Replacement], from: Lang, to: Lang, phrases: &mut dyn Phrases) -> Vec<Spelling> {
    let women = genders(replacements);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for r in replacements {
        if !needs_spelling(r) || !seen.insert((r.kind, r.original.clone())) {
            continue;
        }
        let (text, check) = match r.kind {
            _ if from == to => (r.original.clone(), false),
            Kind::Position | Kind::Date | Kind::Amount | Kind::Number => {
                match phrases.translate(&r.original, from, to) {
                    Some(t) => (t, true),
                    None => (r.original.clone(), true),
                }
            }
            Kind::Address | Kind::City => (place(&r.original, from, to, &women), true),
            _ => (respell(&r.original, from, to, &women), true),
        };
        out.push(Spelling { kind: r.kind, original: r.original.clone(), text, check });
    }
    out
}

fn needs_spelling(r: &Replacement) -> bool {
    let digits = r.original.chars().any(|c| c.is_ascii_digit());
    is_wordy(r.kind)
        || r.kind == Kind::Address
        || matches!(r.kind, Kind::Date | Kind::Amount | Kind::Number) && !digits
        || r.kind == Kind::Date && !written_dates(&r.original).is_empty()
}

/// Editing one row changes the same words in the others: correct a surname once and it is corrected everywhere.
pub fn correct(list: &mut [Spelling], index: usize, text: &str) {
    let old = std::mem::replace(&mut list[index].text, text.to_string());
    list[index].check = false;
    let (a, b) = (name_words(&old), name_words(text));
    if a.len() != b.len() || !is_wordy(list[index].kind) || list[index].kind == Kind::Position {
        return;
    }
    let changed: Vec<(String, String)> =
        a.iter().zip(&b).filter(|(a, b)| a != b).map(|(a, b)| (a.to_string(), b.to_string())).collect();
    for (i, s) in list.iter_mut().enumerate() {
        if i == index || !is_wordy(s.kind) && s.kind != Kind::Address {
            continue;
        }
        let edits = words(&s.text)
            .into_iter()
            .filter_map(|r| changed.iter().find(|(a, _)| *a == s.text[r.clone()]).map(|(_, b)| (r, b.clone())))
            .collect();
        s.text = splice(&s.text, edits);
    }
}

/// Stems of surnames borne by women. Needed to get the nominative case.
fn genders(replacements: &[Replacement]) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    for r in replacements.iter().filter(|r| r.kind == Kind::Person) {
        let list = name_words(&r.original);
        let mut female = None;
        for (i, w) in list.iter().enumerate() {
            match split(w, i > 0 || known_name(w).is_some()).0 {
                Class::PatronymicF => female = Some(true),
                Class::PatronymicM => female = Some(false),
                _ => {}
            }
        }
        if female.is_none() {
            female = list.iter().find_map(|w| known_name(w)).map(|(male, _)| !male);
        }
        for w in &list {
            let (class, stem, ending) = split(w, false);
            let by_ending = match (class, ending.as_str()) {
                (Class::Ov | Class::In | Class::Adjective, "ой" | "ою" | "ая" | "ую" | "ай" | "аю" | "ої") => {
                    Some(true)
                }
                (Class::Ov | Class::In, "" | "ым" | "им" | "ом" | "ім") => Some(false),
                (Class::Adjective, "ий" | "ого" | "ому" | "им" | "ага" | "аму" | "і" | "ым") => {
                    Some(false)
                }
                _ => None,
            };
            if let Some(f) = female.or(by_ending) {
                out.entry(stem).or_insert(f);
            }
        }
    }
    out
}

/// The nominative case of a word.
fn nominative(word: &str, given: bool, lang: Lang, women: &BTreeMap<String, bool>) -> String {
    if given && let Some((_, name)) = known_name(word) {
        // The dictionary has no «ё»; if the word is already in the nominative, keep it as written.
        let same = name.replace('ё', "е") == word.to_lowercase().replace('ё', "е");
        return if same { word.to_string() } else { like_case(word, name) };
    }
    let (class, stem, ending) = split(word, given);
    let female = women.get(&stem).or_else(|| women.get(&split(word, false).1)).copied();
    let end = match (class, female) {
        (Class::PatronymicM, _) => "",
        (Class::PatronymicF, _) => "а",
        (Class::Ov | Class::In, Some(true)) => "а",
        (Class::Ov | Class::In, Some(false)) => "",
        (Class::Adjective, Some(true)) => {
            if lang == Lang::Uk {
                "а"
            } else {
                "ая"
            }
        }
        (Class::Adjective, Some(false)) => {
            if lang == Lang::Be {
                "і"
            } else {
                "ий"
            }
        }
        // With no first name nearby the gender is unknown: «Советским РОВД» is masculine or neuter.
        (Class::Adjective, None) if ["им", "ым", "ого", "ому", "ім", "ага", "аму"].contains(&ending.as_str()) => {
            if lang == Lang::Be {
                "і"
            } else {
                "ий"
            }
        }
        (Class::Ko, _) => "о",
        (Class::A, _) if ending == "я" => "я",
        (Class::A, _) => "а",
        // A woman's surname ending in a consonant is not declined; a man's loses its ending in oblique cases.
        (Class::Hard, _) => "",
        (Class::Soft, _) => "ь",
        _ => &ending,
    };
    let stem = if end.is_empty() || female == Some(false) {
        stem
    } else {
        stem.replace("аў", "ав").replace("оў", "ов").replace("еў", "ев")
    };
    like_case(word, &format!("{stem}{end}"))
}

/// Writes a name in the letters of another language.
fn respell(text: &str, from: Lang, to: Lang, women: &BTreeMap<String, bool>) -> String {
    let mut edits = Vec::new();
    let several = name_words(text).len() > 1;
    let mut index = 0;
    for r in words(text) {
        let w = &text[r.clone()];
        let upper = w.chars().next().is_some_and(char::is_uppercase);
        let new = if w.chars().count() == 1 {
            letters(w, from, to)
        } else if let Some(known) = city(w, from, to).filter(|_| text != w && text[..r.start].ends_with(". ")) {
            known.to_string()
        } else if upper && w.chars().any(is_cyrillic) {
            let given = several && index > 0 || known_name(w).is_some();
            index += 1;
            // A name in quotes is not declined: «Сож-Банк» is written as is.
            let inside_quotes = text[..r.start].contains(['«', '“', '„', '"']);
            let base = if keeps(w) || inside_quotes || w.chars().all(char::is_uppercase) && w.chars().count() <= 4 {
                w.to_string()
            } else {
                nominative(w, given, from, women)
            };
            letters(&base, from, to)
        } else {
            letters(w, from, to)
        };
        edits.push((r, new));
    }
    splice(text, edits)
}

/// A known city in the target language: «Гомеля» → "Homel".
fn city(word: &str, from: Lang, to: Lang) -> Option<&'static str> {
    const CITIES: [[&str; 5]; 14] = [
        ["Мінск", "Минск", "Мінськ", "Minsk", "Minsk"],
        ["Гомель", "Гомель", "Гомель", "Gomel", "Homel"],
        ["Брэст", "Брест", "Брест", "Brest", "Brest"],
        ["Гродна", "Гродно", "Гродно", "Grodno", "Grodno"],
        ["Віцебск", "Витебск", "Вітебськ", "Vitebsk", "Vitebsk"],
        ["Магілёў", "Могилёв", "Могильов", "Mogilev", "Mogilev"],
        ["Масква", "Москва", "Москва", "Moscow", "Mosca"],
        ["Кіеў", "Киев", "Київ", "Kyiv", "Kiev"],
        ["Львоў", "Львов", "Львів", "Lviv", "Leopoli"],
        ["Рым", "Рим", "Рим", "Rome", "Roma"],
        ["Мілан", "Милан", "Мілан", "Milan", "Milano"],
        ["Венецыя", "Венеция", "Венеція", "Venice", "Venezia"],
        ["Лондан", "Лондон", "Лондон", "London", "Londra"],
        ["Варшава", "Варшава", "Варшава", "Warsaw", "Varsavia"],
    ];
    let stem = |w: &str| split(w, false).1.trim_end_matches('ь').to_string();
    let same = |known: &str| word == known || from.is_slavic() && stem(word) == stem(known);
    CITIES.iter().find(|row| same(row[from.column()])).map(|row| row[to.column()])
}

fn place(text: &str, from: Lang, to: Lang, women: &BTreeMap<String, bool>) -> String {
    if let Some(known) = city(text.trim(), from, to) {
        return known.to_string();
    }
    if text.chars().any(|c| c.is_ascii_digit()) || words(text).len() > 1 {
        // The street is in the genitive: «ул. Барыкина» → "ul. Barykina", not "Barykin".
        return words(text).into_iter().rev().fold(text.to_string(), |mut s, r| {
            let word = &text[r.clone()];
            let new = city(word, from, to).map_or_else(|| letters(word, from, to), str::to_string);
            s.replace_range(r, &new);
            s
        });
    }
    respell(text, from, to, women)
}

fn letters(word: &str, from: Lang, to: Lang) -> String {
    let cyrillic = word.chars().any(is_cyrillic);
    match (cyrillic, to.is_slavic()) {
        (true, false) => to_latin(word, from),
        (false, true) if word.chars().count() > 1 => to_cyrillic(word, to),
        (true, true) if from != to => between_slavic(word, from, to),
        _ => word.to_string(),
    }
}

fn between_slavic(word: &str, from: Lang, to: Lang) -> String {
    let map: &[(char, &str)] = match (from, to) {
        (Lang::Ru, Lang::Be) => &[('и', "і"), ('щ', "шч"), ('ъ', "'")],
        (Lang::Uk, Lang::Be) => &[('и', "ы"), ('щ', "шч"), ('ї', "і"), ('є', "е"), ('ґ', "г")],
        (Lang::Ru, Lang::Uk) => &[('ы', "и"), ('и', "і"), ('э', "е"), ('ё', "ьо"), ('ъ', "'")],
        (Lang::Be, Lang::Uk) => &[('ы', "и"), ('э', "е"), ('ў', "в"), ('ё', "ьо")],
        (Lang::Be, Lang::Ru) => &[('і', "и"), ('ў', "в"), ('\'', "ъ"), ('’', "ъ")],
        (Lang::Uk, Lang::Ru) => &[('и', "ы"), ('і', "и"), ('ї', "и"), ('є', "е"), ('ґ', "г"), ('\'', "ъ"), ('’', "ъ")],
        _ => &[],
    };
    let new: String = word
        .to_lowercase()
        .chars()
        .map(|c| map.iter().find(|(f, _)| *f == c).map_or_else(|| c.to_string(), |(_, t)| (*t).to_string()))
        .collect();
    like_case(word, &new)
}

// ------------------------------------------------------------ finding mocks

type Edits = Vec<(Range<usize>, String)>;

struct Search<'a> {
    text: &'a str,
    words: Vec<Range<usize>>,
    edits: Edits,
    from: Lang,
    to: Lang,
}

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d(?:[\d .,'’\u{a0}\u{202f}]*\d)?").expect("valid rule"));
static INITIALS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\p{Lu}[\p{Ll}]?\.[\s\u{a0}]*){1,3}").expect("valid rule"));

impl<'a> Search<'a> {
    fn new(text: &'a str, from: Lang, to: Lang) -> Self {
        Self { text, words: split_articles(text), edits: Vec::new(), from, to }
    }

    fn free(&self, r: &Range<usize>) -> bool {
        !self.edits.iter().any(|(e, _)| e.start < r.end && r.start < e.end)
    }

    fn put(&mut self, r: Range<usize>, text: String) -> bool {
        let ok = self.free(&r);
        if ok {
            self.edits.push((r, text));
        }
        ok
    }

    fn apply(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        match r.kind {
            Kind::Date => self.date(r, spelling) || self.phrase(r, spelling) || self.code(r),
            Kind::Amount | Kind::Number if r.mock.chars().any(|c| c.is_ascii_digit()) => self.number(r) || self.code(r),
            Kind::Amount | Kind::Number | Kind::Position => self.phrase(r, spelling),
            Kind::Account | Kind::DocNumber | Kind::Phone | Kind::Email | Kind::Url => self.code(r),
            Kind::Org => self.phrase(r, spelling) || self.names(r, spelling),
            Kind::Address => {
                let code = !r.mock.chars().any(char::is_lowercase);
                let found = code || self.names(r, spelling);
                self.house_numbers(r) && found
            }
            Kind::Person | Kind::City | Kind::Other => self.names(r, spelling),
        }
    }

    fn date(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        let (mock, original) = (dates(&r.mock), dates(&r.original));
        let Some(mock) = mock.first() else { return false };
        let same = |d: &Date| {
            d.month == mock.date.month
                && d.day == mock.date.day
                && (d.year == mock.date.year || d.year.is_none() || mock.date.year.is_none())
        };
        let Some(found) = dates(self.text).into_iter().find(|d| same(&d.date) && self.free(&d.range)) else {
            return false;
        };
        // The original has the date in words: insert it whole, as the person wrote it in the table.
        let written = !written_dates(&r.original).is_empty();
        let Some(original) = original.first().filter(|_| !written) else {
            let new = spelling.unwrap_or(&r.original).to_string();
            let mut range = found.range;
            // «… 2023 року» → «… п'ятого року»: the word «року» is already in both.
            if let Some(word) = year_word(&new).filter(|w| self.text[range.end..].starts_with(*w)) {
                range.end += word.len();
            }
            return self.put(range, new);
        };
        for (range, text) in found.edits(self.text, original.date, self.to) {
            self.edits.push((range, text));
        }
        true
    }

    /// A number is recognised by its digits, but the separators stay as the translator chose them.
    fn number(&mut self, r: &Replacement) -> bool {
        let key = digits(&r.mock);
        let found: Vec<Range<usize>> = NUMBER
            .find_iter(self.text)
            .map(|m| m.range())
            .filter(|m| self.free(m) && digits(&self.text[m.clone()]) == key)
            .collect();
        // Joined to letters, it is a code, not a number.
        let Some(at) = found.into_iter().find(|m| {
            let next = self.text[m.end..].chars().next();
            let prev = self.text[..m.start].chars().next_back();
            !next.is_some_and(char::is_alphanumeric) && !prev.is_some_and(char::is_alphanumeric)
        }) else {
            return false;
        };
        let new = like_number(&self.text[at.clone()], &r.mock, &r.original);
        self.put(at, new)
    }

    /// Numbers and codes: compare letters and digits; spaces and hyphens do not matter.
    fn code(&mut self, r: &Replacement) -> bool {
        let key = plain(&r.mock);
        if key.is_empty() {
            return false;
        }
        let chars: Vec<(usize, char)> = self.text.char_indices().collect();
        for (n, &(start, c)) in chars.iter().enumerate() {
            let prev = n.checked_sub(1).map(|p| chars[p].1);
            if !(c.is_alphanumeric() || c == '+') || prev.is_some_and(char::is_alphanumeric) {
                continue;
            }
            let mut got = String::new();
            for &(i, c) in &chars[n..] {
                if c.is_alphanumeric() {
                    got.push_str(&plain(&c.to_string()));
                    if !key.starts_with(&got) {
                        break;
                    }
                    if got == key {
                        let end = i + c.len_utf8();
                        let stop = self.text[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
                        if stop && self.free(&(start..end)) {
                            let latin = !self.to.is_slavic() && matches!(r.kind, Kind::DocNumber | Kind::Number);
                            let new = if latin { to_latin(&r.original, self.from) } else { r.original.clone() };
                            let new =
                                if c_is_plus(self.text, start) { new } else { new.trim_start_matches('+').to_string() };
                            return self.put(start..end, new);
                        }
                        break;
                    }
                } else if !matches!(c, ' ' | '\u{a0}' | '-' | '–' | '.' | '/' | '(' | ')' | '+' | '@' | ':' | '_' | '№')
                {
                    break;
                }
            }
        }
        false
    }

    /// Titles and positions from the mock dictionary: look for any of the known translations as a whole.
    fn phrase(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        let mut known: Vec<String> = translations(&r.mock).into_iter().map(str::to_string).collect();
        let quoted = inner_name(&r.mock);
        known.extend([quoted.to_string(), to_latin(quoted, self.from)]);
        known.sort_by_key(|k| std::cmp::Reverse(k.len()));
        for k in known.into_iter().filter(|k| !k.is_empty()) {
            let Some(at) = self.find_phrase(&k) else { continue };
            let new = spelling.unwrap_or(&r.original);
            // The quotes and legal form stayed in the translation; only the name itself changes.
            let new = if r.kind == Kind::Org { inner_name(new) } else { new };
            let sample = &self.text[at.clone()];
            let new = if r.kind == Kind::Position { like_case(sample, new) } else { new.to_string() };
            return self.put(at, new);
        }
        false
    }

    fn find_phrase(&self, phrase: &str) -> Option<Range<usize>> {
        let want: Vec<String> =
            split_articles(phrase).into_iter().map(|w| phrase[w].to_lowercase()).filter(|w| w != "and").collect();
        let have: Vec<(Range<usize>, String)> = self
            .words
            .iter()
            .map(|w| (w.clone(), self.text[w.clone()].to_lowercase()))
            .filter(|(_, w)| w != "and")
            .collect();
        if want.is_empty() {
            return None;
        }
        have.windows(want.len()).find_map(|win| {
            let same = win.iter().zip(&want).all(|((_, h), w)| {
                // The phrase may have any case ending.
                let common = h.chars().zip(w.chars()).take_while(|(a, b)| a == b).count();
                let (lh, lw) = (h.chars().count(), w.chars().count());
                let sounds = |s: &str| skeleton(s).chars().count() >= 2;
                h == w
                    || lw >= 3 && sounds(w) && skeleton(h) == skeleton(w)
                    || lw >= 5 && common + 3 >= lw.max(lh) && common >= 4
            });
            let r = win[0].0.start..win[win.len() - 1].0.end;
            (same && self.free(&r)).then_some(r)
        })
    }

    /// Names: look for each word of the mock separately; word order in the translation may differ.
    fn names(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        let every = |s: &str| -> Vec<Range<usize>> {
            let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
            words(s)
                .into_iter()
                // Letters right next to digits ("BS1") are part of a code; house_numbers changes them.
                .filter(|w| !digit(s[..w.start].chars().next_back()) && !digit(s[w.end..].chars().next()))
                .collect()
        };
        let name = |s: &str, w: &Range<usize>| {
            let w = &s[w.clone()];
            w.chars().count() > 1 && !keeps(w) && w.chars().next().is_some_and(char::is_uppercase)
        };
        let pick = |s: &str| -> Vec<String> {
            every(s).into_iter().filter(|w| name(s, w)).map(|w| s[w].to_string()).collect()
        };
        let (mocks, originals) = (pick(&r.mock), pick(&r.original));
        // Match spellings by word position: «РОВД» in the original is a service word, but "ROVD" looks like a name.
        let target: Vec<String> = match spelling {
            Some(s) => {
                let (ours, theirs) = (every(&r.original), every(s));
                if ours.len() == theirs.len() {
                    let named = ours.iter().zip(theirs).filter(|(o, _)| name(&r.original, o));
                    named.map(|(_, t)| s[t].to_string()).collect()
                } else {
                    pick(s)
                }
            }
            None => originals.clone(),
        };
        if spelling.is_some() && target.len() != originals.len() {
            return self.whole(r, spelling);
        }
        if mocks.len() != originals.len() {
            return self.whole(r, spelling);
        }
        let mut all = !mocks.is_empty();
        let mut near: Option<Range<usize>> = None;
        for (i, mock) in mocks.iter().enumerate() {
            let given = i > 0 || known_name(mock).is_some();
            // Prefer a place next to words of the same name that were already found.
            let mut options: Vec<Range<usize>> = self
                .words
                .iter()
                .filter(|w| self.free(w) && same_word(mock, &self.text[(*w).clone()], given))
                .cloned()
                .collect();
            if let Some(n) = &near {
                options.sort_by_key(|o| o.start.abs_diff(n.start));
            }
            let Some(at) = options.into_iter().next() else {
                all = false;
                continue;
            };
            let found = &self.text[at.clone()];
            let new = if self.to.is_slavic() && self.from.is_slavic() {
                inflect(&originals[i], mock, found, given, self.from, self.to, target.get(i).map(String::as_str))
            } else {
                target.get(i).cloned().unwrap_or_else(|| originals[i].clone())
            };
            let new = if found.chars().count() > 1 && found.chars().all(char::is_uppercase) {
                new.to_uppercase()
            } else {
                new
            };
            near = Some(at.clone());
            self.put(at, new);
        }
        self.initials(r, spelling, near) && all
    }

    fn initials(&mut self, r: &Replacement, spelling: Option<&str>, near: Option<Range<usize>>) -> bool {
        let Some(mock) = INITIALS.find(&r.mock) else { return true };
        let source = spelling.unwrap_or(&r.original);
        let (Some(new), Some(near)) = (INITIALS.find(source), near) else { return false };
        let count = |s: &str| s.matches('.').count();
        let mut options: Vec<Range<usize>> = INITIALS
            .find_iter(self.text)
            .filter(|m| count(m.as_str()) == count(mock.as_str()))
            .map(|m| m.start()..m.start() + m.as_str().trim_end().len())
            .filter(|m| self.free(m))
            .collect();
        options.sort_by_key(|o| o.start.abs_diff(near.start).min(o.end.abs_diff(near.start)));
        match options.into_iter().next() {
            Some(at) if at.start.abs_diff(near.end).min(at.end.abs_diff(near.start)) <= 4 => {
                self.put(at, new.as_str().trim_end().to_string())
            }
            _ => false,
        }
    }

    fn whole(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        match self.text.find(&r.mock) {
            Some(i) => self.put(i..i + r.mock.len(), spelling.unwrap_or(&r.original).to_string()),
            None => false,
        }
    }

    fn house_numbers(&mut self, r: &Replacement) -> bool {
        let numbers = |s: &str| -> Vec<String> {
            s.split(|c: char| !c.is_alphanumeric())
                .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
                .map(str::to_string)
                .collect()
        };
        let (mocks, originals) = (numbers(&r.mock), numbers(&r.original));
        let mut all = mocks.len() == originals.len();
        for (m, o) in mocks.iter().zip(&originals) {
            let key = plain(m);
            let mut pos = 0;
            let mut hit = None;
            for t in self.text.split(|c: char| !c.is_alphanumeric()) {
                let at = pos..pos + t.len();
                pos = at.end + self.text[at.end..].chars().next().map_or(0, char::len_utf8);
                if !t.is_empty() && plain(t) == key && self.free(&at) {
                    hit = Some(at);
                    break;
                }
            }
            all &= match hit {
                Some(at) => {
                    let new = if self.to.is_slavic() { o.clone() } else { to_latin(o, self.from) };
                    self.put(at, new)
                }
                None => false,
            };
        }
        all
    }
}

/// "dall'istruttore" is a preposition and a word: look only for the word.
fn split_articles(text: &str) -> Vec<Range<usize>> {
    const ARTICLES: [&str; 16] =
        ["l", "d", "dell", "dall", "nell", "sull", "all", "un", "quell", "c", "s", "m", "t", "coll", "д", "л"];
    // One letter with an apostrophe is an article only before a vowel: "L'vovič" is a patronymic.
    let vowel = |c: char| "aeiouhàèéìòùаеёиоуэюяіїє".contains(c.to_lowercase().next().unwrap_or(c));
    words(text)
        .into_iter()
        .map(|w| {
            let word = &text[w.clone()];
            match word.char_indices().find(|(_, c)| matches!(c, '\'' | '’')) {
                Some((i, c))
                    if ARTICLES.contains(&word[..i].to_lowercase().as_str())
                        && (word[..i].chars().count() > 1 && i + c.len_utf8() < word.len()
                            || word[i + c.len_utf8()..].starts_with(vowel)) =>
                {
                    w.start + i + c.len_utf8()..w.end
                }
                _ => w,
            }
        })
        .collect()
}

fn c_is_plus(text: &str, at: usize) -> bool {
    text[at..].starts_with('+') || !text[..at].ends_with('+')
}

/// The name without quotes and legal form.
fn inner_name(org: &str) -> &str {
    const QUOTES: [char; 5] = ['«', '»', '“', '”', '"'];
    if let (Some(a), Some(b)) = (org.find(QUOTES), org.rfind(QUOTES)) {
        let start = a + org[a..].chars().next().map_or(1, char::len_utf8);
        if start < b {
            return &org[start..b];
        }
    }
    const FORMS: [&str; 16] = [
        "ltd", "limited", "llp", "llc", "plc", "inc", "corp", "gmbh", "s.r.l", "srl", "s.p.a", "spa", "s.n.c", "snc",
        "s.a.s", "sas",
    ];
    let t = org.trim();
    match t.rfind(' ') {
        Some(i) if FORMS.contains(&t[i + 1..].trim_end_matches('.').to_lowercase().as_str()) => {
            t[..i].trim_end_matches(',')
        }
        _ => t,
    }
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// Letters and digits, with look-alike Cyrillic and Latin letters treated as the same.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_uppercase)
        .map(|c| match c {
            'А' => 'A',
            'В' => 'B',
            'С' => 'C',
            'Е' => 'E',
            'Н' => 'H',
            'К' => 'K',
            'М' => 'M',
            'О' => 'O',
            'Р' => 'P',
            'Т' => 'T',
            'Х' => 'X',
            c => c,
        })
        .collect()
}

/// The real number in the format the translator chose: `8,878.61` instead of `8 878,61`.
fn like_number(found: &str, mock: &str, original: &str) -> String {
    let separators = |s: &str| -> Vec<char> { s.chars().filter(|c| !c.is_ascii_digit()).collect() };
    if separators(found) == separators(mock) && digits(mock).len() == digits(original).len() {
        // The number format has not changed.
        return original.to_string();
    }
    // The fractional part is one or two digits after the last separator.
    let fraction = |s: &str| {
        s.rfind(['.', ','])
            .filter(|i| s.len() - i <= 3 && s[i + 1..].chars().all(|c| c.is_ascii_digit()))
            .map(|i| s[i + 1..].len())
    };
    let part = fraction(original).unwrap_or(0);
    let all = digits(original);
    let (whole, cents) = all.split_at(all.len() - part);
    let point = fraction(found).and_then(|n| found.chars().rev().nth(n));
    let body = match point {
        Some(p) => &found[..found.rfind(p).unwrap_or(found.len())],
        None => found,
    };
    let group = body.chars().find(|c| !c.is_ascii_digit());
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if let Some(g) = group
            && i > 0
            && (whole.len() - i) % 3 == 0
        {
            out.push(g);
        }
        out.push(c);
    }
    if part > 0 {
        out.push(point.unwrap_or(if group == Some(',') { '.' } else { ',' }));
        out.push_str(cents);
    }
    out
}

/// Whether this is one name in different cases and alphabets.
fn same_word(mock: &str, found: &str, given: bool) -> bool {
    if !found.chars().next().is_some_and(char::is_uppercase) || found.chars().count() < 2 {
        return false;
    }
    if mock.to_lowercase() == found.to_lowercase() {
        return true;
    }
    let cyrillic = |s: &str| s.chars().any(is_cyrillic);
    let stem = if cyrillic(mock) { split(mock, given).1 } else { mock.to_lowercase() };
    if cyrillic(mock) == cyrillic(found) && cyrillic(mock) {
        let f = found.to_lowercase();
        let common = f.chars().zip(stem.chars()).take_while(|(a, b)| a == b).count();
        let (ls, lf) = (stem.chars().count(), f.chars().count());
        if common + 1 >= ls && common >= 3 && lf <= ls + 3 {
            return true;
        }
    }
    let (a, b) = (skeleton(&stem), skeleton(found));
    if a.chars().count() < 2 {
        return a == b;
    }
    let extra = b.chars().count().saturating_sub(a.chars().count());
    // Italian and English write «Лазарь» as Lazzaro and «Нестор» as Nestore: the skeleton is the same.
    b == a
        || b.starts_with(&a) && extra <= 2
        || a.chars().count() >= 4 && distance(&a, &b) <= 1 && a.chars().next() == b.chars().next()
}

/// The real name in the case in which the translator put the mock.
fn inflect(
    original: &str,
    mock: &str,
    found: &str,
    given: bool,
    from: Lang,
    to: Lang,
    spelled: Option<&str>,
) -> String {
    let base = spelled.map_or_else(|| between_slavic(original, from, to), str::to_string);
    if from == to && found.to_lowercase() == mock.to_lowercase() {
        return base;
    }
    let (class, mock_stem, _) = split(mock, given);
    let (_, stem, _) = split(&base, given);
    let f = found.to_lowercase();
    // The ending is whatever follows the mock's stem in the translation.
    let cut: usize = f
        .chars()
        .zip(mock_stem.chars())
        .take_while(|(a, b)| a == b || "иіыўв".contains(*a) && "иіыўв".contains(*b))
        .count();
    if cut + 1 < mock_stem.chars().count()
        || matches!(class, Class::LatinWord | Class::LatinGivenM | Class::LatinGivenF)
    {
        return base;
    }
    let ending: String = f.chars().skip(mock_stem.chars().count()).collect();
    if ending.chars().count() > 3 {
        return base;
    }
    like_case(&base, &join(&stem, &ending, &mock_stem, to))
}

// ------------------------------------------------------------ assembly

pub struct Source<'a> {
    pub package: &'a Package,
    pub paragraphs: &'a [Paragraph],
    pub replacements: &'a [Replacement],
    pub lang: Lang,
}

/// The language of the translation received.
pub fn translation_language(translated: &Package) -> Result<Lang, DocxError> {
    let ps = translated.paragraphs()?;
    Ok(Lang::detect(&ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n")))
}

/// How well a translation matches this document: the share of mocks found in it. Helps to identify the case.
pub fn likeness(source: &Source, translated: &Package) -> Result<f32, DocxError> {
    let ps = translated.paragraphs()?;
    let to = translation_language(translated)?;
    let whole = ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n");
    let sample: Vec<&Replacement> =
        source.replacements.iter().filter(|r| r.mock.chars().count() > 3).take(60).collect();
    let mut search = Search::new(&whole, source.lang, to);
    let hits = sample.iter().filter(|r| search.apply(r, None)).count();
    Ok(if sample.is_empty() { 0.0 } else { hits as f32 / sample.len() as f32 })
}

pub fn restore(source: &Source, translated: &Package, to: Lang, list: &[Spelling]) -> Result<Restored, DocxError> {
    let sent = translated.paragraphs()?;
    let spelled: BTreeMap<(Kind, &str), &str> =
        list.iter().map(|s| ((s.kind, s.original.as_str()), s.text.as_str())).collect();
    let masked: Vec<String> =
        source.paragraphs.iter().enumerate().map(|(i, p)| masked_text(p, i, source.replacements)).collect();
    let filled = |t: &str| !t.trim().is_empty();
    let ours: Vec<usize> = (0..masked.len()).filter(|i| filled(&masked[*i])).collect();
    let theirs: Vec<usize> = (0..sent.len()).filter(|i| filled(&sent[*i].text)).collect();
    let pairs = align(&ours, &theirs, &masked, source.paragraphs, &sent);
    let complete = pairs.len() == ours.len() && pairs.len() == theirs.len();

    let mut searches: Vec<Search> = sent.iter().map(|p| Search::new(&p.text, source.lang, to)).collect();
    let place: BTreeMap<usize, usize> = pairs.iter().copied().collect();
    let mut missing = Vec::new();
    // First what can be found exactly; names and short numbers later, so they do not take another's place.
    let mut order: Vec<usize> = (0..source.replacements.len()).collect();
    order.sort_by_key(|i| {
        let r = &source.replacements[*i];
        let rank = match r.kind {
            Kind::Account | Kind::DocNumber | Kind::Phone | Kind::Email | Kind::Url => 0,
            Kind::Date => 1,
            Kind::Org | Kind::Position => 2,
            Kind::Person | Kind::City | Kind::Address | Kind::Other => 3,
            Kind::Amount | Kind::Number => 4,
        };
        (rank, r.paragraph, r.range.start)
    });
    let mut second = Vec::new();
    for i in order {
        let r = &source.replacements[i];
        let spelling = spelled.get(&(r.kind, r.original.as_str())).copied();
        match place.get(&r.paragraph) {
            Some(t) if searches[*t].apply(r, spelling) => {}
            _ => second.push(i),
        }
    }
    // The paragraph may have moved to a neighbour. Short numbers are not searched for far away: they are not unique.
    for i in second {
        let r = &source.replacements[i];
        let spelling = spelled.get(&(r.kind, r.original.as_str())).copied();
        let unique = r.mock.chars().filter(|c| c.is_alphanumeric()).count() >= 5;
        let centre = place
            .get(&r.paragraph)
            .copied()
            .unwrap_or_else(|| place.range(..r.paragraph).next_back().map_or(0, |(_, t)| *t));
        let mut around: Vec<usize> = (0..searches.len()).collect();
        around.sort_by_key(|t| t.abs_diff(centre));
        let reach = if complete {
            0
        } else if unique {
            around.len()
        } else {
            3
        };
        if !around.into_iter().take(reach).any(|t| searches[t].apply(r, spelling)) {
            missing.push(i);
        }
    }
    missing.sort_unstable();

    let finals: Vec<String> = searches.iter().map(|s| splice(s.text, s.edits.clone())).collect();
    let leftovers = leftovers(source.replacements, &finals);
    let (file, mode) = if complete {
        let mut out = source.package.clone();
        let edits: Vec<ParagraphEdit> = pairs
            .iter()
            .map(|(o, t)| ParagraphEdit { paragraph: *o, replacements: fit(&source.paragraphs[*o], &finals[*t]) })
            .collect();
        out.replace(source.paragraphs, &edits)?;
        out.translate_numbering(source.lang, to)?;
        (out, Mode::Frame)
    } else {
        let mut out = translated.clone();
        let edits: Vec<ParagraphEdit> = searches
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut replacements = s.edits.clone();
                replacements.sort_by_key(|(r, _)| r.start);
                ParagraphEdit { paragraph: i, replacements }
            })
            .collect();
        out.replace(&sent, &edits)?;
        (out, Mode::AsSent)
    };
    let mut out = file;
    out.set_language(match to {
        Lang::Be => "be-BY",
        Lang::Ru => "ru-RU",
        Lang::Uk => "uk-UA",
        Lang::En => "en-GB",
        Lang::It => "it-IT",
    })?;
    Ok(Restored { file: out.write()?, mode, missing, leftovers })
}

/// Paragraph of the original → paragraph of the translation.
fn align(
    ours: &[usize],
    theirs: &[usize],
    masked: &[String],
    ps: &[Paragraph],
    sent: &[Paragraph],
) -> Vec<(usize, usize)> {
    let same_shape =
        ours.len() == theirs.len() && ours.iter().zip(theirs).all(|(o, t)| ps[*o].in_table == sent[*t].in_table);
    if same_shape {
        return ours.iter().copied().zip(theirs.iter().copied()).collect();
    }
    // Common features: digits and mocks, similar length, in a table or not.
    struct Features {
        numbers: BTreeSet<String>,
        names: BTreeSet<String>,
        length: f32,
        table: bool,
    }
    let features = |t: &str, table: bool| Features {
        numbers: t.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(str::to_string).collect(),
        names: name_words(t)
            .into_iter()
            .filter(|w| w.chars().next().is_some_and(char::is_uppercase))
            .map(skeleton)
            .filter(|s| s.len() > 2)
            .collect(),
        length: t.chars().count() as f32,
        table,
    };
    let a: Vec<Features> = ours.iter().map(|i| features(&masked[*i], ps[*i].in_table)).collect();
    let b: Vec<Features> = theirs.iter().map(|i| features(&sent[*i].text, sent[*i].in_table)).collect();
    let score = |x: &Features, y: &Features| {
        let shared = x.numbers.intersection(&y.numbers).count() + x.names.intersection(&y.names).count();
        let ratio = x.length.min(y.length) / x.length.max(y.length).max(1.0);
        let lone = !x.numbers.is_empty() && !y.numbers.is_empty() && x.numbers.is_disjoint(&y.numbers);
        shared as f32 * 2.0 + ratio - 0.5 - if lone { 1.0 } else { 0.0 } - if x.table == y.table { 0.0 } else { 0.7 }
    };
    let (n, m) = (a.len(), b.len());
    let mut best = vec![vec![0.0f32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            best[i][j] = (score(&a[i], &b[j]) + best[i + 1][j + 1]).max(best[i + 1][j]).max(best[i][j + 1]);
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        if best[i][j] <= best[i + 1][j] {
            i += 1;
        } else if best[i][j] <= best[i][j + 1] {
            j += 1;
        } else {
            out.push((ours[i], theirs[j]));
            i += 1;
            j += 1;
        }
    }
    out
}

/// Spreads the new text over the old paragraph's runs so that bold stays bold.
fn fit(p: &Paragraph, text: &str) -> Edits {
    // Tabs and line breaks split a paragraph into fields; they must not change, so the text is split the same way.
    let mut fields: Vec<Vec<Range<usize>>> = vec![Vec::new()];
    for s in &p.segments {
        if s.is_fixed() {
            fields.push(Vec::new());
        } else if !s.text.is_empty() {
            fields.last_mut().expect("there is at least one field").push(s.text.clone());
        }
    }
    let mut parts: Vec<String> = text.split(['\t', '\n']).map(str::to_string).collect();
    if parts.len() != fields.len() {
        // The translator lost or added a tab: all the text goes into the largest field.
        let big = (0..fields.len()).max_by_key(|i| fields[*i].iter().map(|r| r.len()).sum::<usize>()).unwrap_or(0);
        let joined = parts.join(" ");
        parts = vec![String::new(); fields.len()];
        parts[big] = joined;
    }
    let format = |r: &Range<usize>| p.segments.iter().find(|s| s.text == *r).map_or("", |s| s.format.as_str());
    let mut out = Vec::new();
    for (ranges, part) in fields.iter().zip(&parts) {
        // Adjacent runs that look the same are one run.
        let mut groups: Vec<Range<usize>> = Vec::new();
        for (i, r) in ranges.iter().enumerate() {
            match groups.last_mut() {
                Some(g) if format(&ranges[i - 1]) == format(r) || p.text[r.clone()].trim().is_empty() => g.end = r.end,
                _ => groups.push(r.clone()),
            }
        }
        let Some(first) = groups.first() else { continue };
        let total = (first.start..groups[groups.len() - 1].end).len().max(1) as f32;
        let mut pos = 0;
        for (i, g) in groups.iter().enumerate() {
            let end = if i + 1 == groups.len() {
                part.len()
            } else {
                let share = (g.end - first.start) as f32 / total;
                boundary(part, pos, (part.len() as f32 * share) as usize, &p.text[..g.end])
            };
            out.push((g.clone(), part[pos..end].to_string()));
            pos = end;
        }
    }
    out
}

/// A word boundary near the desired place; better one preceded by the same character as in the original.
fn boundary(text: &str, from: usize, want: usize, before: &str) -> usize {
    let mark =
        before.trim_end().chars().next_back().filter(|c| matches!(c, ':' | '.' | ',' | ';' | ')' | '»' | '"' | '”'));
    let spaced = before.ends_with(char::is_whitespace);
    let window = (text.len() / 3).max(12);
    let mut best = (usize::MAX, text.len());
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        let edge = prev
            .is_some_and(|p| p.is_whitespace() != c.is_whitespace() || !p.is_alphanumeric() || !c.is_alphanumeric());
        if edge && i >= from {
            let head = text[..i].trim_end();
            let bonus = mark.is_some_and(|m| head.ends_with(m)) && i.abs_diff(want) <= window;
            let space = prev.is_some_and(char::is_whitespace) == spaced;
            let cost = i.abs_diff(want) + if bonus || mark.is_none() { 0 } else { window } + if space { 0 } else { 4 };
            if cost < best.0 {
                best = (cost, i);
            }
        }
        prev = Some(c);
    }
    best.1.max(from)
}

/// Words that still resemble mocks.
fn leftovers(replacements: &[Replacement], finals: &[String]) -> Vec<String> {
    let mut mocks: BTreeSet<String> = BTreeSet::new();
    let mut originals: BTreeSet<String> = BTreeSet::new();
    for r in replacements.iter().filter(|r| is_wordy(r.kind) || r.kind == Kind::Address) {
        let long = |s: &str| {
            name_words(s)
                .into_iter()
                .filter(|w| !keeps(w) && w.chars().count() >= 5 && w.chars().next().is_some_and(char::is_uppercase))
                .map(|w| skeleton(&split(w, false).1))
                .filter(|s| s.len() >= 4)
                .collect::<Vec<_>>()
        };
        mocks.extend(long(&r.mock));
        originals.extend(long(&r.original));
    }
    let mut out = Vec::new();
    for t in finals {
        for w in name_words(t) {
            let s = skeleton(w);
            if w.chars().next().is_some_and(char::is_uppercase)
                && mocks.iter().any(|m| s.starts_with(m.as_str()) && s.len() <= m.len() + 2)
                && !originals.iter().any(|o| s.starts_with(o.as_str()))
            {
                out.push(w.to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docx::Entry;
    use crate::hide::{Hidden, hide};
    use crate::rules::Finding;

    fn package(paragraphs: &[String]) -> Package {
        let e = |n: &str, d: String| Entry { name: n.into(), data: d.into_bytes() };
        let body: String = paragraphs.iter().map(|p| format!("<w:p>{p}</w:p>")).collect();
        let ns = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
        Package {
            entries: vec![
                e("[Content_Types].xml", "<Types></Types>".into()),
                e("word/document.xml", format!("<w:document {ns}><w:body>{body}</w:body></w:document>")),
            ],
        }
    }

    fn plain_package(lines: &[String]) -> Package {
        package(&lines.iter().map(|l| format!("<w:r><w:t>{}</w:t></w:r>", crate::xml::escape(l))).collect::<Vec<_>>())
    }

    /// Lines with `[[TYPE|text]]` markup → a document and findings.
    fn marked(lines: &[&str]) -> (Package, Vec<Paragraph>, Vec<Vec<Finding>>) {
        let (mut texts, mut all) = (vec![], vec![]);
        for line in lines {
            let (mut text, mut found, mut rest) = (String::new(), vec![], *line);
            while let Some((head, tail)) = rest.split_once("[[") {
                let (mark, after) = tail.split_once("]]").unwrap();
                let (kind, value) = mark.split_once('|').unwrap();
                text.push_str(head);
                let kind: Kind = serde_json::from_str(&format!("\"{kind}\"")).unwrap();
                found.push(Finding { range: text.len()..text.len() + value.len(), kind });
                text.push_str(value);
                rest = after;
            }
            text.push_str(rest);
            texts.push(text);
            all.push(found);
        }
        let p = plain_package(&texts);
        let ps = p.paragraphs().unwrap();
        (p, ps, all)
    }

    fn texts(file: &[u8]) -> Vec<String> {
        Package::read(file).unwrap().paragraphs().unwrap().into_iter().map(|p| p.text).collect()
    }

    struct Dictionary;
    impl Phrases for Dictionary {
        fn translate(&mut self, text: &str, _: Lang, _: Lang) -> Option<String> {
            Some(
                match text {
                    "нотариус" => "notaio",
                    "сто двадцать восемь" => "centoventotto",
                    _ => return None,
                }
                .to_string(),
            )
        }
    }

    fn cycle(
        lines: &[&str],
        seed: u64,
        to: Lang,
        translate: impl Fn(&Hidden, &[String]) -> Vec<String>,
    ) -> (Vec<String>, Restored) {
        let (p, ps, found) = marked(lines);
        let h = hide(&p, &ps, &found, seed).unwrap();
        assert!(h.leaks.is_empty(), "{:?} {:?}", h.leaks, h.replacements);
        let sent = plain_package(&translate(&h, &texts(&h.file)));
        let list = spellings(&h.replacements, h.lang, to, &mut Dictionary);
        let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
        assert!(likeness(&source, &sent).unwrap() > 0.7, "{}", likeness(&source, &sent).unwrap());
        let r = restore(&source, &sent, to, &list).unwrap();
        (texts(&r.file), r)
    }

    #[test]
    fn untouched_mocks_return_the_original_text_of_the_corpus() {
        untouched(include_str!("../../../tests/fixtures/synthetic/corpus.json"));
    }

    #[test]
    fn untouched_mocks_return_the_original_text_of_the_control_set() {
        untouched(include_str!("../../../tests/fixtures/synthetic/control.json"));
    }

    fn untouched(raw: &str) {
        {
            let docs: BTreeMap<String, String> = serde_json::from_str(raw).unwrap();
            for (code, doc) in docs {
                let doc = [
                    "DOCNUM", "PERSON", "ORG", "ADDRESS", "CITY", "DATE", "AMOUNT", "ACCOUNT", "PHONE", "EMAIL",
                    "POSITION", "NUMBER",
                ]
                .iter()
                .zip([
                    "DocNumber",
                    "Person",
                    "Org",
                    "Address",
                    "City",
                    "Date",
                    "Amount",
                    "Account",
                    "Phone",
                    "Email",
                    "Position",
                    "Number",
                ])
                .fold(doc, |d, (a, b)| d.replace(&format!("[[{a}|"), &format!("[[{b}|")));
                let lines: Vec<&str> = doc.lines().collect();
                let (_, ps, _) = marked(&lines);
                for seed in 0..30 {
                    let (got, r) = cycle(&lines, seed, Lang::from_code(&code).unwrap(), |_, t| t.to_vec());
                    let missing: Vec<_> = r.missing.iter().collect();
                    for (g, p) in got.iter().zip(&ps) {
                        assert_eq!(*g, p.text, "{code} seed {seed}");
                    }
                    assert!(missing.is_empty(), "{code} seed {seed}: {missing:?}");
                    assert!(r.leftovers.is_empty(), "{:?}", r.leftovers);
                    assert_eq!(r.mode, Mode::Frame);
                }
            }
        }
    }

    /// Imitates a translator: names in another transliteration, dates and numbers the Italian way.
    #[test]
    fn russian_contract_comes_back_in_italian() {
        let lines = [
            "Город [[City|Минск]], [[Date|14 марта 2024 года]]",
            "Продавец [[Person|Мельникова Ольга Павловна]], паспорт [[DocNumber|HB 2847561]]",
            "Цена [[Amount|187 500,50]] рублей, госпошлина [[Amount|сто двадцать восемь]] рублей",
            "Ключи вручены [[Person|Мельниковой О.П.]] [[Date|05.04.2024]], тел. [[Phone|+375 29 614-73-05]]",
            "Удостоверил [[Position|нотариус]] [[Person|Р. В. Дашкевич]], [[Org|ОАО «Сож-Банк»]]",
        ];
        for seed in 0..40 {
            let (got, r) = cycle(&lines, seed, Lang::It, |h, _| {
                let m = |i: usize| h.replacements[i].mock.clone();
                let latin = |s: &str| to_latin(s, Lang::Ru).replace("iu", "yu").replace("ia", "ya");
                let it = |s: &str| {
                    let d = &dates(s)[0].date;
                    let months = [
                        "gennaio",
                        "febbraio",
                        "marzo",
                        "aprile",
                        "maggio",
                        "giugno",
                        "luglio",
                        "agosto",
                        "settembre",
                        "ottobre",
                        "novembre",
                        "dicembre",
                    ];
                    format!("{} {} {}", d.day.unwrap(), months[d.month as usize - 1], d.year.unwrap())
                };
                let name = m(2);
                let short = {
                    // «Дубровой Э.А.» → "E.A. Dubrova"
                    let full = name.split(' ').next().unwrap().to_string();
                    let i = m(6).split_once(' ').unwrap().1.to_string();
                    format!("{} {}", latin(&i), latin(&full))
                };
                let amount = m(4).replace([' ', '\u{a0}'], ".");
                let written = translations(&m(5))[4];
                let position = translations(&m(9))[4];
                let org = translations(&m(11))[4];
                vec![
                    format!("Città di {}, {}", latin(&m(0)), it(&m(1))),
                    format!("Il venditore {}, passaporto {}", latin(&name), m(3)),
                    format!("Prezzo {amount} rubli, tassa di {written} rubli"),
                    format!(
                        "Le chiavi sono state consegnate a {short} il {}, tel. {}",
                        m(7).replace('.', "/"),
                        m(8).replace('-', " ")
                    ),
                    format!("Autenticato dall'{position} {}, {org} S.p.A.", latin(&m(10))),
                ]
            });
            assert!(r.missing.is_empty(), "seed {seed}: {:?} {got:#?}", r.missing);
            assert_eq!(got[0], "Città di Minsk, 14 marzo 2024", "seed {seed}");
            assert_eq!(got[1], "Il venditore Melnikova Olga Pavlovna, passaporto HB 2847561", "seed {seed}");
            assert_eq!(got[2], "Prezzo 187.500,50 rubli, tassa di centoventotto rubli", "seed {seed}");
            assert_eq!(
                got[3], "Le chiavi sono state consegnate a O.P. Melnikova il 05/04/2024, tel. +375 29 614-73-05",
                "seed {seed}"
            );
            assert_eq!(got[4], "Autenticato dall'notaio R. V. Dashkevich, Sozh-Bank S.p.A.", "seed {seed}");
            assert!(r.leftovers.is_empty(), "{:?}", r.leftovers);
        }
    }

    /// This is how ChatGPT reshapes a document: tables, its own headings, another transliteration.
    #[test]
    fn rebuilt_document_gets_exact_names_back() {
        let lines = [
            "Паспорт выдан [[Org|Советским РОВД г. Гомеля]] [[Date|11.05.2019]]",
            "Банк: [[Org|ОАО «Сож-Банк»]], [[City|Минск]]",
        ];
        for seed in 0..40 {
            let (p, ps, found) = marked(&lines);
            let h = hide(&p, &ps, &found, seed).unwrap();
            let m = |i: usize| h.replacements[i].mock.clone();
            let latin = |s: &str| to_latin(s, Lang::Ru).replace("ii", "ij").replace("ia", "ja").replace("sh", "š");
            let office: Vec<String> = m(0).split(' ').map(latin).collect();
            let bank = latin(inner_name(&m(2)));
            let sent = plain_package(&[
                "Dati".into(),
                "Passaporto".into(),
                format!("rilasciato il {} dal ROVD {} della città di {}", m(1), office[0], office[3]),
                "Banca".into(),
                format!("OAO «{bank}» (società per azioni), {}", latin(&m(3))),
            ]);
            let list = spellings(&h.replacements, h.lang, Lang::It, &mut NoPhrases);
            let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
            let r = restore(&source, &sent, Lang::It, &list).unwrap();
            let got = texts(&r.file);
            assert_eq!(
                got[2], "rilasciato il 11.05.2019 dal ROVD Sovetskii della città di Homel",
                "{seed} {:?}",
                h.replacements
            );
            assert_eq!(got[4], "OAO «Sozh-Bank» (società per azioni), Minsk", "{seed} {:?}", h.replacements);
            assert!(r.missing.is_empty(), "{seed}");
        }
    }

    #[test]
    fn apostrophe_in_a_name_is_not_an_article() {
        let split = |t: &'static str| split_articles(t).into_iter().map(|r| &t[r]).collect::<Vec<_>>();
        assert_eq!(split("Lazar' L'vovič"), ["Lazar'", "L'vovič"]);
        assert_eq!(split("dall'istruttore d'Inverno"), ["istruttore", "Inverno"]);
    }

    #[test]
    fn a_date_in_words_comes_back_whole() {
        struct Word;
        impl Phrases for Word {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                Some("ventisei aprile duemilaventiquattro".into())
            }
        }
        let (p, ps, found) = marked(&[
            "Составлено [[Date|двадцать шестого апреля две тысячи двадцать четвёртого года]] в двух экземплярах",
        ]);
        let h = hide(&p, &ps, &found, 3).unwrap();
        assert!(h.leaks.is_empty());
        let d = dates(&h.replacements[0].mock)[0].date;
        let sent = plain_package(&[format!(
            "Redatto il {} in duplice copia della parte",
            crate::lang::plain_date(d, Lang::It)
        )]);
        let list = spellings(&h.replacements, h.lang, Lang::It, &mut Word);
        let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
        let r = restore(&source, &sent, Lang::It, &list).unwrap();
        assert_eq!(texts(&r.file), ["Redatto il ventisei aprile duemilaventiquattro in duplice copia della parte"]);
    }

    #[test]
    fn changed_structure_returns_data_into_the_sent_file_and_reports_losses() {
        let lines = [
            "Гражданин [[Person|Корзун Игорь Степанович]]",
            "Счёт [[Account|BY86AKBB30120000751930000000]]",
            "Телефон [[Phone|+375 29 614-73-05]]",
        ];
        let (p, ps, found) = marked(&lines);
        let h = hide(&p, &ps, &found, 5).unwrap();
        // The first two paragraphs are merged, the third is lost.
        let sent = plain_package(&[format!(
            "Citizen {}, account {}",
            to_latin(&h.replacements[0].mock, Lang::Ru),
            h.replacements[1].mock
        )]);
        let list = spellings(&h.replacements, h.lang, Lang::En, &mut NoPhrases);
        let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
        let r = restore(&source, &sent, Lang::En, &list).unwrap();
        assert_eq!(texts(&r.file), ["Citizen Korzun Igor Stepanovich, account BY86AKBB30120000751930000000"]);
        assert_eq!((r.mode, r.missing), (Mode::AsSent, vec![2]));
    }

    #[test]
    fn case_moves_back_in_translation_between_slavic_languages() {
        let lines = ["Выдана [[Person|Мельниковой Ольге Павловне]] на срок"];
        let (got, r) = cycle(&lines, 11, Lang::Uk, |h, _| {
            // The translator used the genitive instead of the dative.
            let m = &h.replacements[0].mock;
            let surname = m.split(' ').next().unwrap();
            vec![format!("Видана на ім'я {surname} {}", m.split_once(' ').unwrap().1)]
        });
        assert!(r.missing.is_empty(), "{got:?}");
        assert!(got[0].contains("Мельніковой") || got[0].contains("Мельников"), "{got:?}");
    }

    #[test]
    fn bold_label_stays_bold_after_translation() {
        let p = package(&["<w:r><w:rPr><w:b/></w:rPr><w:t>Продавец:</w:t></w:r><w:r><w:t xml:space=\"preserve\"> гражданин города</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>подпись</w:t></w:r>".to_string()]);
        let ps = p.paragraphs().unwrap();
        let sent = package(&[
            "<w:r><w:t>Venditore: cittadino della città</w:t></w:r><w:r><w:tab/><w:t>firma</w:t></w:r>".to_string(),
        ]);
        let source = Source { package: &p, paragraphs: &ps, replacements: &[], lang: Lang::Ru };
        let r = restore(&source, &sent, Lang::It, &[]).unwrap();
        let out = Package::read(&r.file).unwrap();
        assert!(out.part_str("word/document.xml").unwrap().contains("<w:b/></w:rPr><w:t>Venditore:</w:t>"));
        assert_eq!(texts(&r.file), ["Venditore: cittadino della città\tfirma"]);
    }

    #[test]
    fn numbers_take_the_look_chosen_by_the_translator() {
        assert_eq!(like_number("8,878.61", "8 878,61", "2 340,50"), "2,340.50");
        assert_eq!(like_number("388.633", "388 633", "187 500"), "187.500");
        assert_eq!(like_number("388633", "388 633", "87 500"), "87500");
        assert_eq!(like_number("79.5", "79,5", "64,3"), "64.3");
    }

    #[test]
    fn one_correction_changes_every_mention() {
        let s = |o: &str, t: &str| Spelling { kind: Kind::Person, original: o.into(), text: t.into(), check: true };
        let mut list = [s("Мельникова Ольга", "Melnikova Olga"), s("Мельниковой О.", "Melnikova O.")];
        correct(&mut list, 0, "Melnikava Volha");
        assert_eq!(list[1].text, "Melnikava O.");
    }
}
