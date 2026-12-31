//! A paper that says the same in two languages: which parts of it are two texts of one content. Nothing is taken for
//! the same unless words, names and numbers agree.

use crate::blocks::{Block, Para};
use crate::lang::{Lang, is_cyrillic};
use crate::scan_page::{HAND, UNREAD};
use std::ops::Range;

/// Two texts of the same content on one page.
pub(crate) struct Twin {
    pub langs: [Lang; 2],
    /// For each block of a half: the blocks of the other half that say the same, or nothing.
    pub pairs: Vec<(Vec<usize>, Vec<usize>)>,
}

/// The language of a few words, when their letters show it.
pub(crate) fn tongue(text: &str) -> Option<Lang> {
    let lower = text.to_lowercase();
    let has = |set: &str| lower.contains(|c| set.contains(c));
    let cyrillic = lower.chars().filter(|c| is_cyrillic(*c)).count();
    let latin = lower.chars().filter(char::is_ascii_alphabetic).count();
    if cyrillic.max(latin) < 4 {
        return None;
    }
    if latin > cyrillic {
        return Some(Lang::detect(text));
    }
    if has("іўїєґ") {
        let count = |set: &str| lower.chars().filter(|c| set.contains(*c)).count();
        let (be, uk) = (3 * count("ў") + count("ыэ"), 3 * count("їєґ") + count("ищ"));
        return Some(if be >= uk { Lang::Be } else { Lang::Uk });
    }
    has("ищъ").then_some(Lang::Ru)
}

/// The language of most of a text that may hold two: `Lang::detect` takes Belarusian with Russian for Ukrainian.
pub(crate) fn main_language(text: &str) -> Lang {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut count = [0; crate::lang::LANGS.len()];
    for part in words.chunks(8) {
        if let Some(l) = tongue(&part.join(" ")) {
            count[l.column()] += 1;
        }
    }
    // Few words of the two close ones are misread for each other.
    let (be, uk) = (Lang::Be.column(), Lang::Uk.column());
    let (more, less) = if count[be] >= count[uk] { (be, uk) } else { (uk, be) };
    count[more] += std::mem::take(&mut count[less]);
    let best = crate::lang::LANGS.into_iter().max_by_key(|l| (count[l.column()], *l == Lang::Ru));
    best.filter(|l| count[l.column()] > 0).unwrap_or_else(|| Lang::detect(text))
}

fn paras<'a>(b: &'a Block, out: &mut Vec<&'a Para>) {
    match b {
        Block::Para(p) => out.push(p),
        Block::Table(t) => t.rows.iter().flatten().flat_map(|c| &c.blocks).for_each(|b| paras(b, out)),
        Block::Frame(f) => f.blocks.iter().for_each(|b| paras(b, out)),
        Block::Picture(_) => {}
    }
}

pub(crate) fn text(b: &Block) -> String {
    let mut all = Vec::new();
    paras(b, &mut all);
    let own = |p: &&Para| p.runs.iter().map(|r| r.text.as_str()).collect::<String>();
    all.iter().map(own).collect::<Vec<_>>().join(" ")
}

/// Places that were not read.
fn marks(text: &str) -> usize {
    text.split(|c| c != HAND && c != UNREAD).filter(|s| !s.is_empty()).count()
}

/// Words that were not read, and paragraphs somebody has to look at.
pub(crate) fn faults(b: &Block) -> usize {
    let mut all = Vec::new();
    paras(b, &mut all);
    let text = text(b);
    2 * marks(&text) + all.iter().filter(|p| p.origin.doubt).count()
}

/// The sound of a word without vowels, in Latin letters: «Сасновец», «Сосновец» and «Sosnovets» come close.
fn skeleton(word: &str) -> String {
    let mut out = String::new();
    for c in word.to_lowercase().chars() {
        let s = match c {
            'б' | 'b' => "b",
            'в' | 'ў' | 'v' | 'w' => "v",
            'г' | 'ґ' | 'g' | 'h' => "h",
            'д' | 'd' => "d",
            'ж' | 'з' | 'z' => "z",
            'к' | 'k' | 'c' | 'q' => "k",
            'л' | 'l' => "l",
            'м' | 'm' => "m",
            'н' | 'n' => "n",
            'п' | 'p' => "p",
            'р' | 'r' => "r",
            'с' | 'ш' | 'щ' | 's' => "s",
            'т' | 't' => "t",
            'ф' | 'f' => "f",
            'х' => "h",
            'ц' => "ts",
            'ч' => "s",
            'x' => "ks",
            _ => continue,
        };
        // Double letters and soft «дз» are written differently.
        if !out.ends_with(s) && !(s == "z" && out.ends_with('d')) {
            out.push_str(s);
        }
    }
    out
}

/// Words that are kept apart by what they can prove.
#[derive(Debug, PartialEq)]
enum Token {
    Number(String),
    Word { bones: String, long: usize },
}

fn tokens(text: &str) -> Vec<Token> {
    let parts = text.split(|c: char| !c.is_alphanumeric());
    let one = |w: &str| {
        if w.is_empty() || w.contains([HAND, UNREAD]) {
            return None;
        }
        if w.chars().any(|c| c.is_ascii_digit()) {
            return Some(Token::Number(w.chars().filter(char::is_ascii_digit).collect()));
        }
        let long = w.chars().count();
        (long > 2).then(|| Token::Word { bones: skeleton(w), long })
    };
    parts.filter_map(one).collect()
}

/// Do two words come from the same one?
fn akin(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let long = a.len().max(b.len());
    if a.len().min(b.len()) < 2 {
        return a == b && !a.is_empty();
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (last + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            last = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()] * 3 <= long
}

/// How much of two texts agrees: words by their length, and numbers apart.
#[derive(Default, Clone, Copy)]
struct Likeness {
    common: f32,
    words: f32,
    same: f32,
    numbers: f32,
}

impl Likeness {
    fn of(a: &str, b: &str) -> Self {
        let (a, b) = (tokens(a), tokens(b));
        let mut used = vec![false; b.len()];
        let mut out = Self::default();
        let mut count = |t: &Token| match t {
            Token::Number(_) => out.numbers += 1.0,
            Token::Word { long, .. } => out.words += *long as f32,
        };
        a.iter().for_each(&mut count);
        b.iter().for_each(&mut count);
        for t in &a {
            let found = b.iter().enumerate().position(|(i, o)| {
                !used[i]
                    && match (t, o) {
                        (Token::Number(x), Token::Number(y)) => x == y,
                        (Token::Word { bones: x, .. }, Token::Word { bones: y, .. }) => akin(x, y),
                        _ => false,
                    }
            });
            let Some(i) = found else { continue };
            used[i] = true;
            match (t, &b[i]) {
                (Token::Word { long: x, .. }, Token::Word { long: y, .. }) => out.common += (x + y) as f32,
                _ => out.same += 2.0,
            }
        }
        out
    }

    fn add(&mut self, o: &Self) {
        self.common += o.common;
        self.words += o.words;
        self.same += o.same;
        self.numbers += o.numbers;
    }

    /// From 0 to 1. Languages that are not related share only names, so there the numbers count more.
    fn share(&self, related: bool) -> f32 {
        let words = if self.words > 0.0 { self.common / self.words } else { 1.0 };
        let numbers = if self.numbers > 0.0 { self.same / self.numbers } else { words };
        if related { 0.7 * words + 0.3 * numbers } else { 0.25 + 0.35 * words + 0.4 * numbers }
    }
}

fn related(langs: [Lang; 2]) -> bool {
    langs.iter().all(|l| l.is_slavic())
}

/// Lays two lists of paragraphs side by side in their order. One may answer to two or three, or to nothing.
fn aligned(a: &[String], b: &[String], related: bool) -> Vec<(Vec<usize>, Vec<usize>)> {
    let long = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).count() as f32;
    const STEPS: [(usize, usize); 7] = [(1, 0), (0, 1), (1, 1), (1, 2), (2, 1), (1, 3), (3, 1)];
    let at = |i: usize, j: usize| i * (b.len() + 1) + j;
    let mut best = vec![(f32::MIN, (0, 0)); (a.len() + 1) * (b.len() + 1)];
    best[0].0 = 0.0;
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            let here = best[at(i, j)].0;
            for (n, m) in STEPS {
                if here == f32::MIN || i + n > a.len() || j + m > b.len() {
                    continue;
                }
                let gain = if n == 0 || m == 0 {
                    0.0
                } else {
                    let (x, y) = (a[i..i + n].join(" "), b[j..j + m].join(" "));
                    let (lx, ly) = (long(&x), long(&y));
                    // A text of the same content is about as long.
                    let uneven = (lx.max(ly) + 4.0) / (lx.min(ly) + 4.0) > 2.5;
                    let share = Likeness::of(&x, &y).share(related) - if uneven { 0.4 } else { 0.0 };
                    (share - 0.33) * (lx + ly + 2.0) - 0.5 * (n + m - 2) as f32
                };
                let next = &mut best[at(i + n, j + m)];
                if here + gain > next.0 {
                    *next = (here + gain, (n, m));
                }
            }
        }
    }
    let (mut i, mut j) = (a.len(), b.len());
    let mut out: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
    while i + j > 0 {
        let (n, m) = best[at(i, j)].1;
        out.push(((i - n..i).collect(), (j - m..j).collect()));
        (i, j) = (i - n, j - m);
    }
    out.reverse();
    // «ПАСВЕДЧАННЕ» and «СВИДЕТЕЛЬСТВО» share no root: what is left over at the same place of both texts and is about
    // as long is taken for one.
    let mut joined: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
    let mut free: (Vec<usize>, Vec<usize>) = Default::default();
    let settle = |free: &mut (Vec<usize>, Vec<usize>), joined: &mut Vec<_>| {
        let (x, y) = std::mem::take(free);
        let even = |i: &[usize], j: &[usize]| {
            let sum = |of: &[usize], t: &[String]| of.iter().map(|n| long(&t[*n])).sum::<f32>() + 4.0;
            let (p, q) = (sum(i, a), sum(j, b));
            p.max(q) / p.min(q) < 1.8
        };
        if x.len() == y.len() && x.iter().zip(&y).all(|(i, j)| even(&[*i], &[*j])) {
            joined.extend(x.into_iter().zip(y).map(|(i, j)| (vec![i], vec![j])));
        } else if !x.is_empty() && !y.is_empty() && even(&x, &y) {
            joined.push((x, y));
        } else {
            joined.extend(x.into_iter().map(|i| (vec![i], vec![])));
            joined.extend(y.into_iter().map(|j| (vec![], vec![j])));
        }
    };
    for (i, j) in out {
        if i.is_empty() || j.is_empty() {
            free.0.extend(i);
            free.1.extend(j);
        } else {
            settle(&mut free, &mut joined);
            joined.push((i, j));
        }
    }
    settle(&mut free, &mut joined);
    joined
}

/// Two lists of blocks that say the same in two languages.
pub(crate) fn twin(a: &[&Block], b: &[&Block]) -> Option<Twin> {
    // A page of this many paragraphs is no certificate, and the table would be large.
    if a.is_empty() || b.is_empty() || a.len().max(b.len()) > 400 {
        return None;
    }
    let texts = |l: &[&Block]| l.iter().map(|b| text(b)).collect::<Vec<_>>();
    let (x, y) = (texts(a), texts(b));
    let langs = [tongue(&x.join(" "))?, tongue(&y.join(" "))?];
    if langs[0] == langs[1] {
        return None;
    }
    let related = related(langs);
    let pairs = aligned(&x, &y, related);
    let letters = |s: &str| s.chars().filter(|c| c.is_alphabetic()).count() as f32;
    let (mut all, mut paired, mut sum) = (0.0, 0.0, Likeness::default());
    for (i, j) in &pairs {
        let own = i.iter().map(|i| &x[*i]).chain(j.iter().map(|j| &y[*j])).map(|t| letters(t)).sum::<f32>();
        all += own;
        if !i.is_empty() && !j.is_empty() {
            paired += own;
            let part = |of: &[usize], t: &[String]| of.iter().map(|i| t[*i].as_str()).collect::<Vec<_>>().join(" ");
            sum.add(&Likeness::of(&part(i, &x), &part(j, &y)));
        }
    }
    // A number that was not read in one text is no difference.
    let holes = |l: &[&Block]| l.iter().map(|b| marks(&text(b))).sum::<usize>() as f32;
    let agree = sum.numbers - sum.same <= 0.3 * sum.numbers + holes(a) + holes(b);
    let words = sum.common / sum.words.max(1.0);
    // Without related words the numbers have to prove it, and there must be some.
    let proven = if related { words > 0.55 } else { sum.same >= 6.0 };
    (all > 60.0 && paired > 0.7 * all && agree && proven).then_some(Twin { langs, pairs })
}

/// May this part go, when the other text stays? Its numbers have to be there and, in related languages, its words. What
/// is written in the language that stays is no translation.
/// `one`: the two parts stand alone against each other.
pub(crate) fn repeats(part: &str, kept: &str, langs: [Lang; 2], stays: usize, one: bool) -> bool {
    if tongue(part) == Some(langs[stays]) {
        return false;
    }
    let own = Likeness::of(part, kept);
    let count = |t: &[Token]| t.iter().filter(|t| matches!(t, Token::Number(_))).count() as f32;
    let numbers = own.same / 2.0 + marks(kept) as f32 >= count(&tokens(part));
    let long =
        |t: &[Token]| t.iter().map(|t| if let Token::Word { long, .. } = t { *long as f32 } else { 0.0 }).sum::<f32>();
    let words = long(&tokens(part));
    // A title may have another root in the other language.
    let title = one && part.chars().filter(|c| c.is_alphabetic()).count() < 40;
    // Two texts with the same date and number need fewer words of one root: months have none.
    let least = if one && count(&tokens(part)) >= 2.0 { 0.15 } else { 0.4 };
    numbers && (!related(langs) && one || title || own.common / 2.0 > least * words)
}

/// Do the numbers of two texts differ? Where something was not read nothing is said.
pub(crate) fn differ(a: &str, b: &str) -> bool {
    let holes = |s: &str| s.contains([HAND, UNREAD]);
    let numbers = |s: &str| {
        let own = tokens(s).into_iter().filter_map(|t| if let Token::Number(n) = t { Some(n) } else { None });
        let mut own: Vec<String> = own.collect();
        own.sort();
        own
    };
    !holes(a) && !holes(b) && numbers(a) != numbers(b)
}

/// The first place that was not read, and what the other text has there: only numbers and dates with a month, which
/// `lang` can say. The word before the hole and the word after it have to agree.
pub(crate) fn second_reading(own: &str, other: &str, lang: Lang) -> Option<(Range<usize>, String)> {
    let start = own.find([HAND, UNREAD])?;
    let end = own[start..].find(|c| c != HAND && c != UNREAD && c != ' ').map_or(own.len(), |i| start + i);
    let end = start + own[start..end].trim_end().len();
    let found = between(&own[..start], &own[end..], other)?;
    Some((start..end, in_language(&found, lang)?))
}

/// A word that was read with doubt counts when the other text has it: a number, or a word of the same root.
pub(crate) fn confirmed(word: &str, other: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    let month = |w: &str| crate::lang::LANGS.into_iter().find_map(|l| crate::lang::month_in(w, l));
    let same = |w: &str| {
        if word.contains(|c: char| c.is_ascii_digit()) {
            return w == word;
        }
        w.eq_ignore_ascii_case(word)
            || word.chars().count() > 2 && akin(&skeleton(w), &skeleton(word))
            || month(w).is_some() && month(w) == month(word)
    };
    !word.is_empty() && other.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).any(same)
}

/// The words of `other` between those that answer to the last word of `before` and the first of `after`.
fn between(before: &str, after: &str, other: &str) -> Option<String> {
    let words: Vec<(usize, &str)> = {
        let mut from = 0;
        let own = other.split_inclusive(|c: char| !c.is_alphanumeric()).filter_map(|w| {
            let at = from;
            from += w.len();
            let w = w.trim_matches(|c: char| !c.is_alphanumeric());
            (!w.is_empty()).then_some((at, w))
        });
        own.collect()
    };
    let list = |s: &str| s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
    let (before, after): (Vec<String>, Vec<String>) = (list(before), list(after));
    let same =
        |a: &str, b: &str| a.eq_ignore_ascii_case(b) || a.chars().count() > 2 && akin(&skeleton(a), &skeleton(b));
    // «с» and «з» do not look alike: then the word next to it has to agree.
    let far = |w: &String| w.chars().count() > 2 || w.chars().all(|c| c.is_ascii_digit());
    let from = match before.iter().rev().take(3).position(far) {
        None if before.is_empty() => Some(0),
        None => None,
        Some(k) => {
            let word = &before[before.len() - 1 - k];
            let count = before[..before.len() - k].iter().filter(|w| same(w, word)).count();
            words.iter().enumerate().filter(|(_, w)| same(w.1, word)).nth(count - 1).map(|w| w.0 + 1 + k)
        }
    };
    let to = match after.iter().take(3).position(far) {
        None if after.is_empty() => Some(words.len()),
        None => None,
        Some(k) => {
            let from = from.unwrap_or(0);
            let next = words.get(from..)?.iter().position(|w| same(w.1, &after[k]));
            next.and_then(|n| (from + n).checked_sub(k))
        }
    };
    // When only one side is found, the date or the number that touches it is meant.
    let dated =
        |w: &&(usize, &str)| w.1.chars().all(|c| c.is_ascii_digit()) || crate::lang::month_in(w.1, Lang::Ru).is_some();
    let (from, to) = match (from, to) {
        (Some(from), Some(to)) => (from, to),
        (None, Some(to)) => (to - words[..to].iter().rev().take_while(dated).count(), to),
        (Some(from), None) => (from, from + words.get(from..)?.iter().take_while(dated).count()),
        (None, None) => return None,
    };
    let (first, last) = (words.get(from)?, words.get(to.checked_sub(1)?)?);
    if to <= from || to - from > 4 {
        return None;
    }
    let found = other.get(first.0..last.0 + last.1.len())?;
    (!found.contains([HAND, UNREAD])).then(|| found.to_string())
}

/// A number stays, a month is written in the language of the text, anything else is not taken.
fn in_language(found: &str, lang: Lang) -> Option<String> {
    let mut out = Vec::new();
    for w in found.split_whitespace() {
        if w.chars().any(|c| c.is_ascii_digit()) && !w.chars().any(char::is_alphabetic) {
            out.push(w.to_string());
        } else {
            out.push(crate::lang::month_in(w, lang)?.to_string());
        }
    }
    out.iter().any(|w| w.contains(|c: char| c.is_ascii_digit())).then(|| out.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{Run, Style};

    fn blocks(list: &[&str]) -> Vec<Block> {
        let para = |t: &&str| {
            let runs = vec![Run { text: (*t).into(), style: Style::default() }];
            Block::Para(Para { runs, ..Para::default() })
        };
        list.iter().map(para).collect()
    }

    fn same(a: &[&str], b: &[&str]) -> Option<Twin> {
        let (a, b) = (blocks(a), blocks(b));
        twin(&a.iter().collect::<Vec<_>>(), &b.iter().collect::<Vec<_>>())
    }

    const BE: [&str; 4] = [
        "ПАСВЕДЧАННЕ АБ НАРАДЖЭННІ",
        "Верасава Паліна Дзянісаўна нарадзілася 9 красавіка 2016 г.",
        "аб чым у кнізе рэгістрацыі актаў аб нараджэнні зроблены запіс № 137",
        "Месца рэгістрацыі: аддзел загса адміністрацыі г. Сасновец",
    ];
    const RU: [&str; 4] = [
        "СВИДЕТЕЛЬСТВО О РОЖДЕНИИ",
        "Вересова Полина Денисовна родилась 9 апреля 2016 г.",
        "о чём в книге регистрации актов о рождении произведена запись № 137",
        "Место регистрации: отдел загса администрации г. Сосновец",
    ];

    #[test]
    fn two_texts_of_one_certificate_are_found() {
        let t = same(&BE, &RU).unwrap();
        assert_eq!(t.langs, [Lang::Be, Lang::Ru]);
        assert!(t.pairs.iter().skip(1).all(|(a, b)| a == b && a.len() == 1));
    }

    #[test]
    fn a_part_that_only_one_text_has_is_seen() {
        let more = [RU[0], RU[1], RU[2], "Справка действительна шесть месяцев.", RU[3]];
        let t = same(&BE, &more).unwrap();
        assert!(t.pairs.contains(&(vec![], vec![3])));
    }

    #[test]
    fn different_texts_stay_whole() {
        let other = [
            "ДОГОВОР АРЕНДЫ ПОМЕЩЕНИЯ",
            "Арендодатель передаёт гараж площадью 18 м с 1 июля 2025 г.",
            "Плата составляет 240 рублей и вносится до пятого числа",
            "Споры решаются в суде по месту нахождения имущества",
        ];
        assert!(same(&BE, &other).is_none());
        // The same words with other numbers are two entries, not two languages of one.
        let numbers = [RU[0], "Вересова Полина Денисовна родилась 3 мая 2011 г.", "запись № 92", RU[3]];
        assert!(same(&BE, &numbers).is_none());
        assert!(same(&RU, &RU).is_none());
    }

    #[test]
    fn a_number_that_was_not_read_comes_from_the_other_text() {
        let read = |own: &str, other: &str| {
            let (range, found) = second_reading(own, other, Lang::Ru)?;
            let mut own = own.to_string();
            own.replace_range(range, &found);
            Some(own)
        };
        let own = format!("Учился с {UNREAD}{UNREAD} года, место учёбы:");
        let whole = read(&own, "Вучыўся з 2020 года, месца вучобы:");
        assert_eq!(whole.as_deref(), Some("Учился с 2020 года, место учёбы:"));
        let own = format!("Дата выдачи {HAND}{HAND}{HAND}");
        assert_eq!(read(&own, "Дата выдачы 12 красавіка 2016").as_deref(), Some("Дата выдачи 12 апреля 2016"));
        // A name is spelled differently in every language: it is not guessed.
        assert_eq!(read(&format!("Отец: {UNREAD}"), "Бацька: Верасаў"), None);
    }

    #[test]
    fn a_difference_in_numbers_is_seen() {
        assert!(differ("запись № 137", "запіс № 131"));
        assert!(!differ("запись № 137 от 5 мая", "запіс № 137 ад 5 мая"));
        assert!(!differ(&format!("запись № {UNREAD}"), "запіс № 131"));
    }
}
