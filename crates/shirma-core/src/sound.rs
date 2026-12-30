//! Whether a word in Latin letters is a certain Cyrillic name, whichever way it was written.
//!
//! Passports of three countries, ISO 9, BGN and everyday habits write one letter differently. Comparing consonants
//! alone fails exactly where they differ: «Антонаўна» is "Antonauna", with no trace of «ў». Here every letter of the
//! name has a list of its spellings, and the word must consist of them from the first letter to the last.

use crate::foreign;
use crate::lang::{is_cyrillic, plain_latin};
use crate::mock::split;
use regex::Regex;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Stems of first names that are one name in Belarusian, Russian and Ukrainian.
static GIVEN: LazyLock<Vec<Vec<String>>> = LazyLock::new(|| {
    let rows = include_str!("given.txt").lines().filter(|l| !l.starts_with('#'));
    rows.map(|l| l.split('|').map(|c| bare(&c.trim().to_lowercase()).to_string()).collect()).collect()
});

/// Without the ending of a name.
fn bare(name: &str) -> &str {
    name.trim_end_matches(['а', 'я', 'й', 'ь', 'о', 'і', 'и', 'е'])
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tail {
    Name,
    Son,
    Daughter,
}

/// The row of a first name or of the name inside a patronymic: «Мікалаевіч» and «Николаевич» are in one row.
fn row_of(stem: &str) -> Option<(usize, Tail)> {
    // «ович», «аевіч», «ьевич»: whatever vowels stand between the name and the end.
    let soft = |t: &str| t.chars().count() <= 4 && t.chars().all(|c| "аоеияіїйьёє'’".contains(c));
    let ends = |tail: &str, list: &[&str]| list.iter().any(|e| tail.strip_suffix(e).is_some_and(soft));
    let stem = stem.to_lowercase();
    GIVEN.iter().enumerate().find_map(|(n, row)| {
        row.iter().find_map(|cell| match stem.strip_prefix(cell.as_str())? {
            tail if bare(tail).is_empty() => Some((n, Tail::Name)),
            tail if ends(tail, &["вич", "віч"]) => Some((n, Tail::Son)),
            tail if ends(tail, &["вн", "ўн"]) => Some((n, Tail::Daughter)),
            _ => None,
        })
    })
}

/// One name written in two Slavic languages: «кулік» and «кулик», «ален» and «елен». Both are stems.
pub(crate) fn akin(a: &str, b: &str) -> bool {
    if let (Some(x), Some(y)) = (row_of(a), row_of(b)) {
        return x == y;
    }
    let (a, b) = (folded(a), folded(b));
    a.iter().any(|x| x.chars().count() >= 3 && b.contains(x))
}

/// The word without what the three spellings change: unstressed vowels, soft «т» and «д», doubled letters.
fn folded(stem: &str) -> Vec<String> {
    let lower = stem.to_lowercase();
    // «Восіпаў» is «Осипов».
    let starts = [Some(lower.as_str()), lower.strip_prefix("во")];
    let mut out: Vec<String> = Vec::new();
    for (n, start) in starts.iter().enumerate() {
        let Some(start) = start else { continue };
        let start = if n == 0 { (*start).to_string() } else { format!("о{start}") };
        // «Воўк» is «Волк», «Кавалёў» is «Ковалёв».
        for short_u in ["в", "л"] {
            let word = start.replace('ў', short_u).replace("дз", "д").replace("шч", "щ");
            let mut s = String::new();
            for c in word.chars() {
                let c = match c {
                    'а' | 'о' => 'а',
                    'е' | 'ё' | 'э' | 'я' | 'є' => 'е',
                    'и' | 'і' | 'ы' | 'ї' => 'и',
                    'у' | 'ю' => 'у',
                    'ц' => 'т',
                    'ґ' => 'г',
                    'й' | 'ь' | 'ъ' | '\'' | '’' | 'ʼ' => continue,
                    c => c,
                };
                if !s.ends_with(c) {
                    s.push(c);
                }
            }
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// All usual Latin spellings of a letter, as a regular expression.
fn ways(c: char) -> &'static str {
    match c {
        'а' | 'о' => "(?:ou|[ao])",
        'б' => "bb?",
        'в' => "(?:vv?|w|u|ff?)",
        'г' => "(?:gh|gg?|h)",
        'ґ' => "[gh]",
        // «Дзмітрый» may be "Dmitry", «Дмитрий» is "Dzmitry" in a Belarusian passport.
        'д' => "(?:dz|dd?)",
        'е' | 'э' | 'є' | 'ё' | 'я' => "[iyj]{0,2}[aeo]",
        'ж' => "(?:zh|[zjg])",
        'з' => "(?:zz?|s)",
        'и' | 'і' | 'ы' | 'ї' => "(?:ee|[iyj]{1,2})",
        'й' => "[iyj]{0,2}",
        'к' => "(?:ck|kk?|[cq])",
        'л' => "ll?",
        'м' => "mm?",
        'н' => "nn?",
        'п' => "pp?",
        'р' => "rr?",
        'с' => "ss?",
        'т' => "(?:th|ts|tt?|c)",
        'у' => "(?:ou|oo|[uw])",
        // «Дуброўская» is "Dubrouskaya", "Dubrovskaya", "Dubrowska" and at times "Dubroskaya".
        'ў' => "[vwul]?",
        'ф' => "(?:ph|ff?|v)",
        'х' => "(?:kh|ch|[hx])",
        'ц' => "(?:ts|tz|cz|zz?|[ct])",
        'ч' => "(?:tch|tsh|ch|cz|c)",
        'ш' => "(?:sch|sh|sz|s)",
        'щ' => "(?:shch|sch|shh|sc|sh|s)",
        'ю' => "[iyj]{0,2}u",
        // Dropped, an apostrophe of some kind, or "ie" for «ъ» in passports.
        'ь' | 'ъ' | '\'' | '’' | 'ʼ' => "(?:ie|[iyj])?",
        _ => "",
    }
}

fn spelled(stem: &str) -> String {
    // «дз» may be a single "d", «дж» is "j" in English.
    let stem = stem.replace("дз", "\u{1}").replace("дж", "\u{2}");
    stem.chars()
        .map(|c| match c {
            '\u{1}' => "(?:dz|d|z)",
            '\u{2}' => "(?:dzh|dz|j|gi|g)",
            c => ways(c),
        })
        .collect()
}

/// Endings in the nominative and, from a careless translator, in other cases.
const ENDING: &str = "(?:[iyj]{0,2}[aeou]?[iyj]{0,2}[aeiuy]?|[aeiyo]{1,2}(?:go|ho|mu|m))";

/// English and Italian forms that are not made letter by letter.
const OWN_FORMS: [(&str, &str); 6] = [
    ("матве", "matthew|matthias|mathew|matteo"),
    ("мацве", "matthew|matthias|mathew|matteo"),
    ("захар", "zacharias|zachariah|zachary|zaccaria"),
    ("лазар", "lazarus|lazzaro"),
    ("эмили", "emily"),
    ("стефани", "stephanie"),
];

fn pattern(name: &str, given: bool) -> Option<Regex> {
    let (_, stem, _) = split(name, given);
    // Three letters with all their spellings would fit too many words.
    if stem.chars().filter(|c| is_cyrillic(*c)).count() < 4 {
        return None;
    }
    let mut all = vec![format!("{}{ENDING}", spelled(&stem))];
    // «Дарафей» is «Дорофій» in Ukrainian.
    if let Some(short) = stem.trim_end_matches('й').strip_suffix('е').filter(|_| given) {
        all.push(format!("{}[iyj]{{1,2}}", spelled(short)));
    }
    // The translator may write a name by the rules of a neighbouring language: «Ольга» as "Volha".
    if let Some((n, tail)) = row_of(&stem).filter(|_| given) {
        let tail = match tail {
            Tail::Name => "",
            Tail::Son => "[iyj]{0,3}[aeo]?[iyj]?[aeo]?v[iyj](?:ch|cz|c)",
            Tail::Daughter => "[iyj]{0,3}[aeoi]?[iyj]?[aeo]?[vwu]n",
        };
        all.extend(GIVEN[n].iter().map(|s| format!("{}{tail}{ENDING}", spelled(s))));
    }
    all.extend(OWN_FORMS.iter().filter(|(s, _)| stem == *s).map(|(_, w)| (*w).to_string()));
    Regex::new(&format!("^(?:{})$", all.join("|"))).ok()
}

/// The way people type letters with marks; marks that are not letters go away.
fn typed(word: &str) -> String {
    let mut out = String::new();
    for c in word.to_lowercase().chars() {
        match c {
            'š' => out.push_str("sh"),
            'č' => out.push_str("ch"),
            'ž' => out.push_str("zh"),
            'ŝ' => out.push_str("shch"),
            'ŭ' | 'ǔ' => out.push('u'),
            // The Belarusian and Polish soft and hard letters.
            'ĺ' | 'ľ' | 'ł' => out.push('l'),
            'ś' => out.push('s'),
            'ź' => out.push('z'),
            'ć' => out.push_str("ts"),
            'ń' => out.push('n'),
            'â' => out.push_str("ia"),
            'û' => out.push_str("iu"),
            c if c.is_ascii_alphabetic() => out.push(c),
            c => out.extend(Some(plain_latin(c)).filter(char::is_ascii_alphabetic)),
        }
    }
    out
}

thread_local! {
    static KNOWN: RefCell<HashMap<(String, bool), Option<Regex>>> = RefCell::new(HashMap::new());
}

/// Whether `latin` is the Cyrillic word `name` in any usual spelling.
pub(crate) fn written(name: &str, latin: &str, given: bool) -> bool {
    if !name.chars().any(is_cyrillic) {
        return foreign::heard(name, latin).is_some();
    }
    if latin.chars().any(is_cyrillic) {
        return false;
    }
    KNOWN.with_borrow_mut(|known| {
        // Only for the documents of one sitting: names must not pile up in memory.
        if known.len() > 4000 {
            known.clear();
        }
        let re = known.entry((name.to_lowercase(), given)).or_insert_with(|| pattern(name, given));
        re.as_ref().is_some_and(|re| re.is_match(&typed(latin)))
    })
}

/// A place named by its adjective: "Yasenevo Region" is «Ясеневская область».
pub(crate) fn town(name: &str, latin: &str) -> bool {
    let (_, stem, _) = split(name, false);
    let base = ["ськ", "цьк", "ск", "цк"].iter().find_map(|e| stem.strip_suffix(e));
    base.filter(|b| b.chars().count() >= 4).is_some_and(|b| written(b, latin, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_known_in_every_romanisation() {
        for (name, given, list) in [
            ("Дуброўская", false, "Dubrouskaya Dubrovskaya Dubroŭskaja Dubrowskaya Dubrovskaia Dubrouskai Dubrovska"),
            ("Антонаўна", true, "Antonauna Antonaŭna Antonovna Antonawna Antonivna"),
            ("Дубровская", false, "Dubrouskaya Dubrovskaya Dubrovskaja Dubrovskaâ Dubrovska Dubrovskoy"),
            ("Семянюк", false, "Semianiuk Siemianiuk Semenyuk Semeniuk Sjemjanjuk Semânûk Semyanyuk"),
            ("Дарафей", true, "Darafei Dorofey Dorofei Darafiej Dorofij"),
            ("Цімафеевіч", true, "Tsimafeevich Timofeevich Cimafiejevič Timofeyevich Tsimafeyevich"),
            ("Ткачук", false, "Tkachuk Tkačuk Tkatchuk"),
            ("Щукин", false, "Shchukin Ŝukin Schukin Shchukina"),
            ("Ольга", true, "Olga Volha Olha Olʹga"),
            ("Николаевич", true, "Nikolaevich Mikalaevich Mikalayevich Mykolaiovych Nikolajevič"),
            ("Шульга", false, "Shulga Shulha Šuĺha Šulʹga Schulga"),
            ("Орлов", false, "Orlov Orlova Orlow"),
        ] {
            for latin in list.split(' ') {
                assert!(written(name, latin, given), "{name} {latin}");
            }
        }
        for (name, given, list) in [
            ("Дуброўская", false, "Sakalouskaya Dubova Dubrava Dobrynskaya Dubrovina"),
            ("Орлов", false, "Orlovich Karlov Orel"),
            ("Антонаўна", true, "Antonina Antonavich"),
            ("Гусев", false, "Husband House"),
            ("Берта", true, "Bernarda Robert"),
        ] {
            for latin in list.split(' ') {
                assert!(!written(name, latin, given), "{name} {latin}");
            }
        }
        assert!(town("Ясеневская", "Yasenevo") && !town("Ясеневская", "Yasen"));
    }

    #[test]
    fn one_name_in_two_languages() {
        for (a, b) in [
            ("кулік", "кулик"),
            ("жылінск", "жилинск"),
            ("сяргееўн", "сергеевн"),
            ("віктаравіч", "викторович"),
            ("ваўкавыск", "волковыск"),
            ("вольг", "ольг"),
            ("мікалаевіч", "николаевич"),
            ("рос", "росс"),
            ("ален", "елен"),
            ("каваленк", "коваленк"),
            ("сакалоўск", "соколовск"),
        ] {
            assert!(akin(a, b), "{a} {b}");
        }
        for (a, b) in [("кулік", "кулак"), ("пятроў", "потапов"), ("ганн", "инн"), ("сяргееўн", "сергеевич")]
        {
            assert!(!akin(a, b), "{a} {b}");
        }
    }
}
