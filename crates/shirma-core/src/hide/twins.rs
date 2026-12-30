//! One number written in two ways gets two mocks that are one number too: «ТУ 5130-417-ШУ» and "TU 5130-417-SHU",
//! "BY12 ABCD 3456" and "BY12ABCD3456", «220030, г. Минск» and "220030 Minsk". Whoever compares the halves of a
//! bilingual contract sees the same numbers.

use super::{sound, squash};
use crate::lang::is_cyrillic;
use crate::rules::Kind;
use std::collections::BTreeMap;

/// Fewer digits say nothing: a house 12 is not a flat 12.
const LEAST: usize = 4;

#[derive(Default)]
pub(super) struct Twins {
    /// All digits of a number → its spellings with their mocks.
    whole: BTreeMap<String, Vec<(String, String)>>,
    /// A group of digits → what stands for it.
    groups: BTreeMap<String, String>,
}

/// Whether the kind is a number whose spellings are compared.
pub(super) fn has_numbers(kind: Kind, value: &str) -> bool {
    matches!(
        kind,
        Kind::DocNumber | Kind::Account | Kind::Phone | Kind::Address | Kind::Amount | Kind::Number | Kind::Other
    ) && !value.contains('@')
        && digits(value).len() >= LEAST
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// Runs of digits, runs of letters and what stands between them.
fn runs(text: &str) -> Vec<String> {
    let sort = |c: char| if c.is_ascii_digit() { 1 } else { 2 * u8::from(c.is_alphabetic()) };
    let mut out: Vec<String> = Vec::new();
    for c in text.chars() {
        match out.last_mut() {
            Some(last) if last.chars().next().map(sort) == Some(sort(c)) => last.push(c),
            _ => out.push(c.to_string()),
        }
    }
    out
}

fn letters(text: &str) -> Vec<String> {
    runs(text).into_iter().filter(|r| r.starts_with(char::is_alphabetic)).collect()
}

fn is_number(run: &str) -> bool {
    run.starts_with(|c: char| c.is_ascii_digit())
}

fn numbers(text: &str) -> Vec<String> {
    runs(text).into_iter().filter(|r| is_number(r)).collect()
}

/// English puts the house first and the postcode last.
fn address_key(numbers: &[String]) -> String {
    let mut list = numbers.to_vec();
    list.sort();
    list.join(" ")
}

fn looks(text: &str) -> String {
    squash(text).into_iter().map(|(c, ..)| c).collect()
}

/// Letters of a mock in the other alphabet. They look the same where they can.
fn respell(mock: &str, cyrillic: bool) -> String {
    const PAIRS: [(char, char); 12] = [
        ('А', 'A'),
        ('В', 'B'),
        ('С', 'C'),
        ('Е', 'E'),
        ('Н', 'H'),
        ('К', 'K'),
        ('М', 'M'),
        ('О', 'O'),
        ('Р', 'P'),
        ('Т', 'T'),
        ('Х', 'X'),
        ('У', 'Y'),
    ];
    let swap = |c: char| {
        let pair = PAIRS.iter().find(|(a, b)| if cyrillic { *b == c } else { *a == c });
        pair.map_or(c, |(a, b)| if cyrillic { *a } else { *b })
    };
    mock.chars().map(swap).collect()
}

impl Twins {
    /// The mock for `original`: `own`, unless the same number already has one.
    pub fn fit(&mut self, kind: Kind, original: &str, own: String) -> String {
        if !has_numbers(kind, original) || digits(&own).len() != digits(original).len() {
            return own;
        }
        let mock = if kind == Kind::Address { self.by_groups(original, &own) } else { self.whole(original, &own) };
        let mock = mock.filter(|m| m != original).unwrap_or(own);
        self.remember(kind, original, &mock);
        mock
    }

    fn whole(&self, original: &str, own: &str) -> Option<String> {
        let known = self.whole.get(&digits(original)).into_iter().flatten();
        for (known, mock) in known.clone() {
            if known == original {
                return Some(mock.clone());
            }
        }
        if let Some(new) = known.filter_map(|(known, mock)| rewritten(original, own, known, mock)).next() {
            return Some(new);
        }
        // «0417» of «ББ № 0417-бис».
        let part = original.chars().all(|c| c.is_ascii_digit());
        self.groups.get(original).filter(|_| part).cloned()
    }

    /// An address keeps its own words; its numbers are the ones they became before, in any order.
    fn by_groups(&self, original: &str, own: &str) -> Option<String> {
        let (from, new) = (numbers(original), numbers(own));
        if from.len() != new.len() {
            return None;
        }
        let known = self.whole.get(&address_key(&from)).and_then(|l| l.first());
        let known: Vec<(String, String)> =
            known.map(|(o, m)| numbers(o).into_iter().zip(numbers(m)).collect()).unwrap_or_default();
        let mut pairs = from.iter().zip(new);
        let mut out = String::new();
        for r in runs(own) {
            let pair = if is_number(&r) { pairs.next() } else { None };
            let Some((real, own)) = pair else {
                out.push_str(&r);
                continue;
            };
            let group = self.groups.get(real).filter(|_| real.len() > LEAST);
            let whole = known.iter().find(|(o, _)| o == real).map(|(_, m)| m);
            out.push_str(group.or(whole).unwrap_or(&own));
        }
        Some(out)
    }

    fn remember(&mut self, kind: Kind, original: &str, mock: &str) {
        let (from, to) = (numbers(original), numbers(mock));
        let key = if kind == Kind::Address { address_key(&from) } else { digits(original) };
        let list = self.whole.entry(key).or_default();
        if !list.iter().any(|(o, _)| o == original) {
            list.push((original.to_string(), mock.to_string()));
        }
        if from.len() == to.len() {
            for (a, b) in from.into_iter().zip(to).filter(|(a, b)| a.len() >= LEAST && a.len() == b.len()) {
                self.groups.entry(a).or_insert(b);
            }
        }
    }
}

/// `known` and `original` are one number: the mock of the first in the shape and the alphabet of the second. One of them
/// may have more letters around («ТУ 5130-417-ШУ» and «5130-417-ШУ»); what only the original has comes from `own`.
fn rewritten(original: &str, own: &str, known: &str, mock: &str) -> Option<String> {
    let (words, known, new, own) = (letters(original), letters(known), letters(mock), letters(own));
    if known.len() != new.len() || own.len() != words.len() {
        return None;
    }
    let same = |a: &String, b: &String| looks(a) == looks(b) || sound(a) == sound(b);
    let common = words.len().min(known.len());
    // Few digits need all the letters.
    if words.len() != known.len() && digits(original).len() < 6 {
        return None;
    }
    let fits = |(i, k): &(usize, usize)| (0..common).all(|n| same(&words[i + n], &known[k + n]));
    let shifts = (0..=words.len() - common).flat_map(|i| (0..=known.len() - common).map(move |k| (i, k)));
    let (i, k) = shifts.filter(|_| words.len() == known.len() || common > 0).chain([(0, 0)]).find(fits)?;
    let mut numbers = digits(mock).chars().collect::<Vec<_>>().into_iter();
    let mut n = 0;
    let mut out = String::new();
    for r in runs(original) {
        if is_number(&r) {
            out.extend(numbers.by_ref().take(r.len()));
        } else if r.starts_with(char::is_alphabetic) {
            if n < i || n >= i + common {
                out.push_str(&own[n]);
            } else {
                // What the mock keeps («от», "BY") stays in its own spelling.
                let at = k + n - i;
                let kept = new[at] == known[at];
                out.push_str(&if kept { r } else { respell(&new[at], r.contains(is_cyrillic)) });
            }
            n += 1;
        } else {
            out.push_str(&r);
        }
    }
    Some(out)
}
