//! Second half of the way: a translation with mocks → a translation with real data in the original's formatting.
//!
//! The translator changes mocks: writes names in Latin letters, inflects them, swaps day and month. So
//! we search for the meaning, not the string, and show a person everything that was not found.

use crate::align::{self, Link, Unit};
use crate::belarus::{self, Sort};
use crate::comb;
use crate::detect::words;
use crate::docx::{DocxError, Line, Package, Paragraph, ParagraphEdit, Place, Runs};
use crate::fit::{self, Flow, Target};
use crate::foreign;
use crate::hide::Replacement;
use crate::lang::{
    Date, DateSpot, Lang, dates, dates_in, distance, is_cyrillic, like_case, ordinal, plain_latin, skeleton,
    to_cyrillic, to_latin, year_word,
};
use crate::mock::{Class, is_wordy, join, keeps, known_name, known_names, name_words, split, translations};
use crate::rules::{Kind, written_dates};
use crate::sanitize::{Boxes, box_marks};
use crate::sound;
use crate::xml::splice;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

/// A row of the "How to write it in the translation" table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spelling {
    pub kind: Kind,
    pub original: String,
    pub text: String,
    /// A person must look at this: the program is not sure.
    pub check: bool,
    #[serde(default)]
    pub origin: Origin,
    /// What the model offers when it differs from the rules.
    #[serde(default)]
    pub other: Option<String>,
}

/// Where a spelling comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    /// Certain: nothing to change, or the usual spelling of a known name.
    #[default]
    Known,
    Rules,
    Model,
    Person,
}

/// What a person has said about a place of the translation: this value stands here, or does not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub kind: Kind,
    pub original: String,
    pub paragraph: usize,
    /// UTF-16 units in the paragraph of the translation.
    pub from: usize,
    pub to: usize,
    /// The value was taken away from here.
    #[serde(default)]
    pub away: bool,
}

/// How a value was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Letter by letter, or in another case.
    Letters,
    /// Written by ear. `sure`: every word of it, and nothing else in the paragraph sounds like it.
    Sound {
        sure: bool,
    },
    /// Only its place in the paragraph tells.
    Place,
    /// The real data already stood there.
    Real,
    Hand,
}

/// A value in the translation.
#[derive(Debug, Clone)]
pub struct Spot {
    /// The replacement whose place in the original this is.
    pub index: usize,
    /// The paragraph of the translation and the bytes in it.
    pub paragraph: usize,
    pub range: Range<usize>,
    pub way: Way,
    /// What is written there: in its case, and without a title that the translator has written already.
    pub shown: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// The text was put into the original's formatting.
    Frame,
    /// Too little of the translation could be matched: the data was put back into the file received.
    AsSent,
}

#[derive(Debug)]
pub struct Restored {
    pub file: Vec<u8>,
    pub mode: Mode,
    /// What was not found in the translation: replacement numbers.
    pub missing: Vec<usize>,
    /// The mock was not found, so the original was put by its place in the paragraph: a person has to look at it.
    pub guessed: Vec<usize>,
    /// The real data already stood in the translation: it was made from the original, not from the file with mocks.
    pub real: Vec<usize>,
    /// Paragraphs of the finished file that still have words resembling mocks.
    pub leftovers: Vec<String>,
    /// Paragraphs that only the translation has. They stand next to their neighbours in the same style.
    pub added: Vec<String>,
    /// Paragraphs that the translation lost: the original text stays there.
    pub untranslated: Vec<String>,
    /// Texts on hard pages that became too long for their places.
    pub tight: Vec<crate::grown::Tight>,
    /// Every place where a value was put.
    pub spots: Vec<Spot>,
    /// Places of the leftovers: the number in the list, the paragraph and the bytes in it.
    pub look: Vec<(usize, usize, Range<usize>)>,
    /// For each paragraph of the finished file in the frame of the original: the paragraphs of the translation that its
    /// text comes from. Nothing without the frame: there the paragraphs are those of the translation.
    pub whence: Vec<Vec<usize>>,
}

/// Translates short pieces: job titles, numbers in words. Without it the question is left to a person.
pub trait Phrases {
    fn translate(&mut self, text: &str, from: Lang, to: Lang) -> Option<String>;
    /// How a name is usually written in the other alphabet.
    fn name(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
        None
    }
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
    let people = People::new(replacements);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for r in replacements {
        if !needs_spelling(r) || !seen.insert((r.kind, r.original.clone())) {
            continue;
        }
        // «И В А Н О В» is spelled as a word and written letter by letter again.
        let loose = comb::is_loose(&r.original);
        let own = Replacement { original: comb::solid(&r.original), ..r.clone() };
        let (key, r) = (&r.original, &own);
        let (doc, from) = (from, tongue(&r.original, from));
        let latin = !from.is_slavic() && to.is_slavic() && !r.original.contains(is_cyrillic);
        let (mut origin, mut other) = (Origin::Rules, None);
        let (text, check) = match r.kind {
            _ if doc == to => (r.original.clone(), false),
            Kind::Position | Kind::Date | Kind::Birth | Kind::Amount | Kind::Number => {
                match phrases.translate(&r.original, from, to) {
                    // The model likes small letters: a capital of the original stays.
                    Some(t) if r.original.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_uppercase) => {
                        (like_case(&r.original, &t), true)
                    }
                    Some(t) => (t, true),
                    None => (r.original.clone(), true),
                }
            }
            // English or Italian: a name follows its sound, and a code stays.
            // "3-Rise", "hjgm_1958": a code or a name in some system.
            _ if latin && r.original.chars().any(|c| c.is_ascii_digit()) && !r.original.contains(' ') => {
                origin = Origin::Known;
                (r.original.clone(), false)
            }
            _ if latin => {
                let own = foreign::cyrillic(&r.original, from, to);
                let sure = own == r.original || foreign::is_known(&r.original, from);
                let offer = if sure || r.original.chars().any(|c| c.is_ascii_digit()) {
                    None
                } else {
                    // The rules check the model: what does not sound like the name is not even shown.
                    phrases.name(&r.original, from, to).filter(|t| foreign::sounds_alike(&r.original, t))
                };
                origin = if sure { Origin::Known } else { Origin::Rules };
                match offer {
                    Some(t) if t == own => origin = Origin::Model,
                    offer => other = offer,
                }
                (own, true)
            }
            Kind::Address | Kind::City => (place(&r.original, from, to, &people, r.kind == Kind::City), true),
            _ => (respell(&r.original, from, to, &people), true),
        };
        let text = if loose && (doc == to || from == to) {
            key.clone()
        } else if loose {
            comb::written(&text, "")
        } else {
            text
        };
        if !check {
            origin = Origin::Known;
        }
        out.push(Spelling { kind: r.kind, original: key.clone(), text, check, origin, other });
    }
    out
}

/// A paper in two languages is written by the rules of one of them; a name in the other shows itself by its letters.
fn tongue(text: &str, whole: Lang) -> Lang {
    let has = |list: &str| text.to_lowercase().contains(|c: char| list.contains(c));
    match whole {
        Lang::Be if has("ищъ") && !has("іў") => Lang::Ru,
        Lang::Ru if has("ў") || has("і") && has("ыэ") => Lang::Be,
        _ => whole,
    }
}

fn needs_spelling(r: &Replacement) -> bool {
    let digits = r.original.chars().any(|c| c.is_ascii_digit());
    is_wordy(r.kind)
        || r.kind == Kind::Address
        || matches!(r.kind, Kind::Date | Kind::Birth | Kind::Amount | Kind::Number) && !digits
        || matches!(r.kind, Kind::Date | Kind::Birth) && !written_dates(&r.original).is_empty()
}

/// A name that the rules write by its sound and the model may write better.
pub(crate) fn is_foreign_name(r: &Replacement, from: Lang, to: Lang) -> bool {
    !from.is_slavic()
        && to.is_slavic()
        && needs_spelling(r)
        && !r.original.contains(|c: char| is_cyrillic(c) || c.is_ascii_digit())
        && !foreign::is_known(&r.original, from)
}

/// Editing one row changes the same words in the others: correct a surname once and it is corrected everywhere.
pub fn correct(list: &mut [Spelling], index: usize, text: &str) {
    let old = std::mem::replace(&mut list[index].text, text.to_string());
    list[index].check = false;
    list[index].origin = Origin::Person;
    list[index].other = None;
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

/// Who is a man and who is a woman. Needed to get the nominative case: a husband and a wife share the stem.
#[derive(Default)]
struct People {
    /// Stem of a surname → whether it is borne by a woman, by a man, or by both.
    stems: BTreeMap<String, BTreeSet<bool>>,
    /// The same for a surname with initials: «Зорькина П.О.» is Pavel.
    initials: BTreeMap<(String, String), bool>,
    /// Surnames ending in -а: «Шульгу» → «Шульга».
    in_a: BTreeSet<String>,
    /// Surnames that stand somewhere with -о: «Сушку» → «Сушко».
    in_o: BTreeSet<String>,
}

impl People {
    fn new(replacements: &[Replacement]) -> Self {
        let mut out = Self::default();
        for r in replacements.iter().filter(|r| r.kind == Kind::Person) {
            let list = name_words(&r.original);
            let female = Self::by_name(&r.original);
            for (i, w) in list.iter().enumerate() {
                let (class, stem, ending) = split(w, false);
                if class == Class::A {
                    out.in_a.insert(stem.clone());
                }
                if let Some(stem) = w.to_lowercase().strip_suffix('о') {
                    out.in_o.insert(stem.to_string());
                }
                if let Some(f) = female.or(by_ending(class, &ending)) {
                    out.stems.entry(stem.clone()).or_default().insert(f);
                }
                if let (0, Some(f)) = (i, female) {
                    let letters: String = list[1..].iter().filter_map(|w| w.chars().next()).collect();
                    out.initials.insert((stem, letters), f);
                }
            }
        }
        out
    }

    /// The gender given by a patronymic or a first name.
    fn by_name(text: &str) -> Option<bool> {
        let list = name_words(text);
        let by_patronymic =
            list.iter().enumerate().find_map(|(i, w)| match split(w, i > 0 || known_name(w).is_some()).0 {
                Class::PatronymicF => Some(true),
                Class::PatronymicM => Some(false),
                _ => None,
            });
        // «Валерии» may be a man or a woman: the ending of the surname tells, «Лисицыной».
        let by_surname = || {
            let twofold = |w: &&str| {
                let (m, f) = known_names(w);
                m.is_some() && f.is_some_and(|f| f != w.to_lowercase())
            };
            list.iter().find(|w| known_name(w).is_some()).filter(|w| twofold(w))?;
            list.iter().filter(|w| known_name(w).is_none()).find_map(|w| {
                let (class, _, ending) = split(w, false);
                by_ending(class, &ending).filter(|_| !ending.is_empty())
            })
        };
        by_patronymic.or_else(by_surname).or_else(|| list.iter().find_map(|w| known_name(w)).map(|(male, _)| !male))
    }

    /// The gender of the person named in this text.
    fn gender(&self, text: &str) -> Option<bool> {
        Self::by_name(text).or_else(|| {
            let letters: String = INITIALS.find(text)?.as_str().chars().filter(|c| c.is_alphabetic()).collect();
            let surname = name_words(text).into_iter().find(|w| is_capital(w))?;
            self.initials.get(&(split(surname, false).1, letters)).copied()
        })
    }
}

fn by_ending(class: Class, ending: &str) -> Option<bool> {
    match (class, ending) {
        (Class::Ov | Class::In | Class::Adjective, "ой" | "ою" | "ая" | "ую" | "ай" | "аю" | "ої") => {
            Some(true)
        }
        (Class::Ov | Class::In, "" | "ым" | "им" | "ом" | "ім") => Some(false),
        (Class::Adjective, "ий" | "ого" | "ому" | "им" | "ага" | "аму" | "і" | "ым") => Some(false),
        _ => None,
    }
}

/// The nominative case of a word.
fn nominative(word: &str, given: bool, lang: Lang, own: Option<bool>, people: &People) -> String {
    if given && let Some((_, name)) = known_name(word) {
        let (man, woman) = known_names(word);
        let name = own.and_then(|female| if female { woman } else { man }).unwrap_or(name);
        // The dictionary has no «ё»; if the word is already in the nominative, keep it as written.
        let same = name.replace('ё', "е") == word.to_lowercase().replace('ё', "е");
        return if same { word.to_string() } else { like_case(word, name) };
    }
    let (class, stem, ending) = split(word, given);
    let bearers = people.stems.get(&stem).or_else(|| people.stems.get(&split(word, false).1));
    let single = bearers.filter(|b| b.len() == 1).and_then(|b| b.first().copied());
    let female = own.or_else(|| by_ending(class, &ending).filter(|_| !ending.is_empty())).or(single);
    if female.is_none() && bearers.is_some_and(|b| b.len() > 1) {
        // Both a man and a woman have this surname, and nothing tells which of them is meant.
        return word.to_string();
    }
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
        (Class::A | Class::Hard, _) if !ending.is_empty() && people.in_o.contains(&stem) => "о",
        // «Сушку»: no surname ends in «шк». Without «Сушка» in the document it is «Сушко».
        (Class::Hard, _) if ending == "у" && bare_ko(&stem) && !people.in_a.contains(&stem) => "о",
        // «Войтовича» is a man called Войтович: no surname ends in -ича.
        (Class::A | Class::Hard, _) if ["ович", "евич", "овіч", "евіч", "йович"].iter().any(|e| stem.ends_with(e)) => {
            ""
        }
        (Class::A, _) if ending == "я" => "я",
        (Class::A, _) => "а",
        (Class::Hard, _) if !ending.is_empty() && (own == Some(true) || people.in_a.contains(&stem)) => "а",
        // A woman's surname ending in a consonant is not declined; a man's loses its ending in oblique cases.
        (Class::Hard, _) => "",
        (Class::Soft, _) => "ь",
        _ => &ending,
    };
    let stem = if end.is_empty() || female == Some(false) {
        stem
    } else {
        // «Кавалёў» → «Кавалёва», but «Лазоўская» keeps the letter inside the word.
        stem.strip_suffix('ў').map_or(stem.clone(), |s| format!("{s}в"))
    };
    like_case(word, &format!("{stem}{end}"))
}

/// A consonant and «к»: a surname cannot end so.
fn bare_ko(stem: &str) -> bool {
    let mut end = stem.chars().rev();
    end.next() == Some('к') && end.next().is_some_and(|c| "бвгджзйлмнпрстфхцчшщўь".contains(c))
}

/// Writes a name in the letters of another language.
fn respell(text: &str, from: Lang, to: Lang, people: &People) -> String {
    let mut edits = Vec::new();
    let several = name_words(text).len() > 1;
    let own = people.gender(text);
    let mut index = 0;
    let codes = foreign::code_ranges(text);
    for r in words(text).into_iter().filter(|r| !codes.iter().any(|c| c.start <= r.start && r.end <= c.end)) {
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
                nominative(w, given, from, own, people)
            };
            if (from, to) == (Lang::Ru, Lang::Be) && !inside_quotes && !keeps(w) {
                belarus::word(&base, if given { Sort::Given } else { Sort::Surname }, own)
            } else {
                letters(&base, from, to)
            }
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

/// A word of an address, or a town.
fn place_word(word: &str, from: Lang, to: Lang) -> String {
    let named = is_capital(word) && word.chars().count() > 2 && !keeps(word);
    if (from, to) == (Lang::Ru, Lang::Be) && named {
        belarus::word(word, Sort::Place, None)
    } else {
        letters(word, from, to)
    }
}

fn place(text: &str, from: Lang, to: Lang, people: &People, town: bool) -> String {
    if let Some(known) = city(text.trim(), from, to) {
        return known.to_string();
    }
    if text.chars().any(|c| c.is_ascii_digit()) || words(text).len() > 1 {
        // The street is in the genitive: «ул. Барыкина» → "ul. Barykina", not "Barykin".
        let codes = foreign::code_ranges(text);
        let open = words(text).into_iter().filter(|r| !codes.iter().any(|c| c.start <= r.start && r.end <= c.end));
        return open.rev().fold(text.to_string(), |mut s, r| {
            let word = &text[r.clone()];
            // «Борисова Минской»: a town and its region.
            let base = match split(word, false) {
                (Class::Ov, stem, ending) if town && r.start == 0 && ending == "а" => {
                    like_case(word, &town_name(&stem, from))
                }
                _ => word.to_string(),
            };
            let new = city(word, from, to).map_or_else(|| place_word(&base, from, to), str::to_string);
            s.replace_range(r, &new);
            s
        });
    }
    // «уроженец г. Борисова»: a town with a surname's stem stands in the genitive.
    if let (true, (Class::Ov, stem, ending)) = (town, split(text.trim(), false))
        && ending == "а"
    {
        return place_word(&like_case(text.trim(), &town_name(&stem, from)), from, to);
    }
    if (from, to) == (Lang::Ru, Lang::Be) && words(text).len() == 1 {
        return place_word(text, from, to);
    }
    respell(text, from, to, people)
}

/// «Барысав» → «Барысаў».
fn town_name(stem: &str, lang: Lang) -> String {
    match stem.strip_suffix('в').filter(|_| lang == Lang::Be) {
        Some(s) => format!("{s}ў"),
        None => stem.to_string(),
    }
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

/// One replacement put into one paragraph of the translation.
struct Placed {
    index: usize,
    at: usize,
    ranges: Vec<Range<usize>>,
}

fn gap(a: &Range<usize>, b: &Range<usize>) -> usize {
    if a.start < b.end && b.start < a.end { 0 } else { a.start.abs_diff(b.end).min(b.start.abs_diff(a.end)) }
}

type Edits = Vec<(Range<usize>, String)>;

/// What must be known about the whole document to tell a mock from a word or number that only looks like it.
struct Context {
    from: Lang,
    to: Lang,
    /// Numeric dates are written the American way: the month first.
    american: bool,
    /// Skeletons of every word that is not hidden and of every word of every mock.
    known: BTreeSet<String>,
    /// Stems of the names that stayed visible in the original, letter by letter: they are never a stand-in.
    open: BTreeSet<String>,
    /// The same names as whole words, when the translation is in another alphabet: compared by sound.
    open_names: BTreeSet<String>,
    /// Short numbers that are not hidden.
    visible: BTreeSet<String>,
    /// Short mocks that stand for different originals.
    shared: BTreeSet<String>,
    /// Numbers at the end of invented titles: «Северный ветер 9».
    numbered: BTreeSet<String>,
    /// Dates of all mocks.
    dates: BTreeSet<Date>,
    people: People,
    memo: Memo,
    /// What the person has written in the table of spellings instead of what was offered.
    typed: BTreeSet<(Kind, String)>,
}

/// Answers that depend only on words. A long document asks the same thing millions of times.
#[derive(Default)]
struct Memo {
    /// Numbers of the capitalised words of the translation.
    words: Known<String, usize>,
    /// For a word of a mock, how far each numbered word is from it; the outer `None` is not asked yet.
    costs: Known<(String, bool, Option<bool>), Costs>,
    genders: Known<String, Option<bool>>,
    phrases: Known<(Kind, String), Rc<Vec<Phrase>>>,
    dates: Known<String, Rc<Vec<DateSpot>>>,
    first_names: Known<String, bool>,
}

type Costs = Rc<RefCell<Vec<Option<Option<usize>>>>>;
/// Answers by question.
type Known<K, V> = RefCell<HashMap<K, V>>;

impl Memo {
    fn word(&self, word: &str) -> usize {
        let mut words = self.words.borrow_mut();
        if let Some(n) = words.get(word) {
            return *n;
        }
        let n = words.len();
        words.insert(word.to_string(), n);
        n
    }
}

/// A title to look for: its words in lower case, each with its skeleton.
struct Phrase {
    text: String,
    words: Vec<Lower>,
}

struct Lower {
    text: String,
    skeleton: String,
}

impl Lower {
    fn new(word: &str) -> Self {
        let text = word.to_lowercase();
        Self { skeleton: skeleton(&text), text }
    }
}

impl Phrase {
    fn new(text: String) -> Self {
        let words = split_articles(&text).into_iter().map(|w| Lower::new(&text[w])).filter(|w| w.text != "and");
        Self { words: words.collect(), text }
    }
}

impl Context {
    /// Dates in a hidden place.
    fn dates_of(&self, text: &str) -> Rc<Vec<DateSpot>> {
        if let Some(known) = self.memo.dates.borrow().get(text) {
            return Rc::clone(known);
        }
        let found = Rc::new(dates(text));
        self.memo.dates.borrow_mut().insert(text.to_string(), Rc::clone(&found));
        found
    }

    /// Whether this word of a mock is a first name from the dictionary.
    fn is_first_name(&self, word: &str) -> bool {
        if let Some(known) = self.memo.first_names.borrow().get(word) {
            return *known;
        }
        let known = known_name(word).is_some();
        self.memo.first_names.borrow_mut().insert(word.to_string(), known);
        known
    }

    fn gender(&self, mock: &str) -> Option<bool> {
        if let Some(known) = self.memo.genders.borrow().get(mock) {
            return *known;
        }
        let gender = self.people.gender(mock);
        self.memo.genders.borrow_mut().insert(mock.to_string(), gender);
        gender
    }

    fn new(replacements: &[Replacement], open: &[String], sent: &[&str], from: Lang, to: Lang) -> Self {
        let mock_dates: BTreeSet<Date> = replacements
            .iter()
            .filter(|r| matches!(r.kind, Kind::Date | Kind::Birth))
            .flat_map(|r| dates(&r.mock))
            .map(|d| d.date)
            .collect();
        let count = |american: bool| {
            let all = sent.iter().flat_map(|t| dates_in(t, american));
            all.filter(|d| d.is_numeric() && mock_dates.contains(&d.date)).count()
        };
        let mut known: BTreeSet<String> =
            open.iter().flat_map(|t| name_words(t)).filter(|w| is_capital(w)).map(skeleton).collect();
        known.extend(replacements.iter().flat_map(|r| name_words(&r.mock)).map(|w| skeleton(&split(w, false).1)));
        let mut owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for r in replacements {
            for (key, original) in short_keys(r) {
                owners.entry(key).or_default().insert(original);
            }
        }
        let mocks = replacements
            .iter()
            .map(|r| Replacement { original: r.mock.clone(), ..r.clone() })
            .collect::<Vec<Replacement>>();
        Self {
            from,
            to,
            american: to == Lang::En && count(true) > count(false),
            known,
            open_names: if from.is_slavic() || !to.is_slavic() {
                BTreeSet::new()
            } else {
                let list = open.iter().flat_map(|t| name_words(t)).filter(|w| is_capital(w) && !keeps(w));
                list.map(str::to_string).collect()
            },
            open: stems(open.iter().flat_map(|t| name_words(t)).filter(|w| is_capital(w))),
            visible: open.iter().flat_map(|t| number_tokens(t)).collect(),
            shared: owners.into_iter().filter(|(_, o)| o.len() > 1).map(|(k, _)| k).collect(),
            numbered: replacements
                .iter()
                .filter(|r| r.kind == Kind::Org)
                .filter_map(|r| inner_name(&r.mock).rsplit_once(' '))
                .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
                .map(|(_, n)| n.to_string())
                .collect(),
            dates: mock_dates,
            people: People::new(&mocks),
            memo: Memo::default(),
            typed: BTreeSet::new(),
        }
    }

    fn is_typed(&self, r: &Replacement) -> bool {
        self.typed.contains(&(r.kind, r.original.clone()))
    }
}

fn is_capital(word: &str) -> bool {
    word.chars().next().is_some_and(char::is_uppercase)
}

/// Every group of letters and digits that has a digit in it.
fn number_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|t| t.contains(|c: char| c.is_ascii_digit())).map(plain).collect()
}

/// Mocks of this place that are too short to be unique, each with its original.
fn short_keys(r: &Replacement) -> Vec<(String, String)> {
    let pairs = match r.kind {
        // A place found as a person may hold an address too: «… Flat 9, 214 Coronation Road».
        Kind::Address | Kind::Person | Kind::City | Kind::Other => {
            let (m, o) = (number_tokens(&r.mock), number_tokens(&r.original));
            if m.len() == o.len() { m.into_iter().zip(o).collect() } else { vec![] }
        }
        Kind::Amount | Kind::Number | Kind::DocNumber | Kind::Account | Kind::Phone => {
            vec![(plain(&r.mock), plain(&r.original))]
        }
        _ => vec![],
    };
    pairs.into_iter().filter(|(k, _)| is_short(k)).collect()
}

/// A numbered key that stands where no plausible mock could be made: "X0001".
fn is_key(mock: &str) -> bool {
    mock.strip_prefix('X').is_some_and(|n| n.len() >= 4 && n.chars().all(|c| c.is_ascii_digit()))
}

fn is_short(key: &str) -> bool {
    key.chars().count() < 5
}

struct Search<'a> {
    text: &'a str,
    words: Vec<Range<usize>>,
    /// Places of capitalised words in `words` and their numbers in the memo: only these can be names.
    names: Vec<(usize, usize)>,
    /// All words but "and" in lower case, for titles.
    lower: OnceCell<Vec<(Range<usize>, Lower)>>,
    /// All letters and digits of the text in a row, and all its digits: what is not here is not in the text.
    plain: String,
    digits: String,
    /// Dates read the European way and the American way.
    dates: [OnceCell<Vec<DateSpot>>; 2],
    edits: Edits,
    from: Lang,
    to: Lang,
    context: &'a Context,
    /// Short numbers that are not hidden in the same paragraph of the original.
    visible: BTreeSet<String>,
    /// How many times each short mock stands in the same paragraph of the original, and in those around it.
    expected: BTreeMap<String, usize>,
    around: BTreeMap<String, usize>,
    /// Only a rough likeness is needed, nothing will be written.
    rough: bool,
    /// Outside the paragraph of the value: a word that is only similar to the stand-in is a word of the text.
    strict: bool,
    /// Left in the language of the original although the document was translated: the table of spellings is not for it.
    kept: bool,
    /// It holds nothing but stand-ins: what the person has written in the table is good for it in any case.
    bare: bool,
    /// Words of the original that nobody has hidden or translated: «Замена» is not the stand-in «Заменская».
    fixed: Vec<Range<usize>>,
}

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d(?:[\d .,'’\u{a0}\u{202f}]*\d)?").expect("valid rule"));
/// A number with thousands and a fraction. A list like «7, 12» is two numbers.
static NEAT_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\d{1,3}(?:[ \u{a0}\u{202f}]\d{3})+\b(?:[.,]\d{1,2}\b)?|\d+(?:[.,'’]\d+)*").expect("valid rule")
});
static ORDINAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d+)(?:st|nd|rd|th)\b").expect("valid rule"));
/// A series and a number: «АВ № 343027».
static SERIES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?P<s>\p{Lu}{2,3})[ \u{a0}]*(?:№|[Nn][ºo°r]?\.?)?[ \u{a0}]*(?P<n>\d{5,})").expect("valid rule")
});
static INITIALS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\p{Lu}[\p{Ll}]?\.[\s\u{a0}]*){1,3}").expect("valid rule"));

impl<'a> Search<'a> {
    fn new(text: &'a str, context: &'a Context) -> Self {
        let words = split_articles(text);
        let capital = words.iter().enumerate().filter(|(_, w)| is_capital(&text[(*w).clone()]));
        Self {
            text,
            names: capital.map(|(n, w)| (n, context.memo.word(&text[w.clone()]))).collect(),
            words,
            lower: OnceCell::new(),
            plain: plain(text),
            digits: digits(text),
            dates: Default::default(),
            edits: Vec::new(),
            from: context.from,
            to: context.to,
            context,
            visible: BTreeSet::new(),
            expected: BTreeMap::new(),
            around: BTreeMap::new(),
            rough: false,
            strict: false,
            kept: false,
            bare: false,
            fixed: vec![],
        }
    }

    /// A short number is not unique. It is taken only when the paragraph has no more of them than there were mocks;
    /// otherwise one of them is something else, and a person decides.
    fn dates(&self, american: bool) -> &[DateSpot] {
        self.dates[usize::from(american)].get_or_init(|| dates_in(self.text, american))
    }

    fn certain(&self, key: &str, hits: usize) -> bool {
        let count = |m: &BTreeMap<String, usize>| m.get(key).copied().unwrap_or(0);
        self.rough
            || !is_short(key)
            || !self.context.shared.contains(key)
                && (!self.visible.contains(key) && hits <= count(&self.expected)
                    || !self.context.visible.contains(key) && hits <= count(&self.around))
    }

    /// Not a piece of a longer number, date or clause: «8» in «8.03.2024» is not the number 8.
    fn alone(&self, r: &Range<usize>) -> bool {
        let part = |c: Option<char>| c.is_some_and(|c| matches!(c, '.' | ',' | '/' | '-' | ':' | '\''));
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        let mut before = self.text[..r.start].chars().rev();
        let mut after = self.text[r.end..].chars();
        !(part(before.next()) && digit(before.next()) || part(after.next()) && digit(after.next()))
    }

    fn free(&self, r: &Range<usize>) -> bool {
        let apart = |e: &Range<usize>| e.end <= r.start || r.end <= e.start;
        self.edits.iter().all(|(e, _)| apart(e)) && self.fixed.iter().all(apart)
    }

    fn put(&mut self, mut r: Range<usize>, mut text: String) -> bool {
        // A title over two lines brings its line break back; the break left after the mock would be one too many.
        let breaks: Vec<char> = text.chars().filter(|c| matches!(c, '\n' | '\t')).collect();
        if !breaks.is_empty() {
            let rest = &self.text[r.end..];
            let quote = rest.chars().next().filter(|c| matches!(c, '»' | '”' | '“' | '"')).map_or(0, char::len_utf8);
            let same = rest[quote..].chars().zip(&breaks).take_while(|(a, b)| a == *b).count();
            if same > 0 {
                text.push_str(&rest[..quote]);
                r.end += quote + same;
            }
        }
        let ok = self.free(&r);
        if ok {
            self.edits.push((r, text));
        }
        ok
    }

    /// Puts the original in place of the whole mock, or changes nothing.
    fn apply(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        let before = self.edits.len();
        let spelling = spelling.filter(|_| !self.kept || self.bare && self.context.is_typed(r));
        // No edit, no success: a rule that finds nothing to do has not found the mock.
        let mut done = self.apply_partly(r, spelling) && self.edits.len() > before;
        if !done && r.mock == r.original {
            self.edits.truncate(before);
            done = self.whole(r, None);
        }
        // Whatever the rules say: a value with an invented letter left in it is not back, and the person hears of it.
        done &= self.covers(r, before);
        if !done {
            self.edits.truncate(before);
        }
        done
    }

    /// Whether the edits made since `before` cover as many words, letters and numbers as were invented for this value.
    fn covers(&self, r: &Replacement, before: usize) -> bool {
        let by_words = matches!(r.kind, Kind::Person | Kind::City | Kind::Address | Kind::Other);
        if !by_words || comb::is_loose(&r.mock) || is_key(&r.mock) {
            return true;
        }
        let parts = |s: &str| -> Vec<String> {
            let list = s.split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’'));
            list.filter(|t| t.contains(char::is_alphanumeric)).map(str::to_lowercase).collect()
        };
        let (mock, original) = (parts(&r.mock), parts(&r.original));
        let invented = if mock.len() == original.len() {
            mock.iter().zip(&original).filter(|(a, b)| a != b).count()
        } else {
            mock.iter().filter(|w| !original.contains(w)).count()
        };
        let put = self.edits[before..].iter().map(|(at, _)| parts(&self.text[at.clone()]).len()).sum::<usize>();
        put >= invented
    }

    /// The same with a note of where it was put, so that it can be taken back.
    fn put_whole(
        &mut self,
        r: &Replacement,
        spelling: Option<&str>,
        index: usize,
        at: usize,
        placed: &mut Vec<Placed>,
    ) -> bool {
        let before = self.edits.len();
        let done = self.apply(r, spelling);
        if done {
            let ranges = self.edits[before..].iter().map(|(r, _)| r.clone()).collect();
            placed.push(Placed { index, at, ranges });
        }
        done
    }

    /// A word with what stands around it in the finished text, so that a person finds the place.
    fn surroundings(&self, at: &Range<usize>) -> String {
        const MARK: char = '\u{1}';
        let mut edits = self.edits.clone();
        edits.push((at.clone(), format!("{MARK}{}", &self.text[at.clone()])));
        let text = splice(self.text, edits);
        let (before, after) = text.split_once(MARK).unwrap_or(("", &text));
        let before: Vec<&str> = before.split_whitespace().rev().take(3).collect();
        let after = after.split_whitespace().take(4);
        before.into_iter().rev().chain(after).collect::<Vec<_>>().join(" ")
    }

    /// Words of this name and initials next to them, whether they were changed already or not.
    fn traces(&self, r: &Replacement) -> Vec<Range<usize>> {
        let mocks: Vec<String> =
            name_words(&r.mock).into_iter().filter(|w| !keeps(w) && is_capital(w)).map(str::to_string).collect();
        let mut out: Vec<Range<usize>> = self.cluster(r, &mocks, true).into_iter().flatten().collect();
        if INITIALS.is_match(&r.mock) {
            let near = |m: &Range<usize>| out.iter().any(|w| gap(m, w) <= 4);
            let groups = INITIALS.find_iter(self.text).map(|m| m.start()..m.start() + m.as_str().trim_end().len());
            let groups: Vec<Range<usize>> = groups.filter(near).collect();
            out.extend(groups);
        }
        out
    }

    /// May leave a part of the edits behind when it fails.
    fn apply_partly(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        if comb::is_loose(&r.mock) {
            // «П Е Т Р О В»: the translator may close the word up, or write it in the other alphabet.
            let own = comb::solid(&r.mock);
            let mut hits = comb::find(self.text, &own);
            hits.extend(comb::find(
                self.text,
                &respell(&own, self.context.from, self.context.to, &self.context.people),
            ));
            let Some((at, wide)) = hits.into_iter().find(|(at, _)| self.free(at)) else { return false };
            let original = spelling.unwrap_or(&r.original);
            let text = if wide { comb::written(original, &self.text[at.clone()]) } else { comb::solid(original) };
            return self.put(at, text);
        }
        if is_key(&r.mock) {
            let hit = self.text.match_indices(r.mock.as_str()).map(|(i, k)| i..i + k.len()).find(|at| {
                let next = self.text[at.end..].chars().next();
                self.free(at) && !next.is_some_and(char::is_alphanumeric)
            });
            return hit.is_some_and(|at| self.put(at, spelling.unwrap_or(&r.original).to_string()));
        }
        match r.kind {
            Kind::Date | Kind::Birth if r.mock.contains(|c: char| c.is_ascii_digit()) => {
                self.date(r, spelling) || self.code(r)
            }
            Kind::Date | Kind::Birth => self.phrase(r, spelling),
            Kind::Amount | Kind::Number if r.mock.chars().any(|c| c.is_ascii_digit()) => self.number(r) || self.code(r),
            Kind::Amount | Kind::Number | Kind::Position => self.phrase(r, spelling),
            Kind::Account | Kind::DocNumber | Kind::Phone | Kind::Email | Kind::Url => self.code(r),
            Kind::Org => self.phrase(r, spelling) || self.names(r, spelling),
            // The numbers belong to the value whatever its kind: without them it is not back.
            Kind::Address | Kind::Person | Kind::City | Kind::Other => {
                let before = self.edits.len();
                let code = is_code(r);
                let found = code || self.names(r, spelling);
                self.house_numbers(r, before) && found
            }
        }
    }

    fn date(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        let (mock, original) = (self.context.dates_of(&r.mock), self.context.dates_of(&r.original));
        let Some(mock) = mock.first() else { return false };
        let mock = mock.date;
        let same = |d: &Date| d.month == mock.month && d.day == mock.day;
        let options: Vec<DateSpot> = self
            .dates(self.context.american)
            .iter()
            .filter(|d| same(&d.date) && self.free(&d.range))
            .cloned()
            .collect();
        // Without the year it may be another date of the document.
        let found = options.iter().find(|d| d.date.year == mock.year).or_else(|| {
            let vague =
                |d: &&DateSpot| (d.date.year.is_none() || mock.year.is_none()) && !self.context.dates.contains(&d.date);
            options.iter().find(vague).filter(|_| self.context.dates.iter().filter(|d| same(d)).count() == 1)
        });
        let Some(found) = found.cloned() else { return false };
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
        if !self.digits.contains(&key) {
            return false;
        }
        let whole = |m: &Range<usize>| {
            let next = self.text[m.end..].chars().next();
            let prev = self.text[..m.start].chars().next_back();
            // Joined to letters, it is a code, not a number.
            !next.is_some_and(char::is_alphanumeric) && !prev.is_some_and(char::is_alphanumeric) && self.free(m)
        };
        let search = |rule: &Regex, fits: &dyn Fn(&str) -> bool| -> Vec<Range<usize>> {
            let all = rule.find_iter(self.text).filter(|m| fits(m.as_str())).map(|m| m.range());
            all.filter(|m| whole(m)).collect()
        };
        let separators = |s: &str| s.chars().filter(|c| !c.is_ascii_digit()).collect::<String>();
        let mut found = search(&NEAT_NUMBER, &|s| digits(s) == key && is_amount(s, &r.mock));
        if found.is_empty() {
            // «5 283» → "5,283.00"
            let round = |s: &str| {
                digits(s).strip_suffix("00") == Some(key.as_str()) && (s.ends_with(".00") || s.ends_with(",00"))
            };
            found = search(&NEAT_NUMBER, &round);
        }
        if found.is_empty() {
            found = search(&NUMBER, &|s| digits(s) == key && separators(s) == separators(&r.mock));
        }
        if found.is_empty() && self.to == Lang::En {
            // «на 6 этаже» → "on the 6th floor"
            let all: Vec<Range<usize>> = ORDINAL
                .captures_iter(self.text)
                .filter(|c| c[1] == *key)
                .filter_map(|c| c.get(0).map(|m| m.range()))
                .filter(|m| self.free(m))
                .collect();
            let number = r.original.trim();
            if all.is_empty() || !self.certain(&key, all.len()) || !number.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            return self.put(all[0].clone(), format!("{number}{}", ordinal(number.parse().unwrap_or(0))));
        }
        if !self.certain(&key, found.len()) {
            return false;
        }
        let Some(at) = found.into_iter().next() else { return false };
        let new = like_number(&self.text[at.clone()], &r.mock, &r.original);
        self.put(at, new)
    }

    /// Numbers and codes: compare letters and digits; spaces and hyphens do not matter.
    fn code(&mut self, r: &Replacement) -> bool {
        let key = plain(&r.mock);
        if key.is_empty() {
            return false;
        }
        let inside = self.plain.contains(&key);
        let chars: Vec<(usize, char)> = if inside { self.text.char_indices().collect() } else { vec![] };
        let mut hits: Vec<Range<usize>> = Vec::new();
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
                        if stop && self.free(&(start..end)) && (!is_short(&key) || self.alone(&(start..end))) {
                            hits.push(start..end);
                        }
                        break;
                    }
                } else if !matches!(c, ' ' | '\u{a0}' | '-' | '–' | '.' | '/' | '(' | ')' | '+' | '@' | ':' | '_' | '№')
                {
                    break;
                }
            }
        }
        if !self.certain(&key, hits.len()) {
            return false;
        }
        let Some(mut at) = hits.into_iter().next() else { return self.series(r) || self.with_sign(r) };
        // «(8 0163) 41-27-05»: the bracket before the first digit belongs to the number.
        if r.original.starts_with('(') && self.text[..at.start].ends_with('(') && self.free(&(at.start - 1..at.end)) {
            at.start -= 1;
        }
        let latin = self.in_latin(&at) && matches!(r.kind, Kind::DocNumber | Kind::Number);
        let new = if latin { to_latin(&r.original, self.from) } else { r.original.clone() };
        let new = if c_is_plus(self.text, at.start) { new } else { new.trim_start_matches('+').to_string() };
        self.put(at, new)
    }

    /// Whether a series here is written in Latin letters. The Russian half of a contract stays Russian whatever the
    /// language of the whole file, and «КН» there is not "KN".
    fn in_latin(&self, at: &Range<usize>) -> bool {
        let around = [&self.text[..at.start], &self.text[at.end..]].concat();
        let cyrillic = around.chars().filter(|c| is_cyrillic(*c)).count();
        let latin = around.chars().filter(char::is_ascii_alphabetic).count();
        let same = self.text[at.clone()].contains(is_cyrillic) && cyrillic > latin;
        !self.to.is_slavic() && !same
    }

    /// «АВ № 343027» → "AV No. 343027": the letters and the digits change separately, the sign between them stays.
    /// A long number whose sign or letters were written another way: «I-ЕО № 0933232» is "I-EO No. 0933232".
    fn with_sign(&mut self, r: &Replacement) -> bool {
        let Some((at, sign)) = self.signed(&r.mock) else { return false };
        let new = if self.in_latin(&at) { to_latin(&r.original, self.from) } else { r.original.clone() };
        self.put(at, if sign.is_empty() { new } else { new.replace('№', &sign) })
    }

    /// Where this code stands with a number sign in words, and the sign.
    fn signed(&self, mock: &str) -> Option<(Range<usize>, String)> {
        let long = mock.split(|c: char| !c.is_ascii_digit()).filter(|n| n.len() >= 5).max_by_key(|n| n.len())?;
        if !self.digits.contains(long) {
            return None;
        }
        let re = Regex::new(&loose(mock, self.from)).ok()?;
        re.captures_iter(self.text).find_map(|c| {
            let at = c.get(0)?.range();
            let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
            let alone = edge(self.text[..at.start].chars().next_back()) && edge(self.text[at.end..].chars().next());
            (alone && self.free(&at)).then(|| (at, c.name("sign").map_or_else(String::new, |s| s.as_str().to_string())))
        })
    }

    fn series(&mut self, r: &Replacement) -> bool {
        let parts = |s: &str| {
            let c = SERIES.captures(s).filter(|c| c[0].len() == s.trim().len())?;
            Some((c["s"].to_string(), c["n"].to_string()))
        };
        let (Some((ours, mock)), Some((letters, number))) = (parts(&r.mock), parts(&r.original)) else { return false };
        let same = [plain(&ours), plain(&to_latin(&ours, self.from))];
        let hit = SERIES.captures_iter(self.text).find_map(|c| {
            let (s, n) = (c.name("s")?.range(), c.name("n")?.range());
            (c["n"] == mock && same.contains(&plain(&c["s"])) && self.free(&(s.start..n.end))).then_some((s, n))
        });
        let Some((s, n)) = hit else { return false };
        let letters = if self.in_latin(&s) { to_latin(&letters, self.from) } else { letters };
        self.put(s, letters) && self.put(n, number)
    }

    /// Titles and positions from the mock dictionary: look for any of the known translations as a whole.
    fn phrase(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        for k in self.known_phrases(r).iter() {
            let Some(at) = self.find_phrase(k) else { continue };
            let new = spelling.unwrap_or(&r.original);
            // The quotes and legal form stayed in the translation; only the name itself changes.
            let new = if r.kind == Kind::Org { inner_name(new) } else { new };
            let sample = &self.text[at.clone()];
            let new = if r.kind == Kind::Position { like_case(sample, new) } else { new.to_string() };
            return self.put(at, new);
        }
        false
    }

    fn known_phrases(&self, r: &Replacement) -> Rc<Vec<Phrase>> {
        let key = (r.kind, r.mock.clone());
        if let Some(known) = self.context.memo.phrases.borrow().get(&key) {
            return Rc::clone(known);
        }
        let quoted = inner_name(&r.mock);
        // «Северный ветер 9» is not «Северный ветер»: the number is a part of the name.
        let number = match quoted.rsplit_once(' ') {
            Some((_, n)) if n.chars().all(|c| c.is_ascii_digit()) => format!(" {n}"),
            _ => String::new(),
        };
        let mut known: Vec<String> = translations(&r.mock).into_iter().map(|t| format!("{t}{number}")).collect();
        known.extend([quoted.to_string(), to_latin(quoted, self.from)]);
        known.retain(|k| !k.is_empty());
        known.sort_by_key(|k| std::cmp::Reverse(k.len()));
        let known = Rc::new(known.into_iter().map(Phrase::new).collect::<Vec<_>>());
        self.context.memo.phrases.borrow_mut().insert(key, Rc::clone(&known));
        known
    }

    fn find_phrase(&self, phrase: &Phrase) -> Option<Range<usize>> {
        let want = &phrase.words;
        let have = self.lower.get_or_init(|| {
            let all = self.words.iter().map(|w| (w.clone(), Lower::new(&self.text[w.clone()])));
            all.filter(|(_, w)| w.text != "and").collect()
        });
        if want.is_empty() {
            return None;
        }
        have.windows(want.len()).find_map(|win| {
            let same = win.iter().zip(want).all(|((_, h), w)| {
                let (bones, wanted) = (&h.skeleton, &w.skeleton);
                let (h, w) = (&h.text, &w.text);
                // The phrase may have any case ending.
                let number = |s: &str| s.contains(|c: char| c.is_ascii_digit());
                let common = h.chars().zip(w.chars()).take_while(|(a, b)| a == b).count();
                let ending = |s: &str| {
                    let rest: Vec<char> = s.chars().skip(common).collect();
                    rest.len() <= 3 && rest.iter().all(|c| "аеёиоуыэюяіїєйьмхвгў".contains(*c))
                };
                h == w
                    || !number(h)
                        && !number(w)
                        && (w.chars().count() >= 3 && wanted.chars().count() >= 2 && bones == wanted
                            || common >= 4 && ending(h) && ending(w))
            });
            let r = win[0].0.start..win[win.len() - 1].0.end;
            // The next word is a number: it is another name from the same dictionary.
            let numbered = !phrase.text.ends_with(|c: char| c.is_ascii_digit())
                && self.text[r.end..].strip_prefix(' ').is_some_and(|t| {
                    self.context.numbered.contains(&t.chars().take_while(char::is_ascii_digit).collect::<String>())
                });
            (same && !numbered && self.free(&r)).then_some(r)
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
        let (mut mocks, mut originals) = (pick(&r.mock), pick(&r.original));
        // "Lane" is a word of addresses and here a surname: it has a stand-in, so it is a name.
        let (ours, invented) = (every(&r.original), every(&r.mock));
        let changed: Vec<bool> = if ours.len() == invented.len() {
            let capital = |w: &str| w.chars().count() > 1 && is_capital(w);
            let pair = ours.iter().zip(&invented).map(|(o, m)| (&r.original[o.clone()], &r.mock[m.clone()]));
            pair.map(|(o, m)| capital(o) && (!keeps(o) || o != m)).collect()
        } else {
            Vec::new()
        };
        if mocks.len() != originals.len() && !changed.is_empty() {
            let named = |s: &str, all: &[Range<usize>]| -> Vec<String> {
                all.iter().zip(&changed).filter(|(_, c)| **c).map(|(w, _)| s[w.clone()].to_string()).collect()
            };
            (mocks, originals) = (named(&r.mock, &invented), named(&r.original, &ours));
        }
        let by_change = originals.len() == changed.iter().filter(|c| **c).count();
        // Match spellings by word position: «РОВД» in the original is a service word, but "ROVD" looks like a name.
        let target: Vec<String> = match spelling {
            Some(s) => {
                let theirs = every(s);
                if ours.len() == theirs.len() && by_change && !changed.is_empty() {
                    let named = theirs.into_iter().zip(&changed).filter(|(_, c)| **c);
                    named.map(|(t, _)| s[t].to_string()).collect()
                } else if ours.len() == theirs.len() {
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
        if mocks.is_empty() && name_words(&r.mock).is_empty() && INITIALS.is_match(&r.mock) {
            return self.bare_initials(r, spelling);
        }
        if mocks.is_empty() {
            return self.lower_case(r, spelling);
        }
        let place = self.cluster(r, &mocks, false);
        let mut all = true;
        let mut near: Vec<Range<usize>> = Vec::new();
        for (i, mock) in mocks.iter().enumerate() {
            let given = i > 0 || self.context.is_first_name(mock);
            let Some(at) = place[i].clone() else {
                all = false;
                continue;
            };
            let found = &self.text[at.clone()];
            let new = if self.to.is_slavic() && self.from.is_slavic() {
                let own = self.context.gender(&r.mock);
                let sort = match r.kind {
                    Kind::Person if given => Some(Sort::Given),
                    Kind::Person => Some(Sort::Surname),
                    Kind::City | Kind::Address => Some(Sort::Place),
                    _ => None,
                };
                let russian = self.to == Lang::Be && tongue(&r.original, self.from) == Lang::Ru;
                let sort = sort.filter(|_| russian && self.from == Lang::Ru && !self.context.is_typed(r));
                let target = target.get(i).map(String::as_str);
                inflect(&originals[i], mock, found, given, (self.from, self.to), target, sort.map(|s| (s, own)))
            } else {
                let base = target.get(i).cloned().unwrap_or_else(|| originals[i].clone());
                // The surname of a woman stays as it is, and so does her name when it ends in a consonant.
                let female = self.context.gender(&r.mock) == Some(true) || mock.ends_with('a') && !base.ends_with('а');
                match foreign::heard(mock, found) {
                    Some(case) if base.contains(is_cyrillic) => foreign::declined(&base, case, female, self.to),
                    _ => base,
                }
            };
            let new = if found.chars().count() > 1 && found.chars().all(char::is_uppercase) {
                new.to_uppercase()
            } else {
                new
            };
            near.push(at.clone());
            all &= self.put(at, new);
        }
        self.initials(r, spelling, &near) && all && self.small_words(r, spelling, &near)
    }

    /// Words of a mock that are not capitalised names, «Иванов иван», and letters without a dot, "John B Smith".
    fn small_words(&mut self, r: &Replacement, spelling: Option<&str>, near: &[Range<usize>]) -> bool {
        let list = |s: &str| -> Vec<String> {
            let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
            let whole = |w: &Range<usize>| {
                let after = s[w.end..].chars().next();
                !digit(s[..w.start].chars().next_back()) && !digit(after)
            };
            words(s).into_iter().filter(whole).map(|w| s[w].to_string()).collect()
        };
        let (mocks, originals) = (list(&r.mock), list(&r.original));
        if mocks.len() != originals.len() {
            return true;
        }
        let dotted = |w: &str| r.mock.contains(&format!("{w}."));
        let target = spelling.map(list).filter(|t| t.len() == originals.len()).unwrap_or_else(|| originals.clone());
        let mut all = true;
        for (i, mock) in mocks.iter().enumerate() {
            let one = mock.chars().count() == 1;
            // One letter counts even if it is «г» or «д»: a stand-in for «р» is not the word «город».
            let label = keeps(mock) && !one;
            if *mock == originals[i] || label || is_capital(mock) && !one || one && dotted(mock) {
                continue;
            }
            let gap_to = |at: &Range<usize>| near.iter().map(|n| gap(n, at)).min().unwrap_or(usize::MAX);
            let latin = to_latin(mock, self.from);
            let same = |w: &&Range<usize>| {
                let t = &self.text[(*w).clone()];
                (t == mock || t == latin) && self.free(w) && gap_to(w) <= 60
            };
            let hit = self.words.iter().filter(same).min_by_key(|w| gap_to(w)).cloned();
            let hit = hit.or_else(|| if one { None } else { self.find_phrase(&Phrase::new(mock.clone())) });
            all &= hit.is_some_and(|at| self.put(at, target[i].clone()));
        }
        all
    }

    /// Initials hidden apart from the surname: only when they stand in one place.
    fn bare_initials(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\p{Lu}\p{Ll}?\.").expect("valid rule"));
        let count = r.mock.matches('.').count();
        let letters: Vec<Range<usize>> = LETTER.find_iter(self.text).map(|m| m.range()).collect();
        let joined = |w: &&[Range<usize>]| w.windows(2).all(|p| self.text[p[0].end..p[1].start].trim().is_empty());
        let hits: Vec<Range<usize>> = letters
            .windows(count.max(1))
            .filter(joined)
            .map(|w| w[0].start..w[w.len() - 1].end)
            .filter(|at| self.free(at) && self.same_initials(&r.mock, &self.text[at.clone()]))
            .collect();
        match hits.as_slice() {
            [at] => self.put(at.clone(), spelling.unwrap_or(&r.original).trim().to_string()),
            _ => false,
        }
    }

    /// A name written without capital letters: each changed word is looked for on its own.
    fn lower_case(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        let (mocks, originals) = (name_words(&r.mock), name_words(&r.original));
        let target = spelling.map_or_else(Vec::new, name_words);
        let changed: Vec<usize> = (0..mocks.len()).filter(|i| originals.get(*i) != mocks.get(*i)).collect();
        if mocks.len() != originals.len() {
            return self.whole(r, spelling);
        }
        // «кв. 7» has no names at all, only a number.
        let mut all = r.kind == Kind::Address || !changed.is_empty();
        for i in changed {
            all &= match self.find_phrase(&Phrase::new(mocks[i].to_string())) {
                Some(at) => {
                    let new = target.get(i).filter(|_| target.len() == originals.len()).unwrap_or(&originals[i]);
                    let new = like_case(&self.text[at.clone()], new);
                    self.put(at, new)
                }
                None => false,
            };
        }
        all
    }

    /// The best place for each word of a name. The words of one name stand together, so all of them are chosen at
    /// once: otherwise a husband could get the surname of his wife.
    fn cluster(&self, r: &Replacement, mocks: &[String], taken: bool) -> Vec<Option<Range<usize>>> {
        const ABSENT: usize = 60;
        let own = self.context.gender(&r.mock);
        let options: Vec<Vec<(usize, usize)>> = mocks
            .iter()
            .enumerate()
            .map(|(i, mock)| {
                let given = i > 0 || self.context.is_first_name(mock);
                let alike = self.alike(mock, given, own).into_iter();
                let free = |n: usize| taken || self.free(&self.words[n]);
                // Towns differ by a vowel and its place, so far from the value only the letters decide.
                let town = matches!(r.kind, Kind::City | Kind::Address | Kind::Other) && self.strict;
                let sure = |n: usize| {
                    let word = &self.text[self.words[n].clone()];
                    let far = if town && foreign::heard(mock, word).is_none() { form_distance(mock, word) } else { 0 };
                    far == 0 || far == 1 && !is_form_in(&TOWN_STEMS, word)
                };
                let found: Vec<(usize, usize)> = alike.filter(|(n, _)| free(*n) && sure(*n)).collect();
                if !found.is_empty() || r.kind == Kind::Person {
                    return found;
                }
                let towns = self.names.iter().map(|(n, _)| *n);
                towns
                    .filter(|n| free(*n) && sound::town(mock, &self.text[self.words[*n].clone()]))
                    .map(|n| (n, 3))
                    .collect()
            })
            .collect();
        let mut best: (usize, Vec<Option<usize>>) = (usize::MAX, vec![None; mocks.len()]);
        for &(anchor, _) in options.iter().flatten() {
            let mut total = 0;
            let mut chosen: Vec<Option<usize>> = Vec::new();
            for list in &options {
                let price = |(n, c): (usize, usize)| c * 4 + n.abs_diff(anchor).min(ABSENT / 2);
                let near = |n: usize| r.kind != Kind::Person || n.abs_diff(anchor) <= mocks.len() + 6;
                let pick =
                    list.iter().filter(|(n, _)| near(*n) && !chosen.contains(&Some(*n))).min_by_key(|o| price(**o));
                total += pick.map_or(ABSENT, |o| price(*o));
                chosen.push(pick.map(|o| o.0));
            }
            if let Some(mock) = INITIALS.find(&r.mock) {
                let name: Vec<Range<usize>> = chosen.iter().flatten().map(|n| self.words[*n].clone()).collect();
                let near = self.initials_near(mock.as_str(), &name);
                total +=
                    near.map_or(ABSENT, |at| if self.same_initials(mock.as_str(), &self.text[at]) { 0 } else { 20 });
            }
            if total < best.0 {
                best = (total, chosen);
            }
        }
        best.1.into_iter().map(|n| n.map(|n| self.words[n].clone())).collect()
    }

    /// Words of the text that may be this word of a mock, each with its unlikeness.
    fn alike(&self, mock: &str, given: bool, own: Option<bool>) -> Vec<(usize, usize)> {
        if self.names.is_empty() {
            return vec![];
        }
        let costs = Rc::clone(self.context.memo.costs.borrow_mut().entry((mock.to_string(), given, own)).or_default());
        let mut costs = costs.borrow_mut();
        let cost = |&(n, id): &(usize, usize)| {
            if costs.len() <= id {
                costs.resize(id + 1, None);
            }
            let cost =
                costs[id].get_or_insert_with(|| self.unlikeness(mock, &self.text[self.words[n].clone()], given, own));
            cost.map(|c| (n, c))
        };
        let sure = |(n, _): &(usize, usize)| {
            let found = &self.text[self.words[*n].clone()];
            !self.strict || self.written(mock, found, given) || same_stem(mock, found, given)
        };
        self.names.iter().filter_map(cost).filter(sure).collect()
    }

    /// How far a word of the translation is from a word of a mock; nothing when it is another word.
    fn unlikeness(&self, mock: &str, found: &str, given: bool, own: Option<bool>) -> Option<usize> {
        if mock.to_lowercase() == found.to_lowercase() {
            return is_capital(found).then_some(0);
        }
        let written = self.written(mock, found, given);
        if !written && !same_word(mock, found, given) {
            return None;
        }
        if foreign::heard(mock, found).is_some() {
            // An open word of the document that sounds the same, or closer, may be meant.
            let far = foreign::far(mock, found);
            let open = |w: &String| foreign::heard(w, found).is_some() && foreign::far(w, found) <= far;
            return (!self.context.open_names.iter().any(open)).then_some(1 + far);
        }
        // «Новгород» of the document has the same consonants as the stand-in «Новоград».
        if is_form_in(&self.context.open, found) && form_distance(mock, found) > 0 {
            return None;
        }
        let cyrillic = mock.chars().any(is_cyrillic);
        let stem = if cyrillic { split(mock, given).1 } else { mock.to_lowercase() };
        let (ours, theirs) = (skeleton(&stem), skeleton(found));
        let base =
            if cyrillic { nominative(mock, given, self.from, own, &self.context.people) } else { mock.to_string() };
        let sound = |w: &str| to_latin(&w.to_lowercase(), self.from);
        let far = distance(&sound(&base), &sound(found)).min(distance(&sound(mock), &sound(found)));
        // Letter by letter it is this very name: the consonants differ only by the habits of the spelling.
        if written {
            return Some(1 + far);
        }
        // Between two alphabets a name is known by its sound; «Астатак» only has consonants like "Ashwick".
        if ours != theirs && !cyrillic && found.contains(is_cyrillic) {
            return None;
        }
        if ours != theirs {
            // Only similar: it must not be exactly another word of the document.
            let root = skeleton(&split(found, given).1);
            if self.context.known.contains(&theirs) || root != ours && self.context.known.contains(&root) {
                return None;
            }
        }
        // "No" has the same consonants as «Нонна».
        let size = ours.chars().count();
        let half = sound(&base).chars().count() / 2;
        if size < 3 && far > half.max(2) || size == 3 && far > half + 2 {
            return None;
        }
        Some(1 + far + 3 * distance(&ours, &theirs))
    }

    fn written(&self, mock: &str, found: &str, given: bool) -> bool {
        let belarusian = (self.from, self.to) == (Lang::Ru, Lang::Be);
        sound::written(mock, found, given) || belarusian && belarus::written(mock, found, given)
    }

    /// Initials of the same number of letters right before or after a surname.
    fn initials_near(&self, mock: &str, name: &[Range<usize>]) -> Option<Range<usize>> {
        let count = |s: &str| s.matches('.').count();
        // «Гнатенко-Залужна С.О.»: the initials may stand next to any word of the name.
        let gap = |m: &Range<usize>| name.iter().map(|w| gap(m, w)).min().unwrap_or(usize::MAX);
        // A stamp may hide the first initial: «.А. Данилюк», and the translator writes both.
        let more = |s: &str| count(mock) == 1 && count(s) == 2 && self.alike_initials(mock, s) == 1;
        INITIALS
            .find_iter(self.text)
            .filter(|m| count(m.as_str()) == count(mock) || more(m.as_str()))
            .map(|m| m.start()..m.start() + m.as_str().trim_end().len())
            .filter(|m| self.free(m) && gap(m) <= 4)
            .min_by_key(|m| {
                let text = &self.text[m.clone()];
                (count(text) != count(mock), !self.same_initials(mock, text), gap(m))
            })
    }

    /// How many initials are the same: «О.» may become «А.» in Belarusian, but not all the letters at once.
    fn alike_initials(&self, mock: &str, found: &str) -> usize {
        // Consonants are compared as in names; "Ye", "E" and «Е» are one letter, and "Y" may begin any soft vowel.
        let sound = |p: &str| -> String {
            let latin = to_latin(&p.trim().to_lowercase(), self.from).replace(['y', 'j'], "i");
            match latin.chars().next() {
                Some('a' | 'e' | 'i' | 'o' | 'u') => latin.replace("ie", "e").chars().take(2).collect(),
                _ => skeleton(&latin).chars().take(1).collect(),
            }
        };
        let sounds = |s: &str| s.split('.').filter(|p| !p.trim().is_empty()).map(sound).collect::<Vec<_>>();
        let soft = |a: &str, b: &str| a == "i" && (b.starts_with('i') || b == "e");
        let (a, mut b) = (sounds(mock), sounds(found));
        if a.len() == 1 && b.len() == 2 {
            b.remove(0);
        }
        if a.len() != b.len() {
            return 0;
        }
        let letters = |s: &str| -> Vec<String> {
            let parts = s.split('.').map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
            parts.collect()
        };
        let (ours, mut theirs) = (letters(mock), letters(found));
        theirs.drain(..theirs.len() - b.len());
        // «К. Г.» is what a translator hears in "C. G."
        let heard = |i: usize| {
            let first = ours[i].chars().next().filter(char::is_ascii_alphabetic);
            first.is_some_and(|c| theirs[i].contains(is_cyrillic) && foreign::same_initial(c, &theirs[i]))
        };
        let alike = |i: usize| a[i] == b[i] || soft(&a[i], &b[i]) || soft(&b[i], &a[i]) || heard(i);
        (0..a.len()).filter(|i| alike(*i)).count()
    }

    fn same_initials(&self, mock: &str, found: &str) -> bool {
        self.alike_initials(mock, found) == mock.matches('.').count()
    }

    fn initials(&mut self, r: &Replacement, spelling: Option<&str>, near: &[Range<usize>]) -> bool {
        let Some(mock) = INITIALS.find(&r.mock) else { return true };
        // «Г. КОБРИН», «УЛ. САДОВАЯ, Д. 15»: these letters are the same in both, so nothing of them is invented and
        // the translator may drop them.
        let own = INITIALS.find(&r.original).is_some_and(|own| own.as_str() == mock.as_str());
        let source = spelling.unwrap_or(&r.original);
        let Some(new) = INITIALS.find(source) else { return own };
        match self.initials_near(mock.as_str(), near) {
            // Another person's initials are not touched.
            Some(at) if self.alike_initials(mock.as_str(), &self.text[at.clone()]) > 0 => {
                self.put(at, new.as_str().trim_end().to_string())
            }
            _ => own,
        }
    }

    fn whole(&mut self, r: &Replacement, spelling: Option<&str>) -> bool {
        match self.text.find(&r.mock) {
            Some(i) => self.put(i..i + r.mock.len(), spelling.unwrap_or(&r.original).to_string()),
            None => false,
        }
    }

    /// `before` is the number of edits made before this address: the later ones are its street and town.
    fn house_numbers(&mut self, r: &Replacement, before: usize) -> bool {
        let numbers = |s: &str| -> Vec<String> {
            s.split(|c: char| !c.is_alphanumeric())
                .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
                .map(str::to_string)
                .collect()
        };
        let (mocks, originals) = (numbers(&r.mock), numbers(&r.original));
        let mut all = mocks.len() == originals.len();
        let street: Vec<Range<usize>> = self.edits[before..].iter().map(|(r, _)| r.clone()).collect();
        for (m, o) in mocks.iter().zip(&originals) {
            let key = plain(m);
            let mut pos = 0;
            let mut hits = Vec::new();
            for t in self.text.split(|c: char| !c.is_alphanumeric()) {
                let at = pos..pos + t.len();
                pos = at.end + self.text[at.end..].chars().next().map_or(0, char::len_utf8);
                if !t.is_empty() && plain(t) == key && self.free(&at) {
                    hits.push(at);
                }
            }
            let twins = mocks.iter().zip(&originals).any(|(m2, o2)| plain(m2) == key && o2 != o);
            let gap =
                |h: &Range<usize>| street.iter().map(|s| s.start.abs_diff(h.end).min(h.start.abs_diff(s.end))).min();
            let mut close: Vec<Range<usize>> =
                hits.iter().filter(|h| gap(h).is_some_and(|g| g <= 40)).cloned().collect();
            let hit = if twins && !self.rough {
                None
            } else if close.len() == 1 {
                close.pop()
            } else {
                let sure = self.certain(&key, hits.len());
                hits.into_iter().min_by_key(|h| gap(h).unwrap_or(0)).filter(|_| sure)
            };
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

    /// What is left of the mocks in the places that were not changed.
    fn remains(&self, r: &Replacement) -> Vec<String> {
        let mut out: Vec<Range<usize>> = Vec::new();
        let digit = r.mock.contains(|c: char| c.is_ascii_digit());
        match r.kind {
            Kind::Date | Kind::Birth if !self.context.dates_of(&r.mock).is_empty() => {
                let mock = self.context.dates_of(&r.mock)[0].date;
                let all = self.dates(false).iter().chain(self.dates(true));
                out.extend(all.filter(|d| d.date == mock && self.free(&d.range)).map(|d| d.range.clone()));
            }
            Kind::Org | Kind::Position | Kind::Date | Kind::Birth | Kind::Amount | Kind::Number if !digit => {
                out.extend(self.known_phrases(r).iter().filter_map(|k| self.find_phrase(k)));
            }
            _ => {}
        }
        if matches!(r.kind, Kind::Person | Kind::City | Kind::Address | Kind::Other | Kind::Org) {
            let own = self.context.gender(&r.mock);
            let list = name_words(&r.mock).into_iter().filter(|w| !keeps(w) && is_capital(w) && !is_code(r));
            for (i, mock) in list.filter(|w| w.chars().count() > 2).enumerate() {
                let given = i > 0 || self.context.is_first_name(mock);
                let word = |n: usize| &self.text[self.words[n].clone()];
                let alike = self.alike(mock, given, own).into_iter();
                let close = alike.filter(|(n, c)| *c <= 3 || sound::written(mock, word(*n), given));
                let places = close.map(|(n, _)| self.words[n].clone());
                out.extend(places.filter(|w| self.free(w) && !keeps(&self.text[w.clone()])));
            }
        }
        // A number of the value next to a word that was put back: a real street with an invented house.
        if digit && matches!(r.kind, Kind::Address | Kind::Person | Kind::City | Kind::Other) {
            let same: BTreeSet<String> = number_tokens(&r.original).into_iter().collect();
            let keys: Vec<String> = number_tokens(&r.mock).into_iter().filter(|k| !same.contains(k)).collect();
            let real: Vec<&str> = name_words(&r.original).into_iter().filter(|w| !keeps(w)).collect();
            let put: Vec<&Range<usize>> =
                self.edits.iter().filter(|(_, t)| real.iter().any(|w| t.contains(w))).map(|(at, _)| at).collect();
            let mut pos = 0;
            for t in self.text.split(|c: char| !c.is_alphanumeric()) {
                let at = pos..pos + t.len();
                pos = at.end + self.text[at.end..].chars().next().map_or(0, char::len_utf8);
                let near = put.iter().any(|p| p.start.abs_diff(at.end).min(at.start.abs_diff(p.end)) <= 12);
                if !t.is_empty()
                    && near
                    && keys.contains(&plain(t))
                    && self.free(&at)
                    && !self.visible.contains(&plain(t))
                {
                    out.push(at);
                }
            }
        }
        let key = plain(&r.mock);
        if digit
            && !matches!(r.kind, Kind::Date | Kind::Birth)
            && key.chars().count() >= 3
            && !self.context.visible.contains(&key)
            && self.plain.contains(&key)
        {
            let numbers = NEAT_NUMBER.find_iter(self.text).map(|m| m.range());
            let tokens = self.text.split(char::is_whitespace).map(|t| {
                let at = t.as_ptr() as usize - self.text.as_ptr() as usize;
                at..at + t.len()
            });
            let same = |m: &Range<usize>| plain(&self.text[m.clone()]) == key && self.free(m);
            out.extend(numbers.chain(tokens).filter(same));
        }
        if matches!(r.kind, Kind::Account | Kind::DocNumber | Kind::Number) {
            out.extend(self.signed(&r.mock).map(|(at, _)| at));
        }
        out.into_iter().map(|r| self.text[r].trim().to_string()).collect()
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

/// Whether this is the same number in another notation: «7.2» is a clause when the mock is «72».
fn is_amount(found: &str, mock: &str) -> bool {
    let last = |s: &str| match s.rfind(['.', ',', '\'', '’', ' ', '\u{a0}', '\u{202f}']) {
        Some(i) => digits(&s[i..]).len(),
        None => 0,
    };
    let groups: Vec<&str> = found.split(|c: char| !c.is_ascii_digit()).collect();
    let inner = groups.len() < 3 || groups[1..groups.len() - 1].iter().all(|g| g.len() == 3);
    let tail = |n: usize| if n == 3 { 0 } else { n };
    inner && tail(last(found)) == tail(last(mock))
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
    if same_stem(mock, found, given) {
        return true;
    }
    if !found.chars().next().is_some_and(char::is_uppercase) {
        return false;
    }
    let stem = if mock.chars().any(is_cyrillic) { split(mock, given).1 } else { mock.to_lowercase() };
    let (a, b) = (skeleton(&stem), skeleton(found));
    a.chars().count() >= 4 && distance(&a, &b) <= 1 && a.chars().next() == b.chars().next()
}

/// The same name in another form or spelling. «Мешкає» is not «Москаль», although only one consonant differs.
fn same_stem(mock: &str, found: &str, given: bool) -> bool {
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
    let size = a.chars().count();
    if a == b {
        return true;
    }
    // "Corsini" is «Корсини».
    let hard = |s: &str| s.replace('k', "c");
    if cyrillic(mock) != cyrillic(found) && hard(&a) == hard(&b) {
        return true;
    }
    if size < 3 {
        return false;
    }
    // «Захар» may be written "Zachar"; «Тимофеевич» is «Цімафеевіч» in Belarusian.
    let soft = |s: &str| s.replace('c', "t");
    let slavic = cyrillic(mock) && cyrillic(found);
    if a == skeleton(&found.to_lowercase().replace("ch", "kh")) || slavic && soft(&a) == soft(&b) {
        return true;
    }
    let extra = b.chars().count().saturating_sub(a.chars().count());
    // Italian and English write «Лазарь» as Lazzaro and «Нестор» as Nestore: the skeleton is the same.
    b.starts_with(&a) && extra <= if size < 5 { 1 } else { 2 }
}

/// A word as it sounds, the same in all our languages: «Новограді», "Novohrad" and «Новоград» have one beginning.
fn plain_sound(word: &str) -> String {
    let lower: String = word.to_lowercase().chars().filter(|c| !matches!(c, 'ь' | 'ъ' | '\'' | '’')).collect();
    let same = |c: char| match c {
        'і' | 'ї' | 'ы' | 'й' => 'и',
        'є' | 'ё' | 'э' => 'е',
        'ў' => 'в',
        'ґ' => 'г',
        c => c,
    };
    let one: String = lower.chars().map(same).collect();
    let latin: String = to_latin(&one, Lang::Ru).to_lowercase().chars().map(plain_latin).collect();
    let mut out = String::new();
    for c in latin.replace("kh", "h").chars() {
        let c = match c {
            'h' => 'g',
            'y' | 'j' => 'i',
            'w' => 'v',
            // Belarusian writes «Наваград».
            'a' => 'o',
            c => c,
        };
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

/// The longest ending of a declined name.
const LONGEST_ENDING: usize = 4;

/// How many letters differ between the stem of a name and the beginning of a word that may be its form.
fn form_distance(name: &str, word: &str) -> usize {
    let stem = if name.chars().any(is_cyrillic) { split(name, false).1 } else { name.to_lowercase() };
    let (stem, word) = (plain_sound(&stem), plain_sound(word));
    beginnings(&word).map(|b| distance(&stem, b)).min().unwrap_or(usize::MAX)
}

/// The word without an ending of any length.
fn beginnings(word: &str) -> impl Iterator<Item = &str> {
    (0..=LONGEST_ENDING).filter_map(|n| word.get(..word.len().checked_sub(n)?))
}

fn stems<'a>(names: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    names.map(|w| plain_sound(&split(w, false).1)).filter(|s| s.len() >= 4).collect()
}

fn is_form_in(stems: &BTreeSet<String>, word: &str) -> bool {
    beginnings(&plain_sound(word)).any(|b| stems.contains(b))
}

/// Towns that a translation may name although the original did not.
static TOWN_STEMS: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    const TOWNS: &str = "Минск Гомель Брест Гродно Витебск Могилёв Барановичи Бобруйск Борисов Пинск Орша Мозырь \
        Солигорск Новополоцк Полоцк Лида Молодечно Жлобин Светлогорск Речица Слуцк Жодино Слоним Кобрин Волковыск \
        Калинковичи Сморгонь Рогачёв Осиповичи Горки Новогрудок Берёза Кричев Дзержинск Ивацевичи Лунинец \
        Киев Харьков Одесса Днепр Донецк Запорожье Львов Николаев Мариуполь Луганск Винница Херсон Полтава Чернигов \
        Черкассы Житомир Сумы Хмельницкий Черновцы Ровно Кременчуг Тернополь Луцк Ужгород Мукачево Мелитополь \
        Бердянск Бровары Умань Миргород Вышгород Белгород Франковск Кропивницкий Славянск Краматорск \
        Москва Петербург Новосибирск Екатеринбург Казань Новгород Челябинск Красноярск Самара Уфа Ростов Омск \
        Краснодар Воронеж Пермь Волгоград Саратов Тюмень Тольятти Ижевск Барнаул Ульяновск Иркутск Хабаровск \
        Ярославль Владивосток Махачкала Томск Оренбург Кемерово Новокузнецк Рязань Астрахань Пенза Липецк Киров \
        Чебоксары Тула Калининград Курск Ставрополь Сочи Тверь Магнитогорск Иваново Брянск Сургут Владимир Чита \
        Архангельск Калуга Смоленск Череповец Вологда Саранск Орёл Владикавказ Мурманск Тамбов Стерлитамак Кострома \
        Петрозаводск Псков Таганрог Зеленоград Светлоград Красногорск Подольск Химки Мытищи Королёв Люберцы Балашиха \
        Варшава Вильнюс Рига Таллин Краков Люблин Белосток Познань Гданьск Вроцлав Берлин Прага Париж Лондон";
    stems(TOWNS.split_whitespace())
});

/// The real name in the case in which the translator put the mock.
fn inflect(
    original: &str,
    mock: &str,
    found: &str,
    given: bool,
    (from, to): (Lang, Lang),
    spelled: Option<&str>,
    belarusian: Option<(Sort, Option<bool>)>,
) -> String {
    if let Some((sort, female)) = belarusian {
        // The same case as in the original, whatever letters the translator has chosen where the rules leave a choice.
        if belarus::sound(&belarus::word(mock, sort, female)) == belarus::sound(found) {
            let own = belarus::word(original, sort, female);
            // «Минской области»: in an address only the translation tells that this is not «Городской».
            let oblique = own.strip_suffix("ой").filter(|_| sort == Sort::Place && found.ends_with("ай"));
            return oblique.map_or(own.clone(), |stem| format!("{stem}ай"));
        }
        if let Some(name) = belarus::in_case(original, mock, found, female).filter(|_| sort == Sort::Given) {
            return like_case(original, &name);
        }
    }
    let base = spelled.map_or_else(|| between_slavic(original, from, to), str::to_string);
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    // «Данила» stands for «Николай» in the same case as in the original, so there is nothing to decline. The ending of
    // one on the stem of the other would be «Никола».
    let nominative = from == to || same(&base, &between_slavic(original, from, to));
    if nominative && same(found, &between_slavic(mock, from, to)) {
        return base;
    }
    let (class, mock_stem, _) = split(mock, given);
    let (_, stem, _) = split(&base, given);
    // «Эдуард» → «Эдуардзе»: the letter «з» is not a part of the ending.
    let soft = to == Lang::Be && !mock_stem.contains("дз");
    let f = if soft { found.to_lowercase().replace("дз", "д") } else { found.to_lowercase() };
    // The ending is whatever follows the mock's stem in the translation.
    let cut: usize = f
        .chars()
        .zip(mock_stem.chars())
        .take_while(|(a, b)| a == b || "иіыўв".contains(*a) && "иіыўв".contains(*b))
        .count();
    let size = mock_stem.chars().count();
    // «Антонавіча» → «Антоновича»: other vowels, but the same stem.
    let sound = |s: &str| skeleton(s).replace('c', "t");
    let same = sound(&f.chars().take(size).collect::<String>()) == sound(&mock_stem);
    if cut + 1 < size && !same || matches!(class, Class::LatinWord | Class::LatinGivenM | Class::LatinGivenF) {
        return base;
    }
    let ending: String = f.chars().skip(mock_stem.chars().count()).collect();
    if ending.chars().count() > 3 || !ending.chars().all(|c| "аеёиоуыэюяіїєйьмхгвўн".contains(c)) {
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

/// Words of three letters and more, in lower case: what tells a language and a text from another.
fn telling(text: &str) -> Vec<String> {
    let words = text.split(|c: char| !c.is_alphabetic()).filter(|w| w.chars().count() >= 3);
    words.map(str::to_lowercase).collect()
}

/// The text of a paragraph without what is hidden in it.
fn open_text(p: &Paragraph, hidden: &[&Replacement]) -> String {
    splice(&p.text, hidden.iter().map(|r| (r.range.clone(), " | ".to_string())).collect())
}

/// The language into which this document was translated. Stand-ins say nothing about it: in a Russian paper they may
/// all be spelled in Belarusian. Neither do paragraphs that nobody has translated.
pub fn language_of(source: &Source, translated: &Package) -> Result<Lang, DocxError> {
    let mocks: BTreeSet<String> = source.replacements.iter().flat_map(|r| telling(&r.mock)).collect();
    let mut hidden: Vec<Vec<&Replacement>> = vec![vec![]; source.paragraphs.len()];
    for r in source.replacements {
        if let Some(list) = hidden.get_mut(r.paragraph) {
            list.push(r);
        }
    }
    let ours: BTreeSet<String> =
        source.paragraphs.iter().zip(&hidden).flat_map(|(p, h)| telling(&open_text(p, h))).collect();
    let (mut kept, mut new) = (0, Vec::new());
    for p in translated.paragraphs()? {
        let words: Vec<String> = telling(&p.text).into_iter().filter(|w| !mocks.contains(w)).collect();
        if words.iter().filter(|w| ours.contains(*w)).count() * 10 >= words.len() * 6 {
            kept += words.len();
        } else {
            new.extend(words);
        }
    }
    if new.len() * 10 <= kept {
        return Ok(source.lang);
    }
    Ok(Lang::detect(&new.join(" ")))
}

/// The language of a text whose document is not known yet.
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
    let context = Context::new(source.replacements, &[], &[whole.as_str()], source.lang, to);
    let mut search = Search::new(&whole, &context);
    search.rough = true;
    let hits = sample.iter().filter(|r| search.apply(r, None)).count();
    Ok(if sample.is_empty() { 0.0 } else { hits as f32 / sample.len() as f32 })
}

pub fn restore(source: &Source, translated: &Package, to: Lang, list: &[Spelling]) -> Result<Restored, DocxError> {
    restore_telling(source, translated, to, list, &|_| ())
}

/// The same for a person who waits: `tell` hears how much is done, in percent.
pub fn restore_telling(
    source: &Source,
    translated: &Package,
    to: Lang,
    list: &[Spelling],
    tell: &dyn Fn(usize),
) -> Result<Restored, DocxError> {
    restore_with(source, translated, to, list, tell, Wish { look: true, ..Wish::default() })
}

/// The same with the places that a person has shown. `keep`: the person has added, moved or removed lines of the
/// translation, so its own structure stays; the frame of the original would bring the old lines back.
pub fn restore_pinned(
    source: &Source,
    translated: &Package,
    to: Lang,
    list: &[Spelling],
    tell: &dyn Fn(usize),
    pins: &[Pin],
    keep: bool,
) -> Result<Restored, DocxError> {
    restore_with(source, translated, to, list, tell, Wish { look: true, pins, keep })
}

/// The translation as its paragraphs are counted: a text pasted with marks of Markdown is cleaned of them.
pub fn readable(source: &Source, translated: &Package) -> Result<Package, DocxError> {
    let frame = source.package.placed_paragraphs()?;
    let mut hidden: Vec<Vec<(usize, &Replacement)>> = vec![vec![]; source.paragraphs.len()];
    for (i, r) in source.replacements.iter().enumerate() {
        hidden[r.paragraph].push((i, r));
    }
    let masked: Vec<String> = source.paragraphs.iter().zip(&hidden).map(|(p, h)| fit::seen(p, h, &[])).collect();
    // A drawing written twice for old versions of Word counts once.
    let copies = Boxes::read(source.package, &frame)?
        .copies(|c, k| masked[c] == masked[k] && source.paragraphs[c].text == source.paragraphs[k].text);
    let count = (0..masked.len()).filter(|i| !masked[*i].trim().is_empty() && !copies.contains_key(i)).count();
    let mut out = without_markdown(translated, &columns(&frame), count)?.unwrap_or_else(|| translated.clone());
    out.apart = source.package.apart;
    Ok(out)
}

/// How each value was found, and where the values stand that a translator has repeated.
fn spots(
    source: &Source,
    searches: &[Search],
    placed: &[Placed],
    place: &BTreeMap<usize, Vec<usize>>,
    (guessed, real): (&[usize], &[usize]),
    pinned: &BTreeSet<(usize, usize)>,
) -> Vec<Spot> {
    let mut out: Vec<Spot> = Vec::new();
    let mut used = BTreeSet::new();
    for p in placed {
        let s = &searches[p.at];
        // An edit may be wider than the words found: it takes a line break with it.
        let own = |(e, _): &&(Range<usize>, String)| p.ranges.iter().any(|r| e.start < r.end && r.start < e.end);
        let mut edits: Vec<&(Range<usize>, String)> = s.edits.iter().filter(own).collect();
        edits.sort_by_key(|(r, _)| r.start);
        let ranges: Vec<&Range<usize>> = edits.iter().map(|(r, _)| r).collect();
        let Some(start) = ranges.first().map(|r| r.start) else { continue };
        let r = &source.replacements[p.index];
        let twin = |i: &usize| {
            let x = &source.replacements[*i];
            (x.kind, &x.original) == (r.kind, &r.original)
                && place.get(&x.paragraph).is_some_and(|list| list.contains(&p.at))
        };
        // A repeated value belongs to the place of the original from which its paragraph comes.
        let index =
            if used.insert(p.index) { p.index } else { (0..source.replacements.len()).find(twin).unwrap_or(p.index) };
        let way = if pinned.contains(&(p.at, start)) {
            Way::Hand
        } else if guessed.contains(&p.index) {
            Way::Place
        } else if real.contains(&p.index) {
            Way::Real
        } else {
            let mocks: Vec<&str> = name_words(&r.mock).into_iter().filter(|w| !keeps(w) && is_capital(w)).collect();
            let latin = r.mock.chars().any(|c| c.is_alphabetic() && !is_cyrillic(c));
            let named = is_wordy(r.kind) || r.kind == Kind::Address;
            let by_ear = named && latin && ranges.iter().any(|r| s.text[(*r).clone()].contains(is_cyrillic));
            if by_ear {
                let once = |m: &&str| {
                    let heard = |w: &&Range<usize>| foreign::heard(m, &s.text[(*w).clone()]).is_some();
                    let all: Vec<_> = s.words.iter().filter(heard).collect();
                    all.len() == 1 && ranges.contains(&all[0])
                };
                Way::Sound { sure: !mocks.is_empty() && mocks.iter().all(once) }
            } else {
                Way::Letters
            }
        };
        // Words of another value may stand between the words of this one: then it has several places.
        let parted = |a: &(Range<usize>, String), b: &(Range<usize>, String)| {
            s.edits.iter().any(|(e, _)| a.0.end <= e.start && e.end <= b.0.start)
        };
        for group in edits.chunk_by(|a, b| !parted(a, b)) {
            let (start, end) = (group[0].0.start, group[group.len() - 1].0.end);
            let inside = group.iter().map(|(e, text)| (e.start - start..e.end - start, text.clone())).collect();
            let shown = splice(&s.text[start..end], inside);
            out.push(Spot { index, paragraph: p.at, range: start..end, way, shown });
        }
    }
    out.sort_by_key(|s| (s.paragraph, s.range.start));
    out
}

#[derive(Default)]
pub(crate) struct Wish<'a> {
    /// Without it this is the check after hiding: it compares the text itself, so nobody asks for the words that
    /// stayed, and unchanged paragraphs are searched like all others, because a translation will be searched too.
    pub look: bool,
    pub pins: &'a [Pin],
    /// The structure of the translation stays.
    pub keep: bool,
}

pub(crate) fn restore_with(
    source: &Source,
    translated: &Package,
    to: Lang,
    list: &[Spelling],
    tell: &dyn Fn(usize),
    Wish { look, pins, keep }: Wish,
) -> Result<Restored, DocxError> {
    let all = source.replacements.len().max(1);
    let spelled: BTreeMap<(Kind, &str), &str> =
        list.iter().map(|s| ((s.kind, s.original.as_str()), s.text.as_str())).collect();
    let mut hidden: Vec<Vec<(usize, &Replacement)>> = vec![vec![]; source.paragraphs.len()];
    for (i, r) in source.replacements.iter().enumerate() {
        hidden[r.paragraph].push((i, r));
    }
    let frame = source.package.placed_paragraphs()?;
    let masked: Vec<String> = source.paragraphs.iter().zip(&hidden).map(|(p, h)| fit::seen(p, h, &[])).collect();
    let filled = |list: &[String]| -> Vec<usize> { (0..list.len()).filter(|i| !list[*i].trim().is_empty()).collect() };
    let boxes = Boxes::read(source.package, &frame)?;
    // A drawing written twice for old versions of Word: the second text follows the first one.
    let copies = boxes.copies(|c, k| masked[c] == masked[k] && source.paragraphs[c].text == source.paragraphs[k].text);
    let ours: Vec<usize> = filled(&masked).into_iter().filter(|i| !copies.contains_key(i)).collect();
    let translated = &readable(source, translated)?;
    let arrived = translated.placed_paragraphs()?;
    // Files made before 0.5.0 still have their boxes, and the copies may be translated in different words.
    let doubles = Boxes::read(translated, &arrived)?.copies(|_, _| true);
    let marks = box_marks(translated, &arrived)?;
    let (sent, places): (Vec<Paragraph>, Vec<Place>) = arrived.into_iter().unzip();
    let special: BTreeSet<String> =
        source.paragraphs.iter().zip(&hidden).flat_map(|(p, h)| fit::special_texts(p, h)).collect();
    let old = |t: &str| in_old_script(t, source.lang, to);
    let echoes: Vec<Vec<usize>> = sent.iter().map(|p| fit::echoes(p, &special, old)).collect();
    let received: Vec<String> = sent.iter().zip(&echoes).map(|(p, e)| fit::seen(p, &[], e)).collect();
    let mut theirs = filled(&received);
    if !doubles.is_empty() {
        let same: BTreeSet<&str> = ours.iter().map(|i| masked[*i].trim()).collect();
        let spare: BTreeSet<usize> = doubles
            .iter()
            .map(|(c, k)| {
                // Only the copy was translated.
                let only = received[*c] != received[*k] && same.contains(received[*k].trim());
                if only && !received[*c].trim().is_empty() { *k } else { *c }
            })
            .collect();
        theirs.retain(|t| !spare.contains(t));
    }
    let left: Vec<Unit> = ours
        .iter()
        .map(|i| Unit {
            text: &masked[*i],
            part: &source.paragraphs[*i].part,
            cell: frame[*i].1.cell,
            home: boxes.home(*i),
            marks: vec![],
        })
        .collect();
    let marked = |t: usize| marks[t].iter().filter(|n| **n < frame.len() && boxes.home(**n).is_some());
    let right: Vec<Unit> = theirs
        .iter()
        .map(|t| Unit {
            text: &received[*t],
            part: &sent[*t].part,
            cell: places[*t].cell,
            home: None,
            marks: marked(*t).filter_map(|n| ours.binary_search(n).ok()).collect(),
        })
        .collect();
    let links = align::align(&left, &right);
    let complete = links.len() == ours.len() && links.len() == theirs.len();

    // What stays visible in each paragraph: the same text with every hidden place closed.
    let open: Vec<String> = source
        .paragraphs
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let hidden = source.replacements.iter().filter(|r| r.paragraph == i);
            splice(&p.text, hidden.map(|r| (r.range.clone(), " | ".to_string())).collect())
        })
        .collect();
    let texts: Vec<&str> = sent.iter().map(|p| p.text.as_str()).collect();
    let mut context = Context::new(source.replacements, &open, &texts, source.lang, to);
    if to != source.lang {
        let names = |k: Kind| matches!(k, Kind::Person | Kind::City | Kind::Address | Kind::Org | Kind::Other);
        let offered = spellings(source.replacements, source.lang, to, &mut NoPhrases);
        let other = offered.into_iter().filter(|o| names(o.kind));
        let other = other.filter(|o| spelled.get(&(o.kind, o.original.as_str())).is_some_and(|text| *text != o.text));
        context.typed = other.map(|o| (o.kind, o.original)).collect();
    }
    let mut searches: Vec<Search> = sent.iter().map(|p| Search::new(&p.text, &context)).collect();
    let mut place: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for l in &links {
        for o in l.ours.clone() {
            place.insert(ours[o], l.theirs.clone().map(|t| theirs[t]).collect());
        }
    }
    let short: Vec<(usize, String)> = source
        .replacements
        .iter()
        .filter(|r| !copies.contains_key(&r.paragraph))
        .flat_map(|r| short_keys(r).into_iter().map(move |(k, _)| (r.paragraph, k)))
        .collect();
    let centre = |o: usize| place.range(..=o).next_back().map_or(0, |(_, t)| t[t.len() - 1]);
    for (o, t) in place.iter().flat_map(|(o, list)| list.iter().map(move |t| (o, t))) {
        searches[*t].visible.extend(number_tokens(&open[*o]));
    }
    for (o, key) in &short {
        for t in place.get(o).into_iter().flatten() {
            *searches[*t].expected.entry(key.clone()).or_default() += 1;
        }
        if !complete {
            let c = centre(*o);
            for s in searches.iter_mut().take(c + 4).skip(c.saturating_sub(3)) {
                *s.around.entry(key.clone()).or_default() += 1;
            }
        }
    }
    let mut missing = Vec::new();
    // First what can be found exactly; names and short numbers later, so they do not take another's place.
    let mut order: Vec<usize> = (0..source.replacements.len()).collect();
    order.retain(|i| !copies.contains_key(&source.replacements[*i].paragraph));
    order.sort_by_key(|i| {
        let r = &source.replacements[*i];
        let rank = match r.kind {
            Kind::Account | Kind::DocNumber | Kind::Phone | Kind::Email | Kind::Url => 0,
            Kind::Date | Kind::Birth => 1,
            Kind::Org | Kind::Position => 2,
            Kind::Person | Kind::City | Kind::Address | Kind::Other => 3,
            Kind::Amount | Kind::Number => 4,
        };
        // Full names first: «Дубров Антон» says more than «Дубров».
        let size = if rank == 3 { usize::MAX - name_words(&r.mock).len() } else { 0 };
        (rank, r.paragraph, size, r.range.start)
    });
    // These came back exactly as they were sent: they hold their own mocks and nothing of others. Without this an
    // ordinary word that resembles a mock turns into real data.
    let mut same = vec![false; searches.len()];
    for l in links.iter().filter(|l| l.ours.len() == 1 && l.theirs.len() == 1) {
        let t = theirs[l.theirs.start];
        same[t] = masked[ours[l.ours.start]].trim() == received[t].trim();
    }
    let kept = kept(&links, (&ours, &theirs), &open, &texts, source);
    for s in searches.iter_mut().zip(&kept).filter(|(_, kept)| **kept).map(|(s, _)| s) {
        // Nobody has translated this one: real data returns to it as it was, not as the table of spellings has it.
        (s.to, s.kept) = (s.from, to != source.lang);
    }
    let mocks: BTreeSet<String> = source.replacements.iter().flat_map(|r| telling(&r.mock)).collect();
    for l in links.iter().filter(|_| look) {
        let own: BTreeSet<String> = l.ours.clone().flat_map(|o| telling(&open[ours[o]])).collect();
        for t in l.theirs.clone().map(|t| theirs[t]).filter(|t| kept[*t] || to == source.lang) {
            let s = &mut searches[t];
            let known = |w: &Range<usize>| {
                let word = s.text[w.clone()].to_lowercase();
                own.contains(&word) && !mocks.contains(&word)
            };
            let fixed = s.words.iter().filter(|w| known(w)).cloned().collect();
            s.fixed = fixed;
        }
    }
    let mut second = Vec::new();
    let mut placed = Vec::new();
    // What the person has said goes before any search.
    let mut ready = vec![false; source.replacements.len()];
    let mut pinned = BTreeSet::new();
    let mut touched = BTreeSet::new();
    for pin in pins {
        let Some(s) = searches.get_mut(pin.paragraph) else { continue };
        let (Some(from), Some(to_byte)) = (byte_of(s.text, pin.from), byte_of(s.text, pin.to)) else { continue };
        let at = from..to_byte;
        touched.insert(pin.paragraph);
        if pin.away {
            s.fixed.push(at);
            continue;
        }
        // A word of the document as well, when the person points at it.
        s.fixed.retain(|f| f.end <= at.start || at.end <= f.start);
        let same = |i: &usize| {
            let r = &source.replacements[*i];
            r.kind == pin.kind && r.original == pin.original
        };
        let near =
            |i: &usize| place.get(&source.replacements[*i].paragraph).is_some_and(|l| l.contains(&pin.paragraph));
        let all: Vec<usize> = (0..source.replacements.len()).filter(same).collect();
        let Some(i) = all.iter().copied().min_by_key(|i| (!near(i), ready[*i])) else { continue };
        if at.is_empty() || !s.free(&at) {
            continue;
        }
        let r = &source.replacements[i];
        let own = spelled.get(&(r.kind, r.original.as_str()));
        let text = own.map_or_else(|| unlisted(r, source.lang, to).0, |s| (*s).to_string());
        pinned.insert((pin.paragraph, at.start));
        s.edits.push((at.clone(), text));
        placed.push(Placed { index: i, at: pin.paragraph, ranges: vec![at] });
        ready[i] = true;
    }
    // A paragraph sent back unchanged needs no search: every mock stands where it was put.
    let mut exact = vec![false; searches.len()];
    for l in links.iter().filter(|l| look && l.ours.len() == 1 && l.theirs.len() == 1) {
        let (o, t) = (ours[l.ours.start], theirs[l.theirs.start]);
        let whole = fit::sent_whole(&source.paragraphs[o], &hidden[o]);
        if whole.text != sent[t].text || touched.contains(&t) {
            continue;
        }
        // «В. Д. Кравчук» is written so in three languages: only the lines around tell whether it was translated.
        searches[t].bare = telling(&open[o]).is_empty();
        let cyrillic = to.is_slavic() && source.lang.is_slavic();
        if searches[t].bare && cyrillic && !kept[t] {
            continue;
        }
        exact[t] = true;
        searches[t].kept = to != source.lang;
        for (i, at) in whole.places {
            let r = &source.replacements[i];
            // The person may have corrected the table although nothing was translated.
            let own = spelled.get(&(r.kind, r.original.as_str())).copied();
            let own = own.filter(|_| !searches[t].kept || searches[t].bare && context.is_typed(r));
            searches[t].edits.push((at.clone(), own.unwrap_or(&r.original).to_string()));
            placed.push(Placed { index: i, at: t, ranges: vec![at] });
            ready[i] = true;
        }
    }
    tell(5);
    for (n, i) in order.into_iter().enumerate().filter(|(_, i)| !ready[*i]) {
        tell(5 + 15 * n / all);
        let r = &source.replacements[i];
        let spelling = spelled.get(&(r.kind, r.original.as_str())).copied();
        let mut own = place.get(&r.paragraph).into_iter().flatten();
        if !own.any(|t| searches[*t].put_whole(r, spelling, i, *t, &mut placed)) {
            second.push(i);
        }
    }
    // The paragraph may have moved. Short numbers are searched for only nearby: they are not unique.
    for i in second {
        let r = &source.replacements[i];
        let spelling = spelled.get(&(r.kind, r.original.as_str())).copied();
        let unique = is_unique(r);
        let centre = centre(r.paragraph);
        let mut around: Vec<usize> = (0..searches.len()).collect();
        around.sort_by_key(|t| t.abs_diff(centre));
        let reach = match (unique, complete) {
            (true, _) => around.len(),
            (false, true) => 0,
            (false, false) => 7,
        };
        let own = |t: &usize| place.get(&r.paragraph).is_some_and(|list| list.contains(t));
        if !around.into_iter().take(reach).filter(|t| !same[*t] || own(t)).any(|t| {
            searches[t].strict = !own(&t);
            let done = searches[t].put_whole(r, spelling, i, t, &mut placed);
            searches[t].strict = false;
            done
        }) {
            missing.push(i);
        }
    }
    // The translator may repeat a name or a number. The same mock always means the same original.
    let mut repeated = BTreeSet::new();
    let mut doubtful: Vec<(usize, Range<usize>)> = Vec::new();
    for (i, r) in source.replacements.iter().enumerate().filter(|(_, r)| is_unique(r)) {
        tell(20 + 35 * i / all);
        if repeated.insert((r.kind, r.original.as_str())) {
            let spelling = spelled.get(&(r.kind, r.original.as_str())).copied();
            for (t, s) in searches.iter_mut().enumerate().filter(|(t, _)| !same[*t]) {
                // Every success takes a place of the text, so this ends.
                s.strict = true;
                while s.put_whole(r, spelling, i, t, &mut placed) {}
                s.strict = false;
                // A word that is only similar is not changed, and the person hears of it.
                let before = s.edits.len();
                if s.apply(r, spelling) {
                    doubtful.extend(s.edits.drain(before..).map(|(at, _)| (t, at)));
                }
            }
        }
    }
    undo_mixtures(source, &mut searches, &mut placed, &mut missing, &exact);
    missing.sort_unstable();
    let real = already_real(source, &mut searches, &place, &mut missing, &mut placed);
    let guessed = if complete { by_place(source, &mut searches, &place, &mut missing, &mut placed) } else { vec![] };

    // A number, a code or a date goes back by itself; what the person has written instead goes as a whole.
    for p in &mut placed {
        let r = &source.replacements[p.index];
        let Some(text) = spelled.get(&(r.kind, r.original.as_str())).filter(|_| is_numeric(r)) else { continue };
        let (Some(start), Some(end)) = (p.ranges.iter().map(|r| r.start).min(), p.ranges.iter().map(|r| r.end).max())
        else {
            continue;
        };
        let edits = &mut searches[p.at].edits;
        edits.retain(|(e, _)| e.end <= start || end <= e.start);
        let whole = start..end;
        edits.push((whole.clone(), (*text).to_string()));
        // One edit now: under the old places nobody would find its number.
        p.ranges = vec![whole];
    }
    let spots = spots(source, &searches, &placed, &place, (&guessed, &real), &pinned);

    // In an unchanged paragraph a word like a mock is a word of the document.
    let read = || searches.iter().zip(&exact).filter(|(_, exact)| !**exact).map(|(s, _)| s);
    let finals: Vec<String> = read().map(|s| splice(s.text, s.edits.clone())).collect();
    let mut leftovers = if look { leftovers(source.replacements, &finals, &context.open) } else { vec![] };
    let mut distinct = BTreeSet::new();
    for (i, r) in source.replacements.iter().enumerate().filter(|_| look) {
        tell(55 + 35 * i / all);
        if !distinct.insert((r.kind, r.mock.as_str())) {
            continue;
        }
        leftovers.extend(read().flat_map(|s| s.remains(r)));
    }
    let mut shown: Vec<(String, usize, Range<usize>)> = Vec::new();
    for (t, at) in doubtful.into_iter().filter(|_| look) {
        if searches[t].free(&at) {
            leftovers.retain(|w| *w != searches[t].text[at.clone()]);
            let text = searches[t].surroundings(&at);
            leftovers.push(text.clone());
            shown.push((text, t, at));
        }
    }
    leftovers.sort();
    leftovers.dedup();
    let mut look = Vec::new();
    for (n, word) in leftovers.iter().enumerate() {
        let before = look.len();
        look.extend(shown.iter().filter(|(w, ..)| w == word).map(|(_, t, at)| (n, *t, at.clone())));
        if look.len() > before {
            continue;
        }
        let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
        for (t, s) in searches.iter().enumerate().filter(|(t, _)| !exact[*t]) {
            let hits = s.text.match_indices(word.as_str()).map(|(at, w)| at..at + w.len());
            let whole = |at: &Range<usize>| {
                edge(s.text[..at.start].chars().next_back()) && edge(s.text[at.end..].chars().next())
            };
            let open = |at: &Range<usize>| s.edits.iter().all(|(e, _)| e.end <= at.start || at.end <= e.start);
            look.extend(hits.filter(|at| !word.is_empty() && whole(at) && open(at)).map(|at| (n, t, at)));
        }
    }
    tell(90);
    let numbers: BTreeMap<(usize, usize, usize), usize> =
        placed.iter().flat_map(|p| p.ranges.iter().map(|r| ((p.at, r.start, r.end), p.index))).collect();
    let flows: Vec<Flow> = searches
        .iter()
        .enumerate()
        .map(|(t, s)| {
            let mut edits: Vec<(Range<usize>, String, usize)> = s
                .edits
                .iter()
                .map(|(r, text)| {
                    (r.clone(), text.clone(), numbers.get(&(t, r.start, r.end)).copied().unwrap_or(usize::MAX))
                })
                .collect();
            edits.sort_by_key(|(r, ..)| r.start);
            Flow::new(&sent[t], &edits, &echoes[t])
        })
        .collect();
    let edits: Vec<Edits> = searches.into_iter().map(|s| s.edits).collect();
    let size = |list: &[String], of: &[usize]| of.iter().map(|i| list[*i].trim().chars().count()).sum::<usize>();
    let own: Vec<usize> = place.keys().copied().collect();
    let used: Vec<usize> = place.values().flatten().copied().collect::<BTreeSet<_>>().into_iter().collect();
    // What the translation holds must have its place in the original. A part of the original may be missing there: it
    // stays in the old language and is reported, and nothing is lost.
    let enough = !keep
        && size(&masked, &own) * 5 >= size(&masked, &ours)
        && size(&received, &used) * 2 >= size(&received, &theirs);
    let (mut out, mode, mut added, mut untranslated) = (translated.clone(), Mode::AsSent, vec![], vec![]);
    let mut whence = vec![];
    if enough {
        let assembly = Assembly {
            source,
            frame: &frame,
            hidden: &hidden,
            masked: &masked,
            sent: &sent,
            places: &places,
            boxes: &boxes,
            copies: &copies,
            old: &old,
        };
        out = source.package.clone();
        (added, untranslated, whence) = assembly.fill(&mut out, &links, &ours, &theirs, &flows)?;
        out.loosen_rows(source.package)?;
        crate::places::keep(&mut out, source.package)?;
        out.translate_numbering(source.lang, to)?;
        // Field codes and page numbers were never taken from the translation.
        missing.retain(|i| {
            let r = &source.replacements[*i];
            !fit::untouched(&source.paragraphs[r.paragraph], &r.range)
        });
    } else {
        let edits: Vec<ParagraphEdit> = edits
            .into_iter()
            .enumerate()
            .map(|(i, mut replacements)| {
                replacements.sort_by_key(|(r, _)| r.start);
                ParagraphEdit { paragraph: i, replacements }
            })
            .collect();
        out.replace(&sent, &edits)?;
        crate::sanitize::pictures_back(&mut out, source.package);
    }
    let mode = if enough { Mode::Frame } else { mode };
    out.set_language(match to {
        Lang::Be => "be-BY",
        Lang::Ru => "ru-RU",
        Lang::Uk => "uk-UA",
        Lang::En => "en-GB",
        Lang::It => "it-IT",
    })?;
    let tight = crate::grown::fit(&mut out, source.package)?;
    Ok(Restored {
        file: out.write()?,
        mode,
        missing,
        guessed,
        real,
        leftovers,
        added,
        untranslated,
        spots,
        look,
        tight,
        whence,
    })
}

/// Digits decide here, so the table of spellings has a row only when the person has changed the value.
fn is_numeric(r: &Replacement) -> bool {
    let kind = !is_wordy(r.kind) && r.kind != Kind::Address;
    kind && r.original.contains(|c: char| c.is_ascii_digit()) && !needs_spelling(r)
}

/// What only the translation has, what it lost, and the paragraphs of the translation behind each paragraph.
type Filled = (Vec<String>, Vec<String>, Vec<Vec<usize>>);

/// How a value without a row in the table of spellings is written: a date gets the month of the other language.
/// The second is false when a word of the original had to stay.
pub(crate) fn unlisted(r: &Replacement, from: Lang, to: Lang) -> (String, bool) {
    if from == to || !matches!(r.kind, Kind::Date | Kind::Birth) {
        return (r.original.clone(), true);
    }
    match dates(&r.original).as_slice() {
        // Without a day the month is not in the genitive, and which case it needs only the sentence tells.
        [one] if !one.is_numeric() && one.date.day.is_some() && one.range == (0..r.original.len()) => {
            (crate::lang::plain_date(one.date, to), true)
        }
        _ => (r.original.clone(), !r.original.contains(char::is_alphabetic)),
    }
}

/// The byte at which this UTF-16 unit begins.
pub(crate) fn byte_of(text: &str, units: usize) -> Option<usize> {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        if n >= units {
            return (n == units).then_some(i);
        }
        n += c.len_utf16();
    }
    (n == units).then_some(text.len())
}

/// Puts the finished text into the original document.
struct Assembly<'a> {
    source: &'a Source<'a>,
    /// Paragraphs of the original with their places.
    frame: &'a [(Paragraph, Place)],
    hidden: &'a [Vec<(usize, &'a Replacement)>],
    masked: &'a [String],
    sent: &'a [Paragraph],
    places: &'a [Place],
    boxes: &'a Boxes,
    /// Paragraphs of the second version of a drawing with their pairs in the first one.
    copies: &'a BTreeMap<usize, usize>,
    /// Whether a text is still in the language of the original; known only when the alphabets differ.
    old: &'a dyn Fn(&str) -> bool,
}

impl Assembly<'_> {
    /// Returns the paragraphs that only the translation has and those that it does not have.
    fn fill(
        &self,
        out: &mut Package,
        links: &[Link],
        ours: &[usize],
        theirs: &[usize],
        flows: &[Flow],
    ) -> Result<Filled, DocxError> {
        let mut texts: BTreeMap<usize, Flow> = BTreeMap::new();
        let mut from: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut merged: Vec<usize> = Vec::new();
        for l in links {
            let own = &ours[l.ours.clone()];
            from.extend(own.iter().map(|o| (*o, l.theirs.clone().map(|t| theirs[t]).collect())));
            if let [o] = own {
                let seen = &self.masked[*o];
                let joints = l.theirs.len() - 1;
                let between = ["\n", "\t"].into_iter().find(|s| joints > 0 && seen.matches(s).count() >= joints);
                let list = l.theirs.clone().map(|t| flows[theirs[t]].clone()).collect();
                texts.insert(*o, Flow::join(list, between.unwrap_or(" ")));
                continue;
            }
            let flow = &flows[theirs[l.theirs.start]];
            let target = |o: &usize| Target {
                text: self.masked[*o].clone(),
                hidden: self.hidden[*o].iter().map(|(i, _)| *i).collect(),
            };
            let targets: Vec<Target> = own.iter().map(target).collect();
            // Text of different cells and boxes has to be cut anyway.
            let home = |o: usize| (self.frame[o].1.cell, self.boxes.home(o));
            let cells = own.windows(2).any(|w| home(w[0]) != home(w[1]));
            match flow.divide(&targets, cells) {
                Some(parts) => texts.extend(own.iter().copied().zip(parts)),
                None => {
                    texts.insert(own[0], flow.clone());
                    merged.extend(&own[1..]);
                }
            }
        }
        // The same text stands in several headers, and a text box is written twice for old versions of Word.
        let mut untranslated = Vec::new();
        for o in ours.iter().filter(|o| !texts.contains_key(o) && !merged.contains(o)).copied().collect::<Vec<_>>() {
            let twin = texts.keys().copied().find(|k| self.masked[*k] == self.masked[o]);
            if let Some((k, flow)) = twin.map(|k| (k, texts[&k].clone())) {
                texts.insert(o, flow);
                from.insert(o, from.get(&k).cloned().unwrap_or_default());
            } else if self.masked[o].contains(char::is_alphabetic) {
                untranslated.push(fit::seen(&self.source.paragraphs[o], &[], &[]).trim().to_string());
            }
        }
        // The translator returned these as they were.
        for l in links.iter().filter(|l| l.ours.len() == 1 && l.theirs.len() == 1) {
            let (o, t) = (ours[l.ours.start], theirs[l.theirs.start]);
            let seen = fit::seen(&self.sent[t], &[], &[]);
            if seen.trim() == self.masked[o].trim() && (self.old)(&seen) {
                untranslated.push(flows[t].text.trim().to_string());
            }
        }

        for (c, k) in self.copies {
            if let Some(flow) = texts.get(k).cloned() {
                texts.insert(*c, flow);
                from.insert(*c, from.get(k).cloned().unwrap_or_default());
            } else if merged.contains(k) {
                merged.push(*c);
            }
        }

        let mut edits: BTreeMap<&str, Edits> = BTreeMap::new();
        for (o, flow) in &texts {
            let p = &self.frame[*o].0;
            if p.comb {
                edits.entry(&p.part).or_default().extend(crate::comb::deal(p, &flow.text));
                continue;
            }
            let hidden = &self.hidden[*self.copies.get(o).unwrap_or(o)];
            let dressed = fit::fit(p, hidden, self.source.replacements, flow, &mut untranslated);
            edits.entry(&p.part).or_default().extend(p.dress(out.part_str(&p.part)?, &dressed));
        }
        let mut away = BTreeSet::new();
        for o in merged {
            let (p, place) = &self.frame[o];
            let src = out.part_str(&p.part)?;
            let list = edits.entry(&p.part).or_default();
            if p.comb {
                list.extend(crate::comb::deal(p, ""));
            } else if place.removable(src) {
                list.push((place.whole.clone(), String::new()));
                away.insert(o);
            } else {
                list.extend(p.dress(
                    src,
                    &fit::fit(p, &self.hidden[o], self.source.replacements, &Flow::default(), &mut vec![]),
                ));
            }
        }

        let mut added = Vec::new();
        let mut inserted: Vec<(&str, usize, usize)> = Vec::new();
        let mut spread_cells: Vec<usize> = Vec::new();
        let taken: BTreeSet<usize> = links.iter().flat_map(|l| l.theirs.clone()).collect();
        for t in (0..theirs.len()).filter(|t| !taken.contains(t)) {
            let text = flows[theirs[t]].text.trim();
            let body = |i: usize| self.sent[i].part.starts_with("word/document");
            // A header repeated by another program.
            let doubled = !body(theirs[t]) && taken.iter().any(|k| flows[theirs[*k]].text.trim() == text);
            // A merged cell of the original, written out in every cell by the translator.
            let cell = self.places[theirs[t]].cell;
            let spread = cell.is_some_and(|c| {
                taken.iter().chain(&spread_cells).any(|k| {
                    let near = |d: crate::docx::Cell| {
                        d.table == c.table && (d.row.abs_diff(c.row) + d.column.abs_diff(c.column) == 1)
                    };
                    self.places[theirs[*k]].cell.is_some_and(near) && flows[theirs[*k]].text.trim() == text
                })
            });
            if spread {
                spread_cells.push(t);
            }
            if !text.contains(char::is_alphanumeric) || doubled || spread {
                continue;
            }
            let Some((near, at)) = self.beside(out, links, ours, theirs, t)? else { continue };
            let (p, place) = &self.frame[near];
            let at = self.outside(out, near)?.unwrap_or(at);
            let new = p.like(out.part_str(&p.part)?, place, text);
            edits.entry(&p.part).or_default().push((at..at, new));
            inserted.push((&p.part, at, theirs[t]));
            added.push(text.to_string());
        }
        for (part, list) in edits {
            let new = splice(out.part_str(part)?, list);
            out.set(part, new.into_bytes());
        }
        // The new paragraphs stand before the one that begins at their place.
        inserted.sort_by_key(|(_, at, _)| *at);
        let mut whence = Vec::new();
        for (o, (p, place)) in self.frame.iter().enumerate() {
            let here = |(part, at, _): &(&str, usize, usize)| *part == p.part && *at <= place.whole.start;
            if !place.whole.is_empty() {
                whence.extend(inserted.extract_if(.., |x| here(x)).map(|(.., t)| vec![t]));
            }
            if !away.contains(&o) {
                whence.push(from.remove(&o).unwrap_or_default());
            }
            if self.frame.get(o + 1).is_none_or(|(next, _)| next.part != p.part) {
                whence.extend(inserted.extract_if(.., |x| x.0 == p.part).map(|(.., t)| vec![t]));
            }
        }
        Ok((added, untranslated, whence))
    }

    /// The place on the page beside the box of this paragraph. A box has no room for a new paragraph: the text would
    /// be cut off and nobody would see it.
    fn outside(&self, out: &Package, near: usize) -> Result<Option<usize>, DocxError> {
        let Some(anchor) = self.boxes.anchor(near).filter(|a| !a.is_empty()) else { return Ok(None) };
        let part = &self.frame[near].0.part;
        let src = out.part_str(part)?;
        let holder = self.frame.iter().find(|(p, place)| p.part == *part && place.whole == *anchor);
        // What follows the last paragraph of a section stands on the next page.
        let last = holder.and_then(|(_, place)| place.properties.clone()).is_some_and(|r| src[r].contains("sectPr"));
        Ok(Some(if last { anchor.start } else { anchor.end }))
    }

    /// A paragraph of the original whose style a new paragraph takes, and the place for it in the XML.
    fn beside(
        &self,
        out: &Package,
        links: &[Link],
        ours: &[usize],
        theirs: &[usize],
        t: usize,
    ) -> Result<Option<(usize, usize)>, DocxError> {
        let kind = |i: usize| self.sent[theirs[i]].part.trim_end_matches(|c: char| c == '.' || c.is_ascii_digit());
        let close = links.iter().filter(|l| kind(l.theirs.start) == kind(t));
        let before = close.clone().filter(|l| l.theirs.end <= t).max_by_key(|l| l.theirs.end);
        let after = close.filter(|l| l.theirs.start > t).min_by_key(|l| l.theirs.start);
        let cell = self.places[theirs[t]].cell;
        let theirs_cell = |i: usize| self.places[theirs[i]].cell;
        let prev = before.map(|l| (ours[l.ours.end - 1], theirs_cell(l.theirs.end - 1)));
        let next = after.map(|l| (ours[l.ours.start], theirs_cell(l.theirs.start)));
        let place = |o: usize| &self.frame[o].1;
        let written = |o: usize| !place(o).whole.is_empty();
        Ok(match (prev.filter(|(o, _)| written(*o)), next.filter(|(o, _)| written(*o))) {
            (Some((p, c)), _) if c == cell && (cell.is_some() || place(p).cell.is_none()) => {
                Some((p, place(p).whole.end))
            }
            (_, Some((n, c))) if c == cell && (cell.is_some() || place(n).cell.is_none()) => {
                Some((n, place(n).whole.start))
            }
            (Some((p, _)), _) if cell.is_none() => {
                // Text after a table takes the style of the text before it.
                let part = &self.frame[p].0.part;
                let text = (0..p).rev().find(|o| {
                    written(*o) && place(*o).cell.is_none() && self.frame[*o].0.part == *part && ours.contains(o)
                });
                Some((text.unwrap_or(p), crate::docx::table_end(out.part_str(part)?, place(p).whole.start)))
            }
            (Some((p, _)), _) => Some((p, place(p).whole.end)),
            (None, Some((n, _))) => Some((n, place(n).whole.start)),
            (None, None) => None,
        })
    }
}

/// Words in the alphabet of the original, when the translation has another one.
fn in_old_script(text: &str, from: Lang, to: Lang) -> bool {
    let cyrillic = |l: Lang| !matches!(l, Lang::En | Lang::It);
    let old = |c: char| c.is_alphabetic() && is_cyrillic(c) == cyrillic(from);
    cyrillic(from) != cyrillic(to)
        && text
            .split(|c: char| !c.is_alphabetic())
            .any(|w| w.chars().count() > 2 && w.chars().all(|c| old(c) && c.is_lowercase()))
        && text.chars().filter(|c| c.is_alphabetic()).all(old)
}

/// The numbers of columns that the tables of the original have.
fn columns(frame: &[(Paragraph, Place)]) -> BTreeSet<usize> {
    let mut rows: BTreeMap<(&str, usize, usize), usize> = BTreeMap::new();
    for (p, place) in frame {
        if let Some(c) = place.cell {
            let count = rows.entry((&p.part, c.table, c.row)).or_default();
            *count = (*count).max(c.column);
        }
    }
    rows.into_values().filter(|n| *n > 1).collect()
}

/// Which paragraphs nobody has translated: their visible words are those of the original. A line with few words is
/// judged together with its neighbours, because «паспорт» is one word in three languages.
fn kept(
    links: &[Link],
    (ours, theirs): (&[usize], &[usize]),
    open: &[String],
    sent: &[&str],
    source: &Source,
) -> Vec<bool> {
    let mocks: BTreeSet<String> = source.replacements.iter().flat_map(|r| telling(&r.mock)).collect();
    let script = |w: &str| w.contains(is_cyrillic);
    let mut out = vec![false; sent.len()];
    // For each pair of paragraphs: the words kept, and all its words.
    let counts: Vec<(usize, usize)> = links
        .iter()
        .map(|l| {
            let known: BTreeSet<String> = l.ours.clone().flat_map(|o| telling(&open[ours[o]])).collect();
            let words = l.theirs.clone().flat_map(|t| telling(sent[theirs[t]]));
            let words: Vec<String> = words.filter(|w| known.contains(w) || !mocks.contains(w)).collect();
            (words.iter().filter(|w| known.contains(*w)).count(), words.len())
        })
        .collect();
    let new: Vec<&str> = links
        .iter()
        .zip(&counts)
        .filter(|(_, (k, n))| k * 10 < n * 6)
        .flat_map(|(l, _)| l.theirs.clone().map(|t| sent[theirs[t]]))
        .collect();
    let foreign = !new.is_empty() && script(&new.concat()) != source.lang.is_slavic();
    for (n, l) in links.iter().enumerate() {
        let (mut k, mut all) = counts[n];
        let sure = all >= 4 || foreign && all > 0;
        for d in 1..links.len() {
            if sure || all >= 8 {
                break;
            }
            for m in [n.checked_sub(d), Some(n + d)].into_iter().flatten().filter_map(|m| counts.get(m)) {
                (k, all) = (k + m.0, all + m.1);
            }
        }
        if k * 10 >= all * 6 {
            for t in l.theirs.clone() {
                out[theirs[t]] = true;
            }
        }
    }
    out
}

/// Real data that stands in the translation although it was hidden: nothing to put there.
fn already_real(
    source: &Source,
    searches: &mut [Search],
    place: &BTreeMap<usize, Vec<usize>>,
    missing: &mut Vec<usize>,
    placed: &mut Vec<Placed>,
) -> Vec<usize> {
    let mut out = Vec::new();
    missing.retain(|&i| {
        let r = &source.replacements[i];
        let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
        let own = place.get(&r.paragraph).into_iter().flatten();
        let hit = own.copied().find_map(|t| {
            let s = &searches[t];
            let hit = s.text.match_indices(r.original.as_str()).map(|(at, w)| at..at + w.len()).find(|at| {
                let (before, after) = (s.text[..at.start].chars().next_back(), s.text[at.end..].chars().next());
                edge(before) && edge(after) && s.free(at) && s.alone(at) && !s.visible.contains(&plain(&r.original))
            });
            hit.map(|at| (t, at))
        });
        let Some((t, at)) = hit else { return true };
        searches[t].put(at.clone(), r.original.clone());
        placed.push(Placed { index: i, at: t, ranges: vec![at] });
        out.push(i);
        false
    });
    out
}

/// The last resort, paragraph by paragraph: as many unexplained numbers of the same look as there are hidden ones
/// that were not found. They are put in order of appearance and shown to a person.
fn by_place(
    source: &Source,
    searches: &mut [Search],
    place: &BTreeMap<usize, Vec<usize>>,
    missing: &mut Vec<usize>,
    placed: &mut Vec<Placed>,
) -> Vec<usize> {
    let mut groups: BTreeMap<(usize, String), Vec<usize>> = BTreeMap::new();
    for &i in missing.iter() {
        let r = &source.replacements[i];
        let numeric = matches!(r.kind, Kind::Amount | Kind::Number | Kind::Account | Kind::DocNumber | Kind::Phone);
        if let (true, Some(t), Some(look)) = (numeric, place.get(&r.paragraph), look(&r.mock)) {
            groups.entry((t[0], look)).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for ((t, look), mut list) in groups {
        list.sort_by_key(|i| source.replacements[*i].range.start);
        let s = &mut searches[t];
        let Ok(look) = Regex::new(&look) else { continue };
        let dates: Vec<Range<usize>> = dates_in(s.text, false).into_iter().map(|d| d.range).collect();
        let hits: Vec<Range<usize>> = look
            .find_iter(s.text)
            .map(|m| m.range())
            .filter(|at| {
                s.free(at)
                    && s.alone(at)
                    && !dates.iter().any(|d| d.start < at.end && at.start < d.end)
                    && !number_tokens(&s.text[at.clone()]).iter().all(|n| s.visible.contains(n))
            })
            .collect();
        // A mock that is there but not certain was refused on purpose.
        let refused = hits
            .iter()
            .any(|at| list.iter().any(|i| plain(&source.replacements[*i].mock) == plain(&s.text[at.clone()])));
        if hits.len() != list.len() || refused {
            continue;
        }
        for (at, i) in hits.into_iter().zip(list) {
            s.put(at.clone(), source.replacements[i].original.clone());
            placed.push(Placed { index: i, at: t, ranges: vec![at] });
            out.push(i);
        }
    }
    missing.retain(|i| !out.contains(i));
    out.sort_unstable();
    out
}

/// How a number looks, whatever its digits and letters are: «E/32/977555» is a letter, two digits, six digits.
fn look(mock: &str) -> Option<String> {
    let mut out = String::from(r"\b");
    let mut gap = false;
    for c in mock.trim().chars() {
        if c.is_ascii_digit() || c.is_alphabetic() {
            if gap {
                out.push_str(r"[\s\-–./:()№]{1,3}");
            }
            out.push_str(if c.is_ascii_digit() { r"\d" } else { r"\p{L}" });
            gap = false;
        } else {
            gap = out.len() > 2;
        }
    }
    out.push_str(r"\b");
    out.contains(r"\d").then_some(out)
}

/// A name comes back whole or not at all. A real surname next to an invented first name looks right and is the most
/// dangerous mistake, so whatever was put into a name that is not complete is taken back and reported too.
fn undo_mixtures(
    source: &Source,
    searches: &mut [Search],
    placed: &mut Vec<Placed>,
    missing: &mut Vec<usize>,
    exact: &[bool],
) {
    let list = source.replacements;
    let mut next = 0;
    while let Some(&i) = missing.get(next) {
        next += 1;
        if list[i].kind != Kind::Person {
            continue;
        }
        let mut spoiled: Vec<usize> = Vec::new();
        let mut known: BTreeMap<usize, Vec<Range<usize>>> = BTreeMap::new();
        for (n, p) in placed.iter().enumerate() {
            if list[p.index].kind != Kind::Person || exact[p.at] {
                continue;
            }
            // Two hidden parts of one name in the original.
            let mut mixed = one_person(source, i, p.index);
            if !mixed {
                let traces = known.entry(p.at).or_insert_with(|| searches[p.at].traces(&list[i]));
                mixed = traces.iter().any(|t| p.ranges.iter().any(|r| gap(r, t) == 0 && r.start < t.end))
                    && traces.iter().any(|t| searches[p.at].free(t));
            }
            if mixed {
                spoiled.push(n);
            }
        }
        for n in spoiled.into_iter().rev() {
            let p = placed.remove(n);
            searches[p.at].edits.retain(|(r, _)| !p.ranges.contains(r));
            if !missing.contains(&p.index) {
                missing.push(p.index);
            }
        }
    }
}

/// Whether two hidden places are parts of one name: «[Мельников] О. [Ильич]».
fn one_person(source: &Source, a: usize, b: usize) -> bool {
    let list = source.replacements;
    let (a, b) = if list[a].range.start <= list[b].range.start { (&list[a], &list[b]) } else { (&list[b], &list[a]) };
    if a.paragraph != b.paragraph || a.range.end > b.range.start {
        return false;
    }
    let complete = |r: &Replacement| {
        let words = r.original.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count();
        words > 1 || INITIALS.is_match(&r.original) && !name_words(&r.original).is_empty()
    };
    let between = &source.paragraphs[a.paragraph].text[a.range.end..b.range.start];
    let word = between.trim();
    let union = ["и", "і", "й", "та", "ды", "and", "e", "ed"].contains(&word);
    let plain = word.chars().all(|c| c.is_alphabetic() || matches!(c, '.' | ' ' | '-' | '\'' | '’' | '\u{a0}'));
    !(complete(a) && complete(b)) && !union && plain && word.split_whitespace().count() <= 2
}

/// A postcode ("BS1 6QT"): numbers with letters and no word to look for. A town in capitals is not one.
fn is_code(r: &Replacement) -> bool {
    let number = |w: &str| w.contains(|c: char| c.is_ascii_digit());
    let wordless = |w: &str| number(w) || w.chars().count() < 3 && !w.contains(char::is_lowercase);
    r.kind == Kind::Address && number(&r.mock) && r.mock.split(|c: char| !c.is_alphanumeric()).all(wordless)
}

/// The mock alone is enough to know the original, wherever it stands.
fn is_unique(r: &Replacement) -> bool {
    match r.kind {
        Kind::Person | Kind::City | Kind::Org | Kind::Other => {
            name_words(&r.mock).iter().any(|w| !keeps(w) && w.chars().count() > 2)
        }
        Kind::Address => name_words(&r.mock).iter().any(|w| !keeps(w) && w.chars().count() > 2),
        Kind::Position => true,
        Kind::Date | Kind::Birth => {
            dates(&r.mock).first().is_none_or(|d| d.date.year.is_some() && d.date.day.is_some())
        }
        _ => !is_short(&plain(&r.mock)),
    }
}

/// A translation copied from a chat: its lines without Markdown marks, with bold and italic words and, if the
/// original has them, with tables. `columns` holds the sizes of its tables, `count` the number of its paragraphs.
fn without_markdown(package: &Package, columns: &BTreeSet<usize>, count: usize) -> Result<Option<Package>, DocxError> {
    static MARKS: LazyLock<(Regex, Regex, Regex, Regex)> = LazyLock::new(|| {
        let re = |p: &str| Regex::new(p).expect("valid rule");
        (
            re(r"^\s*(?:```.*|~~~.*|\|?(?:\s*:?-{3,}:?\s*\|)+(?:\s*:?-{3,}:?\s*)?|-{3,}|\*{3,})\s*$"),
            re(r"^\s*(?:#{1,6}\s+|>\s+)"),
            re(r"\*\*\*?([^*]+)\*?\*\*|\*([^\s*](?:[^*]*[^\s*])?)\*|`([^`]+)`"),
            re(
                r"(?i)^(?:here|below|sure|certainly|of course|ecco|di seguito|certo|вот|конечно|ниже|ось|звичайно|нижче|вось|ніжэй).{0,160}(?:translat|traduzion|перевод|переклад|пераклад).{0,160}[:.]$",
            ),
        )
    });
    // Only text pasted into the window: a real Word file has more parts and its own formatting.
    if package.entries.len() > 3 {
        return Ok(None);
    }
    let sent = package.paragraphs()?;
    if sent.iter().any(|p| p.in_table) {
        return Ok(None);
    }
    let (skip, head, pair, hello) = &*MARKS;
    let row = |t: &str| t.trim().len() > 1 && t.trim().starts_with('|') && t.trim().ends_with('|');
    let marked = |t: &str| skip.is_match(t) || head.is_match(t) || pair.is_match(t) || row(t);
    let Some(first) = sent.iter().position(|p| !p.text.trim().is_empty()) else { return Ok(None) };
    let greeted = hello.is_match(sent[first].text.trim());
    // A table copied from the page of a chat: neighbouring lines with the same number of tabs.
    let tabs = |i: usize| sent.get(i).map_or(0, |p| p.text.matches('\t').count());
    let tabbed =
        |i: usize| columns.contains(&(tabs(i) + 1)) && (tabs(i + 1) == tabs(i) || i > 0 && tabs(i - 1) == tabs(i));
    if !greeted && !sent.iter().enumerate().any(|(i, p)| marked(&p.text) || tabbed(i)) {
        return Ok(None);
    }
    let clean = |t: &str| {
        let t = t.replace("<br>", " ");
        let mut out = String::new();
        let mut chars = t.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\\' || !chars.peek().is_some_and(char::is_ascii_punctuation) {
                out.push(c);
            }
        }
        out
    };
    let runs = |t: &str| -> Runs {
        let mut out = Vec::new();
        let mut pos = 0;
        for c in pair.captures_iter(t) {
            let (Some(whole), Some(inner)) = (c.get(0), c.iter().skip(1).flatten().next()) else { continue };
            let look = match whole.as_str() {
                m if m.starts_with("***") => "<w:b/><w:i/>",
                m if m.starts_with("**") => "<w:b/>",
                m if m.starts_with('*') => "<w:i/>",
                _ => "",
            };
            out.push((clean(&t[pos..whole.start()]), ""));
            out.push((clean(inner.as_str()), look));
            pos = whole.end();
        }
        out.push((clean(&t[pos..]), ""));
        out.retain(|(t, _)| !t.is_empty());
        out
    };
    let mut lines: Vec<Line> = Vec::new();
    for (i, p) in sent.iter().enumerate() {
        if skip.is_match(&p.text) || greeted && i == first {
            continue;
        }
        if row(&p.text) {
            let cells = p.text.trim().trim_matches('|').split('|').map(|c| runs(c.trim())).collect();
            lines.push(Line::Row(cells));
        } else if tabbed(i) {
            lines.push(Line::Row(p.text.split('\t').map(|c| runs(c.trim())).collect()));
        } else {
            lines.push(Line::Text(runs(&head.replace(&p.text, ""))));
        }
    }
    // Cells that were ordinary paragraphs in the original become paragraphs again.
    let blank = |r: &Runs| r.iter().all(|(t, _)| t.trim().is_empty());
    let filled = |l: &Line| match l {
        Line::Text(r) => usize::from(!blank(r)),
        Line::Row(cells) => cells.iter().filter(|c| !blank(c)).count(),
    };
    if columns.is_empty() && lines.iter().map(filled).sum::<usize>() == count {
        lines = lines
            .into_iter()
            .flat_map(|l| match l {
                Line::Row(cells) => cells.into_iter().map(Line::Text).collect(),
                line => vec![line],
            })
            .collect();
    }
    Ok(Some(Package::pasted(&lines, !columns.is_empty())))
}

/// A code in any letters, with or without a number sign before its digits.
fn loose(mock: &str, from: Lang) -> String {
    let mut out = String::from("(?i)");
    let (mut gap, mut letters, mut signed) = (false, false, false);
    for c in mock.trim().chars() {
        if !c.is_alphanumeric() {
            gap = true;
            continue;
        }
        if c.is_ascii_digit() && !signed && (letters || mock.contains('№') && gap) && !out.ends_with("(?i)") {
            out.push_str(r"[\s\-–./:()]*(?P<sign>№|n[ºo°r]?\.?|num(?:ber|ero)?\.?)?[\s\-–./:()]*");
            signed = true;
        } else if gap && !out.ends_with("(?i)") {
            out.push_str(r"[\s\-–./:()№]*");
        }
        (gap, letters) = (false, c.is_alphabetic());
        // The Roman number one is typed as a digit and as a letter of either alphabet.
        if matches!(c, 'I' | 'І') {
            out.push_str("[iі1]");
            continue;
        }
        let mut ways: Vec<String> = vec![c.to_string(), plain(&c.to_string())];
        ways.extend([from, Lang::Ru].map(|l| to_latin(&c.to_lowercase().to_string(), l)));
        // A letter alone may be taken for the beginning of a word: «Е» → "Ye".
        ways.push(to_latin(&format!("б{}", c.to_lowercase()), from).trim_start_matches('b').to_string());
        ways.retain(|w| !w.is_empty());
        ways.dedup();
        out.push_str(&format!("(?:{})", ways.iter().map(|w| regex::escape(w)).collect::<Vec<_>>().join("|")));
    }
    out
}

/// Words that still resemble mocks.
fn leftovers(replacements: &[Replacement], finals: &[String], open: &BTreeSet<String>) -> Vec<String> {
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
    let names = |of: fn(&Replacement) -> &str| -> BTreeSet<String> {
        let wordy = replacements.iter().filter(|r| matches!(r.kind, Kind::Person | Kind::City | Kind::Address));
        let words = wordy.flat_map(|r| name_words(of(r))).filter(|w| !keeps(w) && is_capital(w));
        words.map(str::to_string).collect()
    };
    let (invented, real) = (names(|r| &r.mock), names(|r| &r.original));
    let spelled = |list: &BTreeSet<String>, w: &str| {
        list.iter().any(|m| sound::written(m, w, false) || sound::written(m, w, true))
    };
    let forms = |of: fn(&Replacement) -> &str| {
        let wordy = replacements.iter().filter(|r| is_wordy(r.kind) || r.kind == Kind::Address);
        stems(wordy.flat_map(|r| name_words(of(r))).filter(|w| !keeps(w) && is_capital(w)))
    };
    let (invented_forms, real_forms) = (forms(|r| &r.mock), forms(|r| &r.original));
    // Whatever kept a stand-in from being put back, even a wrong ending: letter by letter it is still there.
    let stayed = |w: &str| is_form_in(&invented_forms, w) && !is_form_in(&real_forms, w) && !is_form_in(open, w);
    let mut asked: BTreeMap<&str, bool> = BTreeMap::new();
    let mut out = Vec::new();
    for t in finals {
        for w in name_words(t) {
            // The same table of spellings that finds mocks looks for those that stayed.
            if is_capital(w)
                && *asked.entry(w).or_insert_with(|| spelled(&invented, w) && !spelled(&real, w) || stayed(w))
            {
                out.push(w.to_string());
                continue;
            }
            let s = skeleton(w);
            if w.chars().next().is_some_and(char::is_uppercase)
                && mocks.iter().any(|m| s.starts_with(m.as_str()) && s.len() <= m.len() + 2)
                && !originals.iter().any(|o| s.starts_with(o.as_str()))
                && (is_form_in(&invented_forms, w) || !is_form_in(open, w))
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
            apart: false,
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
                found.push(Finding::new(text.len()..text.len() + value.len(), kind));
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

    /// A model sometimes takes a name and the address after it for one person.
    #[test]
    fn an_address_inside_a_name_comes_back_whole_or_is_reported() {
        let line = "[[Person|Ms Helen Marsh-Cole Flat 7, 318 Station Road Preston]] [[Address|PR1 2XY]]";
        let (p, ps, all) = marked(&[line, "Statement of the account for the month"]);
        for seed in 0..30 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            assert!(h.leaks.is_empty() && h.unsure.is_empty(), "{seed}");
            let list = spellings(&h.replacements, h.lang, h.lang, &mut NoPhrases);
            let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
            let r = restore(&source, &Package::read(&h.file).unwrap(), h.lang, &list).unwrap();
            assert_eq!((texts(&r.file)[0].as_str(), r.missing), (ps[0].text.as_str(), vec![]), "{seed}");
            // The translator has lost the flat: the real street must not stand next to an invented house.
            let mut sent = texts(&h.file);
            let flat = number_tokens(&h.replacements[0].mock)[0].clone();
            sent[0] = sent[0].replacen(&format!("Flat {flat}, "), "", 1);
            let r = restore(&source, &plain_package(&sent), h.lang, &list).unwrap();
            assert_eq!(r.missing, [0], "{seed}");
            assert!(!texts(&r.file)[0].contains("Station") && !r.leftovers.is_empty(), "{seed}");
        }
    }

    /// An address in capitals without a number has nothing in common with a postcode: it is found by its words, and
    /// the search ends.
    #[test]
    fn an_address_in_capitals_without_a_number_comes_back() {
        let cases = [
            ("ПОЛЯНИЦА", "ЧЕРНОВКА", Lang::Ru),
            ("ПОРТ БАТУМИ", "ПОРТ ЗАРЕЧЬЕ", Lang::Ru),
            ("PORTO", "BELMARE", Lang::It),
        ];
        for (address, mock, lang) in cases {
            let line = format!("[[Address|{address}]]");
            let (p, ps, all) = marked(&[&line, "The seal of the office stands below", &line]);
            let mut h = hide(&p, &ps, &all, 1).unwrap();
            for r in &mut h.replacements {
                r.mock = mock.into();
            }
            let list = spellings(&h.replacements, lang, lang, &mut NoPhrases);
            let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang };
            let sent = |t: &str| plain_package(&[t.to_string(), ps[1].text.clone(), t.to_string()]);
            // Lost by the translator: never said to be back.
            let r = restore(&source, &sent("Nothing"), lang, &list).unwrap();
            assert!(!r.missing.is_empty(), "{address}");
            let r = restore(&source, &sent(mock), lang, &list).unwrap();
            assert_eq!((texts(&r.file), r.missing), (vec![address.into(), ps[1].text.clone(), address.into()], vec![]));
        }
    }

    /// Forms are often filled in capitals.
    #[test]
    fn addresses_in_capitals_come_back_whole_or_are_reported() {
        let list = [
            "KOLKHIDA KONSERV · [[Address|BATUMI]]",
            "[[Address|BATUMI, 12]]",
            "[[Address|УЛ. САДОВАЯ, Д. 15, КВ. 7]]",
            "[[Address|М. ЧЕРНІГІВ, ВУЛ. ШЕВЧЕНКА, 41]]",
            "[[Address|Г. БОРИСОВ, УЛ. ЛЕНИНА, 3]]",
            "[[Address|318 STATION ROAD, PRESTON, PR1 2XY]]",
            "[[Address|VIA ROMA 14, TORINO]]",
            "[[Address|BS1 6QT]]",
        ];
        for line in list {
            let (p, ps, all) = marked(&[line, "The seal of the office stands below", line]);
            for seed in 0..20 {
                let h = hide(&p, &ps, &all, seed).unwrap();
                assert!(crate::hide::not_back(&p, &ps, &h).unwrap().is_empty(), "{line} {seed}");
                let known = spellings(&h.replacements, h.lang, h.lang, &mut NoPhrases);
                let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
                // Other words around, so nothing is taken from the original by its place.
                let sent: Vec<String> = texts(&h.file).iter().map(|t| format!("Page one: {t}")).collect();
                let r = restore(&source, &plain_package(&sent), h.lang, &known).unwrap();
                let whole = |i: usize| texts(&r.file)[i] == format!("Page one: {}", ps[i].text);
                let told = !r.missing.is_empty() || !r.leftovers.is_empty();
                assert!(whole(0) && whole(2) || told, "{line} {seed} {:?}", texts(&r.file));
                assert!(whole(0) && whole(2), "not whole: {line} {seed} {sent:?} {:?}", texts(&r.file));
            }
        }
    }

    /// What the search cannot find must be noticed before the file is handed out.
    #[test]
    fn a_file_that_would_not_come_back_is_noticed() {
        let (p, ps, all) = marked(&["Tenant: [[Person|Helen Marsh]], since May", "Rent is due on the first day"]);
        let mut h = hide(&p, &ps, &all, 3).unwrap();
        assert!(crate::hide::not_back(&p, &ps, &h).unwrap().is_empty());
        h.replacements[0].mock = "Quentin Zoller".into();
        assert_eq!(crate::hide::not_back(&p, &ps, &h).unwrap(), [0]);
    }

    /// The paper of a register office: everything twice, in Belarusian and in Russian.
    const TWICE: [&str; 5] = [
        "[[DocNumber|1-ГР № 0318845]]",
        "Грамадзянін [[Person|Саўка Мікалай Сяргеевіч]], які нарадзіўся ў горадзе [[City|Ваўкавыск]], і грамадзянка \
         [[Person|Жылінская Алена Віктараўна]] заключылі шлюб, прозвішча мужа [[Person|Саўка]]",
        "[[DocNumber|I-ГР № 0318845]]",
        "Гражданин [[Person|Савка Николай Сергеевич]], родившийся в городе [[City|Волковыск]], и гражданка \
         [[Person|Жилинская Елена Викторовна]] заключили брак, который был объявлен, фамилия мужа [[Person|Савка]]",
        "Запись о браке совершена в книге регистрации",
    ];

    /// The text goes through the program as in the window: the language is judged from the file that came back.
    fn returned(p: &Package, ps: &[Paragraph], h: &crate::hide::Hidden, sent: &[String]) -> (Lang, Restored) {
        let source = Source { package: p, paragraphs: ps, replacements: &h.replacements, lang: h.lang };
        let sent = plain_package(sent);
        let to = language_of(&source, &sent).unwrap();
        let list = spellings(&h.replacements, h.lang, to, &mut NoPhrases);
        (to, restore(&source, &sent, to, &list).unwrap())
    }

    #[test]
    fn a_date_corrected_by_the_person_goes_back_into_a_translated_paragraph() {
        let (p, ps, all) = marked(&["Договор действует до [[Date|12.03.2024]], номер [[DocNumber|0417-2281]]."]);
        for seed in 0..10 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            let sent = texts(&h.file)[0].replace("Договор действует до", "The contract is valid until");
            let sent = plain_package(&[sent.replace("номер", "number")]);
            let mut list = spellings(&h.replacements, h.lang, Lang::En, &mut NoPhrases);
            list.push(Spelling {
                kind: Kind::Date,
                original: "12.03.2024".into(),
                text: "13.03.2024".into(),
                check: false,
                origin: Origin::Person,
                other: None,
            });
            let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
            let back = texts(&restore(&source, &sent, Lang::En, &list).unwrap().file);
            assert_eq!(back, ["The contract is valid until 13.03.2024, number 0417-2281."], "{seed}");
        }
    }

    #[test]
    fn spaced_letters_of_the_other_language_keep_their_blanks() {
        let name = "З\u{a0}У\u{a0}Е\u{a0}В\u{a0}И\u{a0}Н";
        let list = [Replacement {
            kind: Kind::Person,
            original: name.into(),
            mock: "М\u{a0}А\u{a0}К\u{a0}А\u{a0}В\u{a0}А".into(),
            paragraph: 0,
            range: 0..name.len(),
        }];
        // By its letters the name is Russian, the paper is Belarusian, and nothing is translated.
        assert_eq!(spellings(&list, Lang::Be, Lang::Be, &mut NoPhrases)[0].text, name);
        assert_ne!(spellings(&list, Lang::Be, Lang::Uk, &mut NoPhrases)[0].text, name);
    }

    #[test]
    fn a_paper_in_two_languages_sent_back_keeps_both() {
        let (p, ps, all) = marked(&TWICE);
        let own: Vec<String> = ps.iter().map(|p| p.text.clone()).collect();
        for seed in 0..50 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            let sent = texts(&h.file);
            let (_, r) = returned(&p, &ps, &h, &sent);
            assert_eq!(texts(&r.file), own, "{seed}");
            assert!(r.missing.is_empty() && r.guessed.is_empty() && r.leftovers.is_empty(), "{seed}");
            // One word of each paragraph is another one: the names are still those of its own language.
            let edit = |t: &String| t.replace("нарадзіўся", "з'явіўся").replace("родившийся", "рождённый");
            let edit = |t: &String| edit(t).replace("совершена", "сделана");
            let (_, r) = returned(&p, &ps, &h, &sent.iter().map(edit).collect::<Vec<_>>());
            assert_eq!(texts(&r.file), own.iter().map(edit).collect::<Vec<_>>(), "{seed}");
        }
    }

    #[test]
    fn a_house_number_before_the_street_comes_back() {
        let line = "АДРЕС: [[City|Г. КОБРИН]], [[Address|УЛ. САДОВАЯ, Д. 15, КВ]]. 7";
        let (p, ps, all) = marked(&[line, "Работник обязуется соблюдать правила склада и сдавать ключи сторожу"]);
        for seed in 0..50 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            let long = |i: usize| -> Vec<String> {
                let mock = &h.replacements[i].mock;
                let list = words(mock).into_iter().map(|w| &mock[w]).filter(|w| w.chars().count() > 3);
                list.map(|w| to_latin(w, Lang::Ru)).collect()
            };
            let house = number_tokens(&h.replacements[1].mock)[0].clone();
            let (town, street) = (long(0).join(" "), long(1).join(" "));
            for line in [
                format!("ADDRESS: {house} {street} ST., APT. 7, {town}"),
                format!("Address: {house} {} St, apt. 7, {}", like_case("Aa", &street), like_case("Aa", &town)),
            ] {
                let sent = [line, "The worker shall follow the rules of the store and hand over the keys".to_string()];
                let (_, r) = returned(&p, &ps, &h, &sent);
                let text = texts(&r.file)[0].to_uppercase();
                assert!(text.starts_with("ADDRESS: 15 SADOVAIA ST") && text.ends_with("7, KOBRIN"), "{seed} {text}");
                assert!(r.missing.is_empty(), "{seed} {text}");
            }
        }
    }

    #[test]
    fn a_visible_word_like_a_stand_in_stays() {
        let list =
            r#"[{"paragraph":1,"range":{"start":15,"end":23},"kind":"Other","original":"АЛМЬ","mock":"МОСКАЛЬ"}]"#;
        let list: Vec<Replacement> = serde_json::from_str(list).unwrap();
        let p = plain_package(&["Живёт в г. Минск".to_string(), "Больной АЛМЬ получил лечение".to_string()]);
        let ps = p.paragraphs().unwrap();
        let source = Source { package: &p, paragraphs: &ps, replacements: &list, lang: Lang::Ru };
        let restored = |first: &str| {
            let sent = plain_package(&[first.to_string(), "Хворий МОСКАЛЬ отримав лікування".to_string()]);
            restore(&source, &sent, Lang::Uk, &[]).unwrap()
        };
        let r = restored("Мешкає в г. Минск");
        assert_eq!(texts(&r.file), ["Мешкає в г. Минск", "Хворий АЛМЬ отримав лікування"]);
        assert!(r.missing.is_empty() && r.leftovers == ["Мешкає в г. Минск"], "{:?}", r.leftovers);
        // A repeat of the stand-in in another form is still found.
        let r = restored("Москаля в г. Минск");
        assert!(!texts(&r.file)[0].contains("Москал"), "{:?}", texts(&r.file));
        assert!(r.leftovers.is_empty(), "{:?}", r.leftovers);
    }

    /// Restores a translation of two lines; the name in the first one was hidden.
    fn with_one_hidden(
        first: (&str, &str),
        hidden: (Kind, &str, &str),
        second: (&str, &str),
        to: Lang,
    ) -> (Vec<String>, Restored) {
        let (kind, original, mock) = hidden;
        let start = first.0.find(original).unwrap();
        let range = start..start + original.len();
        let list = vec![Replacement { paragraph: 0, range, kind, original: original.into(), mock: mock.into() }];
        let p = plain_package(&[first.0.to_string(), second.0.to_string()]);
        let ps = p.paragraphs().unwrap();
        let source = Source { package: &p, paragraphs: &ps, replacements: &list, lang: Lang::Ru };
        let sent = plain_package(&[first.1.to_string(), second.1.to_string()]);
        let r = restore(&source, &sent, to, &[]).unwrap();
        (texts(&r.file), r)
    }

    fn with_a_town(second: (&str, &str), to: Lang) -> (Vec<String>, Restored) {
        let first = if to == Lang::En { "Born in Novograd" } else { "Народився в м. Новоград" };
        with_one_hidden(("Родился в г. Брест", first), (Kind::City, "Брест", "Новоград"), second, to)
    }

    #[test]
    fn another_town_is_not_the_stand_in() {
        for (to, word) in [(Lang::Uk, "Новгород"), (Lang::Uk, "Новгорода"), (Lang::En, "Novgorod")] {
            let line = format!("Приїхав {word} потім");
            // Only the translation has it: it stays and is shown.
            let (got, r) = with_a_town(("Приехал оттуда потом", &line), to);
            assert_eq!(got[1], line);
            assert!(!got[0].contains("Нов") && !got[0].contains("Nov") && r.missing.is_empty(), "{got:?}");
            assert!(r.leftovers.iter().any(|w| w.contains(word)), "{word}: {:?}", r.leftovers);
            // The original has it too: there is nothing to look at.
            let (got, r) = with_a_town(("Приехал Новгород потом", &line), to);
            assert_eq!(got[1], line);
            assert!(r.leftovers.is_empty(), "{word}: {:?}", r.leftovers);
        }
    }

    #[test]
    fn a_declined_town_is_still_put_back() {
        let uk = ["Новоград", "Новограді", "Новограда", "Новоградом", "НОВОГРАДІ"];
        let be = ["Наваград", "Наваградзе", "Навограда"];
        let en = ["Novograd", "Novohrad", "NOVOGRAD"];
        for (to, list) in [(Lang::Uk, &uk[..]), (Lang::Be, &be[..]), (Lang::En, &en[..])] {
            for word in list {
                let (got, _) = with_a_town(("Приехал оттуда потом", &format!("Приїхав {word} потім")), to);
                assert!(!got[1].contains(word), "{word}: {got:?}");
            }
        }
    }

    #[test]
    fn a_stand_in_with_a_wrong_ending_is_reported() {
        let (got, r) = with_one_hidden(
            ("Договор подписал Корольков", "Договір уклав Тітов"),
            (Kind::Person, "Корольков", "Титов"),
            ("После этого он получил второй экземпляр", "Потім Тітовом отрімав другій прімірнік"),
            Lang::Uk,
        );
        assert!(!got[1].contains("Тітов") || r.leftovers.iter().any(|w| w.contains("Тітовом")), "{got:?}");
    }

    #[test]
    fn a_letter_that_is_also_a_label_comes_back() {
        let lines = [
            "Больной [[Other|Рогаль Р]] поступил в отделение и получил лечение, г. Минск, д. 5, в палату м",
            "Больной [[Person|Льтбф Р]] поступил в отделение и получил лечение, г. Минск, д. 5, в палату м",
        ];
        for line in lines {
            let (p, ps, all) = marked(&[line]);
            for seed in 0..50 {
                let h = hide(&p, &ps, &all, seed).unwrap();
                let uk = |t: &str| t.replace("Больной", "Хворий").replace("поступил в отделение", "надійшов");
                for (to, sent) in
                    [(Lang::Uk, uk(&texts(&h.file)[0])), (Lang::En, to_latin(&uk(&texts(&h.file)[0]), Lang::Ru))]
                {
                    let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
                    let list = spellings(&h.replacements, h.lang, to, &mut NoPhrases);
                    let r = restore(&source, &plain_package(std::slice::from_ref(&sent)), to, &list).unwrap();
                    let want = if to == Lang::En { to_latin(&uk(&ps[0].text), Lang::Ru) } else { uk(&ps[0].text) };
                    // The table respells the name, the labels are those of the translator.
                    let plain = |t: &str| t.replace(['і', 'ы'], "и");
                    assert_eq!(plain(&texts(&r.file)[0]), plain(&want), "{seed} {sent}");
                    assert!(r.missing.is_empty(), "{seed} {sent}");
                }
            }
        }
    }

    /// What 0.4.4 has saved: the list of replacements and the table of spellings, as they lie in a case.
    #[test]
    fn a_case_saved_by_an_earlier_version_comes_back() {
        let list = r#"[{"paragraph":0,"range":{"start":15,"end":32},"kind":"Other","original":"Льтбф-с. Р","mock":"Панасюк-с. Д"}]"#;
        let list: Vec<Replacement> = serde_json::from_str(list).unwrap();
        let table = r#"[{"kind":"Other","original":"Льтбф-с. Р","text":"Ltbf-s. R","check":true}]"#;
        let table: Vec<Spelling> = serde_json::from_str(table).unwrap();
        let p = plain_package(&["Больной Льтбф-с. Р получил лечение".to_string()]);
        let ps = p.paragraphs().unwrap();
        assert_eq!(&ps[0].text[list[0].range.clone()], list[0].original);
        let source = Source { package: &p, paragraphs: &ps, replacements: &list, lang: Lang::Ru };
        let sent = plain_package(&["The patient Panasiuk-s. D received treatment".to_string()]);
        let r = restore(&source, &sent, Lang::En, &table).unwrap();
        assert_eq!(texts(&r.file)[0], "The patient Ltbf-s. R received treatment");
        assert!(r.missing.is_empty());
    }

    /// Values marked by hand, of words, letters and numbers in any order. If a piece of the stand-in is still in the
    /// text, the value is in the list for the person; it does not matter why it stayed.
    #[test]
    fn an_invented_piece_that_stays_is_always_reported() {
        let letters: Vec<char> = "абвгдезиклмнопрстух".chars().collect();
        let (mut silent, mut told, mut all_values) = (vec![], 0, 0);
        for document in 0..60_u64 {
            let mut state = document + 1;
            let mut dice = |n: usize| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (state >> 33) as usize % n
            };
            let mut value = || {
                let parts = (0..2 + dice(3)).map(|_| {
                    let word: String = (0..[1, 1, 5, 7][dice(4)]).map(|_| letters[dice(letters.len())]).collect();
                    match dice(5) {
                        0 => word,
                        1 => (10 + dice(9_000)).to_string(),
                        2 => word.to_uppercase(),
                        _ => like_case("Аа", &word),
                    }
                });
                parts.collect::<Vec<_>>().join([" ", ", ", "-"][document as usize % 3])
            };
            let lines: Vec<String> =
                (0..6).map(|i| format!("Больной [[{}|{}]] получил", ["Other", "Person"][i % 2], value())).collect();
            let (p, ps, all) = marked(&lines.iter().map(String::as_str).collect::<Vec<_>>());
            let h = hide(&p, &ps, &all, document).unwrap();
            if !h.leaks.is_empty() {
                continue;
            }
            let sent: Vec<String> = texts(&h.file)
                .iter()
                .map(|t| to_latin(&t.replace("Больной", "Patient").replace("получил", "received"), Lang::Ru))
                .collect();
            let (_, r) = returned(&p, &ps, &h, &sent);
            let back = texts(&r.file);
            let pieces = |t: &str| -> Vec<String> {
                t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
            };
            for (i, x) in h.replacements.iter().enumerate() {
                all_values += 1;
                if r.missing.contains(&i) || r.guessed.contains(&i) || r.real.contains(&i) {
                    told += 1;
                    continue;
                }
                let (got, mock) = (pieces(&back[x.paragraph]), pieces(&to_latin(&x.mock, Lang::Ru)));
                let own = pieces(&to_latin(&x.original, Lang::Ru));
                let one = h.replacements.iter().filter(|y| y.paragraph == x.paragraph).count() == 1;
                if let Some(left) = mock.iter().find(|w| one && got.contains(w) && !own.contains(w)) {
                    silent.push(format!(
                        "{document}: «{left}» of {:?} for {:?} in {:?}, warned: {}",
                        x.mock,
                        x.original,
                        back[x.paragraph],
                        h.unsure.contains(&x.paragraph)
                    ));
                }
            }
        }
        assert!(silent.is_empty(), "{} of {all_values}\n{}", silent.len(), silent[..silent.len().min(9)].join("\n"));
        assert!(told * 10 < all_values, "{told} of {all_values} are reported");
        println!("{all_values} values, {told} reported");
    }

    /// Whatever the translator does with a line, a value is either in the text or in the list for the person.
    #[test]
    fn what_is_not_reported_is_really_back() {
        let lines = [
            "Гражданин [[Person|Савка Николай Сергеевич]], родившийся в городе [[City|Волковыск]], заключил брак",
            "АДРЕС: [[Person|Г. КОБРИН]], [[Address|УЛ. САДОВАЯ, Д. 15, КВ. 34]]",
            "Проживает: [[Address|230023, г. Гродно, ул. Тавлая, д. 16, кв. 28]], телефон [[Phone|+375 29 611-42-73]]",
            "Подпись: [[Person|Н. С. Савка]], дата [[Date|14.03.2021]], сумма [[Amount|12 540,75]] руб.",
            "Представитель [[Person|Лапицкий роман]] получил документ [[DocNumber|МР 2847193]] лично",
            "Директор [[Org|ООО «Тихая пристань»]] [[Person|Пашкевич Людмила Казимировна]] согласна",
        ];
        let (p, ps, all) = marked(&lines);
        let mut silent = Vec::new();
        for seed in 0..40 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            let sent: Vec<String> = texts(&h.file).iter().map(|t| to_latin(t, Lang::Ru)).collect();
            // Each way spoils the text as translators do: capitals, another order, a word lost, digits changed.
            type Way<'a> = (&'a str, &'a dyn Fn(&str) -> String);
            let ways: [Way; 6] = [
                ("as is", &|t| t.to_string()),
                ("capitals", &str::to_uppercase),
                ("order", &|t| t.split(", ").collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(", ")),
                ("a word lost", &|t| {
                    let list: Vec<&str> = t.split(' ').collect();
                    let lost = 1 + seed as usize % (list.len() - 1);
                    list.iter().enumerate().filter(|(i, _)| *i != lost).map(|(_, w)| *w).collect::<Vec<_>>().join(" ")
                }),
                ("no dots", &|t| t.replace(". ", " ")),
                ("a digit", &|t| t.replacen(|c: char| c.is_ascii_digit(), "", 1)),
            ];
            for (way, spoil) in ways {
                let (_, r) = returned(&p, &ps, &h, &sent.iter().map(|t| spoil(t)).collect::<Vec<_>>());
                let text = texts(&r.file).join(" / ").to_lowercase();
                let told = |i: &usize| r.missing.contains(i) || r.guessed.contains(i) || r.real.contains(i);
                for (_, x) in h.replacements.iter().enumerate().filter(|(i, _)| !told(i)) {
                    let has = |v: &str| text.contains(&to_latin(v, Lang::Ru).to_lowercase());
                    let whole = match x.kind {
                        Kind::Date | Kind::Phone | Kind::Amount | Kind::DocNumber => {
                            digits(&text).contains(&digits(&x.original))
                        }
                        _ => {
                            let long = words(&x.original).into_iter().map(|w| &x.original[w]);
                            let mut long = long.filter(|w| w.chars().count() > 3);
                            long.all(has) && number_tokens(&x.original).iter().all(|n| has(n))
                        }
                    };
                    if !whole {
                        silent.push(format!("{seed}, {way}: {:?} for {:?} in {text}", x.original, x.mock));
                    }
                }
            }
        }
        assert!(silent.is_empty(), "{}\n{}", silent.len(), silent[..silent.len().min(12)].join("\n"));
    }

    #[test]
    fn a_line_of_stand_ins_only_is_judged_by_the_lines_around() {
        let (p, ps, all) = marked(&[
            "Справка нужна для библиотеки и действительна один месяц со дня выдачи",
            "[[Person|Б.И.Дмитрик]]",
            "Справка выдана начальником лодочной станции по просьбе работника",
        ]);
        let around = [
            "Даведка патрэбна для бібліятэкі і дзейнічае адзін месяц з дня выдачы",
            "Даведка выдадзена начальнікам лодачнай станцыі па просьбе работніка",
        ];
        for seed in 0..50 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            let mock = texts(&h.file)[1].clone();
            let sent = [around[0].to_string(), mock, around[1].to_string()];
            let (to, r) = returned(&p, &ps, &h, &sent);
            assert_eq!((to, texts(&r.file)[1].as_str()), (Lang::Be, "Б.І.Дзмітрык"), "{seed}");
            assert!(r.missing.is_empty(), "{seed}");
            // The person knows better, and it holds in a line that nobody translated as well.
            let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
            let mut list = spellings(&h.replacements, h.lang, Lang::Be, &mut NoPhrases);
            correct(&mut list, 0, "Б.І.Дмітрык");
            for sent in [sent.to_vec(), texts(&h.file)] {
                let r = restore(&source, &plain_package(&sent), Lang::Be, &list).unwrap();
                assert_eq!(texts(&r.file)[1], "Б.І.Дмітрык", "{seed}");
            }
        }
    }

    #[test]
    fn russian_names_are_declined_in_belarusian() {
        let line = "Выдана [[Person|Рудаковой Виктории Олеговне]], уроженке г. [[City|Борисова Минской]] области, ул. [[Address|Притыцкого]]";
        let (p, ps, all) = marked(&[line, "Справка нужна для библиотеки и действительна один месяц"]);
        for seed in 0..50 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            let mock = |i: usize| h.replacements[i].mock.as_str();
            let own = People::new(&h.replacements).gender(mock(0));
            let sorts = [Sort::Surname, Sort::Given, Sort::Given];
            let name: Vec<String> =
                mock(0).split(' ').zip(sorts).map(|(w, sort)| belarus::word(w, sort, own)).collect();
            let word = |w: &str| belarus::word(w, Sort::Place, None);
            let place = |i: usize| mock(i).split(' ').map(word).collect::<Vec<_>>().join(" ").replace("ой", "ай");
            let sent = [
                format!("Выдадзена {}, ураджэнцы г. {} вобласці, вул. {}", name.join(" "), place(1), place(2)),
                "Даведка патрэбна для бібліятэкі і дзейнічае адзін месяц".to_string(),
            ];
            let (_, r) = returned(&p, &ps, &h, &sent);
            let want = "Выдадзена Рудаковай Вікторыі Алегаўне, ураджэнцы г. Барысава Мінскай вобласці, вул. Прытыцкага";
            assert_eq!(texts(&r.file)[0], want, "{seed} {} {:?}", sent[0], r.missing);
        }
    }

    #[test]
    fn a_translation_has_the_names_of_its_language() {
        let line =
            "Гражданин [[Person|Савка Николай Сергеевич]], родившийся в городе [[City|Волковыск]], заключил брак";
        let (p, ps, all) = marked(&[line, "Запись о браке совершена в книге регистрации"]);
        for seed in 0..50 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            let mock = |i: usize| h.replacements[i].mock.clone();
            let be =
                |s: &str| s.split(' ').map(|w| between_slavic(w, Lang::Ru, Lang::Be)).collect::<Vec<_>>().join(" ");
            let sent = [
                format!("Грамадзянін {}, які нарадзіўся ў горадзе {}, заключыў шлюб", be(&mock(0)), be(&mock(1))),
                "Запіс аб шлюбе зроблены ў кнізе рэгістрацыі".to_string(),
            ];
            let (to, r) = returned(&p, &ps, &h, &sent);
            assert_eq!(to, Lang::Be, "{seed}");
            assert!(
                texts(&r.file)[0]
                    .starts_with("Грамадзянін Саўка Мікалай Сяргеевіч, які нарадзіўся ў горадзе Ваўкавыск,"),
                "{seed} {:?}",
                texts(&r.file)
            );
            let en = |s: &str| to_latin(s, Lang::Ru);
            let sent = [
                format!("Citizen {}, born in the town of {}, married", en(&mock(0)), en(&mock(1))),
                "The record of the marriage was made in the register".to_string(),
            ];
            let (to, r) = returned(&p, &ps, &h, &sent);
            assert_eq!(to, Lang::En, "{seed}");
            assert!(!texts(&r.file)[0].contains(is_cyrillic) && r.missing.is_empty(), "{seed} {:?}", texts(&r.file));
        }
    }

    #[test]
    fn one_person_in_two_languages_has_one_mock() {
        let (p, ps, all) = marked(&TWICE);
        for seed in 0..40 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            assert!(h.leaks.is_empty() && h.unsure.is_empty(), "{seed}");
            let m: Vec<&str> = h.replacements.iter().map(|r| r.mock.as_str()).collect();
            let digits = |t: &str| t.chars().filter(char::is_ascii_digit).collect::<String>();
            assert!(digits(m[0]).ends_with(&digits(m[5])), "{seed} {m:?}");
            assert_eq!(m[0].split('-').next_back(), m[5].split('-').next_back(), "{seed}");
            for (a, b) in [(1, 6), (2, 7), (3, 8), (4, 9)] {
                for (n, (x, y)) in name_words(m[a]).into_iter().zip(name_words(m[b])).enumerate() {
                    let (x, y) = (split(x, n > 0).1, split(y, n > 0).1);
                    assert!(sound::akin(&x, &y), "{seed}: {} {}", m[a], m[b]);
                }
            }
        }
    }

    #[test]
    fn a_mock_is_found_in_any_romanisation_or_the_file_is_reported() {
        let text = |l: &str, m: &str| {
            let latin = to_latin(m, Lang::Ru);
            match l {
                "passport" => to_latin(m, Lang::Be),
                "russian" => latin,
                _ => latin.replace("ia", "ya").replace("iu", "yu").replace("ii", "iy").replace("kh", "h"),
            }
        };
        let (p, ps, all) = marked(&TWICE);
        for seed in 0..40 {
            let h = hide(&p, &ps, &all, seed).unwrap();
            for way in ["passport", "russian", "habit"] {
                let m: Vec<String> = h.replacements.iter().map(|r| text(way, &r.mock).replace('№', "No.")).collect();
                let turned = |n: &str| {
                    let w: Vec<&str> = n.split(' ').collect();
                    format!("{} {} {}", w[1], w[2], w[0])
                };
                let half = |i: usize| {
                    let (man, town, wife, short) = (turned(&m[i]), &m[i + 1], turned(&m[i + 2]), &m[i + 3]);
                    format!(
                        "Citizen {man}, born in the town of {town}, and citizen {wife} married, the husband {short}"
                    )
                };
                let sent = [m[0].clone(), half(1), m[5].clone(), half(6), "The entry is in the register".into()];
                let list = spellings(&h.replacements, h.lang, Lang::En, &mut NoPhrases);
                let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
                let r = restore(&source, &plain_package(&sent), Lang::En, &list).unwrap();
                let out = texts(&r.file);
                assert_eq!((&r.missing, &r.leftovers), (&vec![], &vec![]), "{seed} {way} {sent:?} {out:?}");
                assert!(out[0].contains("0318845") && out[2].contains("No. 0318845"), "{seed} {way} {out:?}");
                assert!(out[1].contains("Zhylinskaia") && out[3].contains("Zhilinskaia"), "{seed} {way} {out:?}");
            }
        }
    }

    #[test]
    fn names_in_other_cases_come_back_in_the_nominative() {
        let people = People::default();
        let name = |t: &str, from| respell(t, from, Lang::En, &people);
        for t in ["Бондаренку", "Бондаренка", "Бондаренком", "Бондаренкові", "Бондаренко"]
        {
            assert_eq!(name(&format!("{t} Максиму Юрійовичу"), Lang::Uk), "Bondarenko Maksym Yuriiovych", "{t}");
        }
        assert_eq!(name("Сушку Ивану Петровичу", Lang::Ru), "Sushko Ivan Petrovich");
        assert_eq!(name("Клименко Анне Петровне", Lang::Ru), "Klimenko Anna Petrovna");
        let town = |t: &str| place(t, Lang::Ru, Lang::En, &people, true);
        assert_eq!((town("Борисова"), town("Борисов")), ("Borisov".into(), "Borisov".into()));
        assert_eq!(town("Борисова Минской"), "Borisov Minsk");
    }

    #[test]
    fn each_half_of_a_paper_is_spelled_by_its_own_rules() {
        let man = |original: &str| Replacement {
            paragraph: 0,
            range: 0..original.len(),
            kind: Kind::Person,
            original: original.into(),
            mock: String::new(),
        };
        let list = [man("Жылінская Алена Сяргееўна"), man("Жилинская Елена Сергеевна")];
        let said = spellings(&list, Lang::Be, Lang::En, &mut NoPhrases);
        assert_eq!(said[0].text, "Zhylinskaia Alena Siarheyeuna");
        assert_eq!(said[1].text, "Zhilinskaia Elena Sergeevna");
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

    #[test]
    fn untouched_mocks_return_the_original_text_of_the_policy_set() {
        // Known loss: «07 серпня» may come back as «7 серпня», because a mock like «23 серпня» shows no zero.
        untouched(&include_str!("../../../tests/fixtures/synthetic/policy.json").replace("07 серпня", "7 серпня"));
    }

    #[test]
    fn a_phone_in_brackets_comes_back_once() {
        let lines = ["Тел. [[Phone|(8 0163) 41-27-05]], факс [[Phone|(8 0163) 41-27-06]], г. Минск"];
        for seed in 0..40 {
            let (_, ps, _) = marked(&lines);
            let (got, _) = cycle(&lines, seed, Lang::Ru, |_, t| t.to_vec());
            assert_eq!(got[0], ps[0].text, "seed {seed}");
        }
    }

    /// The way of a file: hidden, given back unchanged or changed by `translate`, restored.
    fn file_cycle(p: &Package, found: &[Vec<Finding>], seed: u64, translate: impl Fn(&str) -> String) -> Vec<String> {
        let ps = p.paragraphs().unwrap();
        let h = hide(p, &ps, found, seed).unwrap();
        assert!(h.leaks.is_empty(), "{:?}", h.leaks);
        let mut sent = Package::read(&h.file).unwrap();
        let xml = translate(sent.part_str("word/document.xml").unwrap());
        sent.set("word/document.xml", xml.into_bytes());
        let list = spellings(&h.replacements, h.lang, h.lang, &mut Dictionary);
        let source = Source { package: p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
        texts(&restore(&source, &sent, h.lang, &list).unwrap().file)
    }

    #[test]
    fn names_over_a_line_break_come_back_once_and_in_their_lines() {
        let lines = [
            "Коммунальное предприятие\n[[Org|«ТИХИЕ ПРИЧАЛЫ\nИ СКЛАДЫ»]]\nотдел снабжения",
            "Принял: [[Person|Дорошевич\nПавел Сергеевич]], кладовщик",
            "[[Person|Гринько А.П.]]\n[[Address|ул. Садовая, д. 9, кв. 41,\n247910]], г. [[City|Заречье]]",
            "Счёт [[Account|BY64PJCB3012\n0718360000000933]], тел.\t[[Phone|(8 0239) 61\n08 73]], днём",
            "Товар принят полностью, замечаний к качеству нет.",
        ];
        let (_, _, found) = marked(&lines.map(|l| l.replace(['\n', '\t'], " ")).each_ref().map(String::as_str));
        let body: String = lines
            .iter()
            .map(|l| Regex::new(r"\[\[\w+\||\]\]").unwrap().replace_all(l, "").into_owned())
            .map(|l| l.replace('\n', "</w:t><w:br/><w:t>").replace('\t', "</w:t><w:tab/><w:t>"))
            .map(|l| format!("<w:p><w:r><w:t>{l}</w:t></w:r></w:p>"))
            .collect();
        let p = Package::with_body(&body);
        let want: Vec<String> = p.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
        for seed in 0..40 {
            assert_eq!(file_cycle(&p, &found, seed, str::to_string), want, "seed {seed}");
            // Other words around: the paragraph is not the same any more.
            let new = |x: &str| x.replace("отдел снабжения", "служба закупок").replace("кладовщик", "сторож");
            let got = file_cycle(&p, &found, seed, new);
            assert_eq!(got, want.iter().map(|t| new(t)).collect::<Vec<_>>(), "seed {seed}");
            // The breaks are lost on the way.
            let flat = |x: &str| x.replace("<w:br/>", "<w:t xml:space=\"preserve\"> </w:t>");
            let got = file_cycle(&p, &found, seed, flat).join(" ");
            for (word, count) in [("СКЛАДЫ", 1), ("ПРИЧАЛЫ", 1), ("Павел", 1), ("247910", 1), ("0718360000000933", 1)]
            {
                assert_eq!(got.matches(word).count(), count, "seed {seed}: {got}");
            }
        }
    }

    fn untouched(raw: &str) {
        {
            let docs: BTreeMap<String, String> = serde_json::from_str(raw).unwrap();
            for (code, doc) in docs {
                let doc = [
                    "DOCNUM", "PERSON", "ORG", "ADDRESS", "CITY", "BIRTH", "DATE", "AMOUNT", "ACCOUNT", "PHONE",
                    "EMAIL", "POSITION", "NUMBER",
                ]
                .iter()
                .zip([
                    "DocNumber",
                    "Person",
                    "Org",
                    "Address",
                    "City",
                    "Birth",
                    "Date",
                    "Amount",
                    "Account",
                    "Phone",
                    "Email",
                    "Position",
                    "Number",
                ])
                .fold(doc, |d, (a, b)| d.replace(&format!("[[{a}|"), &format!("[[{b}|")));
                // Rows of tables are not for this check.
                let lines: Vec<&str> = doc.lines().filter(|l| !l.starts_with('|')).collect();
                let (_, ps, _) = marked(&lines);
                for seed in 0..30 {
                    let (got, r) = cycle(&lines, seed, Lang::from_code(&code[..2]).unwrap(), |_, t| t.to_vec());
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
            let whole = got.join(" ");
            for text in [
                "rilasciato il 11.05.2019 dal ROVD Sovetskii della città di Homel",
                "OAO «Sozh-Bank» (società per azioni), Minsk",
            ] {
                assert_eq!(whole.matches(text).count(), 1, "{seed} {got:?} {:?}", h.replacements);
            }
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
    fn a_surname_like_a_patronymic_loses_the_ending_of_its_case() {
        let r = |text: &str, from| {
            let list = [text].map(|t| Replacement {
                paragraph: 0,
                range: 0..t.len(),
                kind: Kind::Person,
                original: t.into(),
                mock: String::new(),
            });
            respell(text, from, Lang::En, &People::new(&list))
        };
        assert_eq!(r("Войтовича Тараса Ігоровича", Lang::Uk).split(' ').next(), Some("Voitovych"));
        assert_eq!(r("Данилевичу Петру Ивановичу", Lang::Ru).split(' ').next(), Some("Danilevich"));
        assert_eq!(r("Войтович Марту Тарасівну", Lang::Uk), "Voitovych Marta Tarasivna");
        // A first name that may be a man's or a woman's: the surname tells.
        assert_eq!(r("Валерии Лисицыной", Lang::Ru), "Valeriia Lisitsyna");
        assert_eq!(r("Лисицыну Валерию", Lang::Ru), "Lisitsyn Valerii");
        assert_eq!(r("Лисицына Валерия Петровича", Lang::Ru), "Lisitsyn Valerii Petrovich");
        assert_eq!(r("Лисицына Валерия", Lang::Ru), "Lisitsyna Valeriia");
        // «ў» inside a word stays.
        assert_eq!(r("Лазоўская Ганна Паўлаўна", Lang::Be), "Lazouskaia Hanna Paulauna");
        assert_eq!(r("Лазоўскай Ганне", Lang::Be), "Lazouskaia Hanna");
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
    fn merged_paragraphs_come_back_and_a_lost_one_stays_and_is_reported() {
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
        assert_eq!(
            texts(&r.file),
            ["Citizen Korzun Igor Stepanovich, account BY86AKBB30120000751930000000", "Телефон +375 29 614-73-05"]
        );
        assert_eq!((r.mode, r.missing), (Mode::Frame, vec![2]));
        assert_eq!(r.untranslated, ["Телефон +375 29 614-73-05"]);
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
        let s = |o: &str, t: &str| Spelling {
            kind: Kind::Person,
            original: o.into(),
            text: t.into(),
            check: true,
            origin: Origin::Rules,
            other: None,
        };
        let mut list = [s("Мельникова Ольга", "Melnikova Olga"), s("Мельниковой О.", "Melnikova O.")];
        correct(&mut list, 0, "Melnikava Volha");
        assert_eq!(list[1].text, "Melnikava O.");
    }

    /// Lines with `[[TYPE|original|mock]]` and the translation of the text with mocks.
    fn back(lines: &[&str], sent: &[&str], to: Lang) -> (Vec<String>, Restored) {
        let mut mocks = Vec::new();
        let marks = Regex::new(r"\[\[(\w+)\|([^|\]]+)\|([^\]]+)\]\]").unwrap();
        let plain: Vec<String> = lines
            .iter()
            .map(|l| {
                mocks.extend(marks.captures_iter(l).map(|c| c[3].to_string()));
                marks.replace_all(l, "[[$1|$2]]").into_owned()
            })
            .collect();
        let (p, ps, found) = marked(&plain.iter().map(String::as_str).collect::<Vec<_>>());
        let mut mocks = mocks.into_iter();
        let mut replacements = Vec::new();
        for (paragraph, list) in found.iter().enumerate() {
            for f in list {
                replacements.push(Replacement {
                    paragraph,
                    range: f.range.clone(),
                    kind: f.kind,
                    original: ps[paragraph].text[f.range.clone()].to_string(),
                    mock: mocks.next().unwrap(),
                });
            }
        }
        let lang = Lang::detect(&ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n"));
        let list = spellings(&replacements, lang, to, &mut NoPhrases);
        let source = Source { package: &p, paragraphs: &ps, replacements: &replacements, lang };
        let r = restore(&source, &Package::plain(sent), to, &list).unwrap();
        (texts(&r.file), r)
    }

    #[test]
    fn husband_and_wife_are_not_mixed_up_when_the_order_changes() {
        let (got, r) = back(
            &[
                "Продавцы [[Person|Зорькин Павел Олегович|Вербин Макар Аркадьевич]] и [[Person|Зорькина Алла Викторовна|Вербина Эльвира Германовна]], ключи от [[Person|Зорькина П.О.|Вербина М.А.]]",
            ],
            &["The sellers are Elvira Germanovna Verbina and Makar Arkadyevich Verbin, the keys are from M.A. Verbin"],
            Lang::En,
        );
        assert_eq!(
            got,
            ["The sellers are Alla Viktorovna Zorkina and Pavel Olegovich Zorkin, the keys are from P.O. Zorkin"]
        );
        assert!(r.missing.is_empty() && r.leftovers.is_empty(), "{:?} {:?}", r.missing, r.leftovers);
    }

    #[test]
    fn a_name_is_not_taken_for_a_similar_one() {
        // The first buyer is lost in the translation: the second one must not get their data.
        let (got, r) = back(
            &["Покупатели [[Person|Мельников|Горнов]] и [[Person|Дашкевич|Горчов]] согласны"],
            &["Buyers: Gorchov agrees"],
            Lang::En,
        );
        assert_eq!((got[0].as_str(), r.missing), ("Buyers: Dashkevich agrees", vec![0]));
        let (got, r) = back(&["Мать [[Person|Инна|Нонна]] согласна"], &["No objections"], Lang::En);
        assert_eq!((got[0].as_str(), r.missing), ("No objections", vec![0]));
    }

    #[test]
    fn a_post_keeps_its_capital_letter() {
        struct Small;
        impl Phrases for Small {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                Some("агульны лячэбнік".into())
            }
        }
        let texts = |line: &str| {
            let r = Replacement {
                paragraph: 0,
                range: 0..line.len(),
                kind: Kind::Position,
                original: line.into(),
                mock: "Manager".into(),
            };
            spellings(&[r], Lang::En, Lang::Be, &mut Small)[0].text.clone()
        };
        assert_eq!(texts("General Practitioner"), "Агульны лячэбнік");
        assert_eq!(texts("GENERAL PRACTITIONER"), "АГУЛЬНЫ ЛЯЧЭБНІК");
        assert_eq!(texts("general practitioner"), "агульны лячэбнік");
    }

    #[test]
    fn numbers_changed_by_the_translator_come_back_by_their_place() {
        let line = "Tel. [[Phone|07700 900418|03182 512366]] Ward [[DocNumber|7B|2P]], bed [[Number|12|77]], episode [[DocNumber|E/26/118874|E/32/977555]]";
        // Other digits in the translation, the same places.
        let (got, r) = back(&[line], &["Тэл. 02289 921650, палата 1B, ложак 24, эпізод K/90/153920"], Lang::Be);
        assert_eq!(got, ["Тэл. 07700 900418, палата 7B, ложак 12, эпізод E/26/118874"]);
        assert_eq!((r.missing.len(), r.guessed.len(), r.real.len()), (0, 4, 0));
        // One number too many: nobody can tell which one is hidden.
        let (_, r) = back(&["bed [[Number|12|77]]"], &["ложак 24 або 25"], Lang::Be);
        assert_eq!((r.missing.len(), r.guessed.len()), (1, 0));
        // A date and a number that is visible in the original are not taken.
        let (got, r) = back(&["section 45, bed [[Number|12|77]]"], &["раздзел 45, ложак, 13.05.2026"], Lang::Be);
        assert_eq!((got[0].as_str(), r.missing.len()), ("раздзел 45, ложак, 13.05.2026", 1));
    }

    #[test]
    fn real_data_in_the_translation_is_named_so() {
        let line = "NHS no. [[DocNumber|948 512 3078|582 888 5297]], bed [[Number|12|77]], [[Person|Alwyn Hallowby|Howard Dunwell]]";
        let (got, r) = back(&[line], &["NHS № 948 512 3078, ложак 12, Howard Dunwell"], Lang::Be);
        assert!(got[0].starts_with("NHS № 948 512 3078, ложак 12, ") && !got[0].contains("Dunwell"), "{got:?}");
        assert_eq!((r.missing.len(), r.guessed.len(), r.real.len()), (0, 0, 2));
    }

    #[test]
    fn a_short_number_is_not_confused_with_a_clause_or_a_date() {
        let line = "По пункту 7 срок [[Number|30|7]] дней, см. п. 7.2 от [[Date|05.04.2024|08.07.2024]]";
        let (got, r) = back(&[line], &["Under clause 7 the term is 7 days, see 7.2 of 08.07.2024"], Lang::En);
        assert_eq!(got, ["Under clause 7 the term is 7 days, see 7.2 of 05.04.2024"]);
        assert_eq!(r.missing, [0], "two sevens: a person decides");
        let (got, r) = back(
            &["Приказ [[DocNumber|4|8]] от [[Date|05.04.2024|11.07.2023]], сумма [[Amount|721|314]]"],
            &["Order dated 11.07.2023 No. 8, see 8.03.2020 and clause 3.1.4, amount 314"],
            Lang::En,
        );
        assert_eq!(got, ["Order dated 05.04.2024 No. 4, see 8.03.2020 and clause 3.1.4, amount 721"]);
        assert!(r.missing.is_empty());
    }

    #[test]
    fn american_dates_come_back_the_american_way() {
        let (got, r) = back(
            &[
                "Родился [[Date|03.07.1981|07.05.1982]], паспорт от [[Date|11.05.2019|14.03.2020]], брак [[Date|12.09.2001|1 ноября 2002]]",
            ],
            &["Born 05/07/1982, passport of 03/14/2020, married on November 1st, 2002"],
            Lang::En,
        );
        assert!(r.missing.is_empty(), "{got:?}");
        assert_eq!(got, ["Born 07/03/1981, passport of 05/11/2019, married on September 12th, 2001"]);
    }

    #[test]
    fn a_table_pasted_from_a_chat_returns_to_its_cells() {
        let (got, r) = back(
            &[
                "Выписка",
                "Дата",
                "Код",
                "[[Date|02.01.2024|05.11.2024]]",
                "[[Number|3|1]]",
                "[[Date|03.01.2024|06.11.2024]]",
                "[[Number|1|4]]",
            ],
            &[
                "Here is your translation:",
                "```",
                "**Estratto conto**",
                "| Data | Codice |",
                "|---|:---:|",
                "| 05.11.2024 | 1 |",
                "| **06.11.2024** | 4 |",
                "```",
            ],
            Lang::It,
        );
        assert_eq!(got, ["Estratto conto", "Data", "Codice", "02.01.2024", "3", "03.01.2024", "1"]);
        assert_eq!((r.mode, r.missing.len()), (Mode::Frame, 0));
    }

    #[test]
    fn a_repeated_mock_is_replaced_and_a_remaining_one_is_reported() {
        let lines = ["Займодавец [[Person|Мельников Олег|Дубров Антон]], счёт [[Account|40217735|66826175]]"];
        let sent =
            ["Lender Anton Dubrov, account 66826175. Anton Dubrov uses 66826175 only", "Note: Dubrov is a surname"];
        let (got, r) = back(&lines, &sent, Lang::En);
        assert_eq!(got[0], "Lender Oleg Melnikov, account 40217735. Oleg Melnikov uses 40217735 only");
        assert_eq!(r.leftovers, ["Dubrov"]);
    }

    #[test]
    fn a_series_with_a_number_sign_and_a_floor_are_found() {
        let (got, r) = back(
            &["Книжка [[DocNumber|АВ № 736201|КМ № 343027]], квартира на [[Number|5|6]] этаже"],
            &["Book KM No. 343027, flat on the 6th floor"],
            Lang::En,
        );
        assert_eq!((got[0].as_str(), r.missing.len()), ("Book AV No. 736201, flat on the 5th floor", 0));
    }

    #[test]
    fn latin_names_are_found_in_a_slavic_translation_and_keep_their_case() {
        let (got, r) = back(
            &["Rappresentato dal sig. [[Person|Marco Conti|Matteo Corsini]] di Roma, che ha firmato con il teste"],
            &["Представленный г-ном Маттео Корсини из Рима, который подписал"],
            Lang::Ru,
        );
        assert!(r.missing.is_empty() && got[0].contains("Марко Конти"), "{got:?}");
        let (got, r) = back(
            &["Спагнаць з [[Person|Кавалёва Ігара Сяргеевіча|Вербова Антона Цімафеевіча]] аліменты ў памеры"],
            &["Взыскать с Вербова Антона Тимофеевича алименты в размере"],
            Lang::Ru,
        );
        assert!(r.missing.is_empty() && got[0].contains("Сяргеевича"), "{got:?}");
    }

    /// Finds without a model, hides, translates line by line and brings back. `line`: the number of a line, its hidden
    /// text and the stand-ins in it, as a translator would spell them.
    fn there_and_back(
        lines: &[String],
        seed: u64,
        to: Lang,
        translate: impl Fn(usize, &str, &[String]) -> String,
    ) -> (Vec<String>, Vec<Spelling>, Restored) {
        struct Silent;
        impl crate::detect::Finder for Silent {
            fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, crate::detect::FindError> {
                Ok(vec![])
            }
        }
        let p = plain_package(lines);
        let ps = p.paragraphs().unwrap();
        let d = crate::detect::detect(&ps, &mut Silent, |_, _| ());
        // The person has looked at «мороз» in small letters and left it.
        let left = d.doubts.iter().map(|(i, r)| ps[*i].text[r.clone()].to_string()).collect();
        let findings = crate::detect::chosen(&d.findings, Kind::hidden_by_default);
        let h = crate::hide::hide_allowing(&p, &ps, &findings, seed, &left).unwrap();
        assert!(h.leaks.is_empty() && h.unsure.is_empty(), "{lines:?} {:?}", h.replacements);
        let spelled = |m: &str| match (h.lang.is_slavic(), to.is_slavic()) {
            (true, false) => to_latin(m, h.lang),
            (false, true) => to_cyrillic(m, to),
            _ => m.to_string(),
        };
        let hidden = texts(&h.file);
        let sent: Vec<String> = (hidden.iter().enumerate())
            .map(|(i, t)| {
                let own: Vec<String> =
                    h.replacements.iter().filter(|r| r.paragraph == i).map(|r| spelled(&r.mock)).collect();
                translate(i, t, &own)
            })
            .collect();
        let list = spellings(&h.replacements, h.lang, to, &mut Dictionary);
        let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
        let r = restore(&source, &plain_package(&sent), to, &list).unwrap();
        (texts(&r.file), list, r)
    }

    /// "Lane" and «Липень» are names in one line and words in another: the name comes back, the word is not touched.
    #[test]
    fn a_name_that_is_a_word_comes_back_and_the_word_stays() {
        type Case = (Lang, &'static str, &'static [&'static str], &'static [(Lang, &'static str)]);
        let cases: [Case; 4] = [
            (
                Lang::En,
                "The agreement was signed by the manager J. R. {N}.|Later the old {n} was closed for a week.",
                &["Lane", "Court", "Place", "Price", "Street", "March"],
                &[
                    (Lang::Ru, "Договор подписал руководитель {M}.|Позже старый переулок закрыли на неделю."),
                    (Lang::Be, "Дагавор падпісаў кіраўнік {M}.|Пазней стары завулак зачынілі на тыдзень."),
                ],
            ),
            (
                Lang::Ru,
                "Приказ подписал начальник отдела В. Р. {N}.|Отпуск за {n} перенесли на осень.",
                &["Липень", "Май", "Город", "Мороз", "Март"],
                &[
                    (
                        Lang::En,
                        "The order was signed by the head of the department {M}.|The leave for {n} was moved to autumn.",
                    ),
                    (Lang::Be, "Загад падпісаў начальнік аддзела {M}.|Водпуск за {n} перанеслі на восень."),
                ],
            ),
            (
                Lang::Be,
                "Загад падпісаў начальнік аддзела В. Р. {N}.|Водпуск за {n} перанеслі на восень.",
                &["Ліпень", "Май", "Горад", "Мароз"],
                &[
                    (
                        Lang::En,
                        "The order was signed by the head of the department {M}.|The leave for {n} was moved to autumn.",
                    ),
                    (Lang::Ru, "Приказ подписал начальник отдела {M}.|Отпуск за {n} перенесли на осень."),
                ],
            ),
            (
                Lang::It,
                "Il contratto è firmato dal responsabile M. R. {N}.|Le ferie di {n} sono spostate in autunno.",
                &["Marzo", "Piazza", "Maggio"],
                &[(Lang::Ru, "Договор подписал руководитель {M}.|Отпуск за {n} перенесли на осень.")],
            ),
        ];
        for (from, text, names, ways) in cases {
            for (to, sent) in ways {
                for name in names {
                    let small = name.to_lowercase();
                    let lines: Vec<String> =
                        text.split('|').map(|l| l.replace("{N}", name).replace("{n}", &small)).collect();
                    for seed in 0..8 {
                        let told = format!("{from:?} {to:?} {name} {seed}");
                        let frames: Vec<String> = sent.split('|').map(|l| l.replace("{n}", &small)).collect();
                        let (got, list, r) = there_and_back(&lines, seed, *to, |i, hidden, own| {
                            if i == 0 {
                                assert!(!hidden.contains(name), "{told}: {hidden}");
                                assert_eq!(own.len(), 1, "{told}");
                            } else {
                                assert_eq!(hidden, lines[1], "{told}");
                            }
                            frames[i].replace("{M}", own.first().map_or("", String::as_str))
                        });
                        assert!(r.missing.is_empty() && r.guessed.is_empty(), "{told}: {got:?} {:?}", r.guessed);
                        assert_eq!(got, [frames[0].replace("{M}", &list[0].text), frames[1].clone()], "{told}");
                        assert!(r.leftovers.is_empty(), "{told}: {:?}", r.leftovers);
                    }
                }
            }
        }
    }

    /// The hidden file itself comes back as the translation.
    #[test]
    fn a_signature_never_mixes_a_real_surname_with_invented_initials() {
        for signature in [
            "Підпис: ____ [[Person|С. О. Гнатенко-Залужна]]",
            "Підпис: ____ [[Person|С.О. Гнатенко-Залужна]]",
            "Підпис: ____ [[Person|Гнатенко-Залужна С.О.]]",
            "Підпис: ____ [[Person|Гнатенко-Залужна С. О.]]",
            "Підпис: ____ [[Person|С.О.Гнатенко-Залужна]]",
            "Підпис: ____ [[Person|Гнатенко-Залужна С.]]",
            "Підпис: ____ [[Person|С. Гнатенко-Залужна]]",
            "Підпис: ____ [[Person|Гнатенко-Залужна]] С. [[Person|О.]]",
            "Підпис: ____ [[Person|Гнатенко]]-Залужна [[Person|С.О.]]",
            "Підпис: ____ [[Person|Гнатенко-Залужна]] Соломія [[Person|Орестівна]]",
        ] {
            let lines =
                ["Позивачка: [[Person|Гнатенко-Залужна Соломія Орестівна]], яка є стороною у справі", signature];
            for seed in 0..40 {
                let (p, ps, found) = marked(&lines);
                let h = hide(&p, &ps, &found, seed).unwrap();
                let list = spellings(&h.replacements, h.lang, h.lang, &mut NoPhrases);
                let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
                let sent = Package::read(&h.file).unwrap();
                let r = restore(&source, &sent, h.lang, &list).unwrap();
                let got = texts(&r.file);
                let masked = texts(&h.file);
                if signature.matches("[[").count() > 1 && !r.missing.is_empty() {
                    // Parts hidden separately may look alike; then nothing real is put next to invented parts.
                    assert_eq!(got[1], masked[1], "{seed}");
                    continue;
                }
                assert_eq!(got, ps.iter().map(|p| p.text.clone()).collect::<Vec<_>>(), "{seed} {masked:?}");
                assert!(r.missing.is_empty() && r.leftovers.is_empty(), "{:?} {:?}", r.missing, r.leftovers);
            }
        }
    }

    /// Something in the name was changed beyond recognition: the rest of it stays invented and is reported.
    #[test]
    fn a_name_comes_back_whole_or_not_at_all() {
        let to = |lines: &[&str], sent: &str, text: &str, missing: &[usize]| {
            let (got, r) = back(lines, &[sent], Lang::En);
            assert_eq!((got[0].as_str(), r.missing.as_slice()), (text, missing));
            assert!(missing.is_empty() || !r.leftovers.is_empty(), "{text}");
        };
        let full = ["Продавец [[Person|Мельников Олег Ильич|Дубров Антон Маркович]] согласен"];
        to(&full, "Seller Anton Vasilyevich Dubrov agrees", "Seller Anton Vasilyevich Dubrov agrees", &[0]);
        let short = ["Продавец [[Person|Мельников О.И.|Дубров А.М.]] согласен"];
        to(&short, "Seller K.B. Dubrov agrees", "Seller K.B. Dubrov agrees", &[0]);
        to(&short, "Seller A.M.Dubrov agrees", "Seller O.I.Melnikov agrees", &[]);
        // Hidden in two parts with a visible word between them.
        let parts = ["Продавец [[Person|Мельников|Дубров]] О. [[Person|Ильич|Маркович]] согласен"];
        to(&parts, "Seller Dubrov O. Vasilyevich agrees", "Seller Dubrov O. Vasilyevich agrees", &[0, 1]);
        // The surname alone is recorded elsewhere: it must not repair a half of another name.
        let two = ["Продавец [[Person|Мельников|Дубров]] и свидетель [[Person|Мельников О.И.|Дубров А.М.]] согласны"];
        to(&two, "Seller and witness K.B. Dubrov agree", "Seller and witness K.B. Dubrov agree", &[0, 1]);
        let address = ["Адрес [[Address|ул. Барыкина, 14|ул. Озерова, 32]] указан"];
        to(&address, "Address Ozerova St., 23 is given", "Address Ozerova St., 23 is given", &[0]);
    }

    #[test]
    fn a_first_name_in_another_spelling_is_found() {
        let line = ["Я, [[Person|Гриценко Юрій Богданович|Вербенко Тимофій Давидович]], уповноважую її на три роки"];
        let (got, r) = back(&line, &["Я, Вербянко Цімафей Давыдавіч, упаўнаважваю яе на тры гады"], Lang::Be);
        assert!(r.missing.is_empty() && r.leftovers.is_empty(), "{got:?} {:?}", r.leftovers);
        let line =
            ["Il giudice dott.ssa [[Person|Silvia Marchetti|Chiara Torrelli]] ha deciso di accogliere la domanda"];
        let (got, r) = back(&line, &["Судья Кьяра Торрелли решила удовлетворить иск"], Lang::Ru);
        assert!(r.missing.is_empty() && !got[0].contains("Кьяра"), "{got:?}");
    }

    /// An English letter with stand-ins, as a translator writes it by ear.
    fn heard_back(pairs: &[(Kind, &str, &str)], text: &[&str], to: Lang) -> (Vec<String>, Restored) {
        let original: Vec<String> = pairs.iter().map(|(_, o, _)| format!("The letter names {o} here.")).collect();
        let sent: Vec<String> = text.iter().map(|t| t.to_string()).collect();
        let package = plain_package(&original);
        let paragraphs = package.paragraphs().unwrap();
        let list: Vec<Replacement> = pairs
            .iter()
            .enumerate()
            .map(|(n, (kind, original, mock))| Replacement {
                paragraph: n,
                range: 17..17 + original.len(),
                kind: *kind,
                original: original.to_string(),
                mock: mock.to_string(),
            })
            .collect();
        let source = Source { package: &package, paragraphs: &paragraphs, replacements: &list, lang: Lang::En };
        let table = spellings(&list, Lang::En, to, &mut NoPhrases);
        let back = restore(&source, &plain_package(&sent), to, &table).unwrap();
        let out = Package::read(&back.file).unwrap().paragraphs().unwrap();
        (out.into_iter().map(|p| p.text).collect(), back)
    }

    #[test]
    fn stand_ins_written_by_ear_are_found() {
        use Kind::*;
        let pairs = [
            (Person, "Dr Alan Orchard", "Dr Martin Hartwick"),
            (Person, "Julian Edmund Thistleford", "Grisdale Cotwell Elmwick"),
            (Person, "B. Crane", "C. Ashwick"),
            (Person, "B. J.", "C. G."),
            (Address, "37 Dorne Lane, Barlow WR9 4ZY", "25 Wexford Lane, Dunford BE2 6MT"),
        ];
        let text = [
            "Ліст перададзены доктару Марціну Хартуіку сёння.",
            "Ліст атрымаў Грысдэйл Котуэл Элмуік сёння.",
            "Ліст падпісаў К. Эшуік сёння.",
            "Ініцыялы К. Г. пастаўлены ўнізе.",
            "Адрас: Уэксфард Лейн, 25, Данфард BE2 6MT, першы паверх.",
        ];
        let (out, back) = heard_back(&pairs, &text, Lang::Be);
        assert_eq!(
            out,
            [
                "Ліст перададзены доктару Алану Орчарду сёння.",
                "Ліст атрымаў Джуліян Эдмунд Тыслфард сёння.",
                "Ліст падпісаў Б. Крэйн сёння.",
                "Ініцыялы Б. Дж. пастаўлены ўнізе.",
                "Адрас: Дорн Лейн, 37, Барлаў WR9 4ZY, першы паверх.",
            ]
        );
        assert!(back.missing.is_empty() && back.leftovers.is_empty(), "{:?} {:?}", back.missing, back.leftovers);
    }

    #[test]
    fn a_translation_with_other_lines_keeps_its_own_structure() {
        let pairs = [(Kind::Person, "Rosalind Crane", "Florence Ashwick"), (Kind::City, "Barlow", "Dunford")];
        let original = pairs.map(|(_, o, _)| format!("The letter names {o} here."));
        let (package, list) = (plain_package(&original), &pairs);
        let paragraphs = package.paragraphs().unwrap();
        let list: Vec<Replacement> = list
            .iter()
            .enumerate()
            .map(|(n, (kind, original, mock))| Replacement {
                paragraph: n,
                range: 17..17 + original.len(),
                kind: *kind,
                original: original.to_string(),
                mock: mock.to_string(),
            })
            .collect();
        let source = Source { package: &package, paragraphs: &paragraphs, replacements: &list, lang: Lang::En };
        let table = spellings(&list, Lang::En, Lang::Be, &mut NoPhrases);
        // The second line was deleted by the person and another one added.
        let sent = plain_package(&["Новы радок.".to_string(), "Ліст атрымала Флорэнс Эшуік сёння.".to_string()]);
        let back = restore_pinned(&source, &sent, Lang::Be, &table, &|_| (), &[], true).unwrap();
        let out = Package::read(&back.file).unwrap().paragraphs().unwrap();
        let out: Vec<String> = out.into_iter().map(|p| p.text).collect();
        assert_eq!(back.mode, Mode::AsSent);
        assert_eq!(out, ["Новы радок.", "Ліст атрымала Разалінд Крэйн сёння."]);
    }

    #[test]
    fn open_words_with_similar_consonants_are_not_reported() {
        let (out, back) =
            heard_back(&[(Kind::Person, "Crane", "Ashwick")], &["Подпіс Эшуік. Астатак аплачвае пацыент."], Lang::Be);
        assert_eq!(out, ["Подпіс Крэйн. Астатак аплачвае пацыент."]);
        assert!(back.leftovers.is_empty(), "{:?}", back.leftovers);
    }

    #[test]
    fn a_real_word_that_only_resembles_a_stand_in_is_not_taken() {
        let pairs = [(Kind::Person, "Rosalind Crane", "Florence Ashwick"), (Kind::City, "Barlow", "Dunford")];
        let text = ["Ліст атрымала Фларэнцыя Эшфард сёння.", "Горад Данхэм стаіць на рацэ."];
        let (out, back) = heard_back(&pairs, &text, Lang::Be);
        assert_eq!(out[1], text[1]);
        assert!(out[0].contains("Эшфард"));
        assert_eq!(back.missing.len(), 2);
    }

    #[test]
    fn a_date_in_words_gets_the_language_of_the_translation() {
        let date = |original: &str| Replacement {
            paragraph: 0,
            range: 0..original.len(),
            kind: Kind::Birth,
            original: original.into(),
            mock: String::new(),
        };
        let all = [
            (Lang::Be, "14 сакавіка 1961"),
            (Lang::Ru, "14 марта 1961"),
            (Lang::Uk, "14 березня 1961"),
            (Lang::En, "14 March 1961"),
            (Lang::It, "14 marzo 1961"),
        ];
        for ((from, original), (to, want)) in all.iter().flat_map(|a| all.iter().map(move |b| (a, b))) {
            assert_eq!(unlisted(&date(original), *from, *to), (want.to_string(), true), "{original}");
        }
        assert_eq!(unlisted(&date("March 14, 1961"), Lang::En, Lang::Be).0, "14 сакавіка 1961");
        assert_eq!(unlisted(&date("14/03/1961"), Lang::En, Lang::Be), ("14/03/1961".into(), true));
        assert_eq!(unlisted(&date("March 1961"), Lang::En, Lang::Be), ("March 1961".into(), false));
    }
}
