//! Languages: detection, dates, transliteration and comparing names in different spellings.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    Be,
    Ru,
    Uk,
    En,
    It,
}

/// Which text of a paper that says the same in two languages goes into the document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Take {
    /// The program chooses.
    #[default]
    Auto,
    Both,
    Only(Lang),
}

pub const LANGS: [Lang; 5] = [Lang::Be, Lang::Ru, Lang::Uk, Lang::En, Lang::It];

impl Lang {
    /// The language's position in the be, ru, uk, en, it tables.
    pub fn column(self) -> usize {
        match self {
            Self::Be => 0,
            Self::Ru => 1,
            Self::Uk => 2,
            Self::En => 3,
            Self::It => 4,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Be => "be",
            Self::Ru => "ru",
            Self::Uk => "uk",
            Self::En => "en",
            Self::It => "it",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        LANGS.into_iter().find(|l| l.code() == code)
    }

    pub fn is_slavic(self) -> bool {
        matches!(self, Self::Be | Self::Ru | Self::Uk)
    }

    /// The language, judged by letters and frequent words.
    pub fn detect(text: &str) -> Self {
        let lower = text.to_lowercase();
        let count = |chars: &[char]| lower.chars().filter(|c| chars.contains(c)).count();
        let cyrillic = lower.chars().filter(|c| is_cyrillic(*c)).count();
        let latin = lower.chars().filter(char::is_ascii_alphabetic).count();
        if cyrillic > latin {
            let be = count(&['ў']) * 3 + count(&['ы', 'э']);
            let uk = count(&['ї', 'є', 'ґ']) * 3 + count(&['и', 'щ']);
            let i = count(&['і']);
            return match (i * 50 > cyrillic, be > uk) {
                (false, _) => Self::Ru,
                (true, true) => Self::Be,
                (true, false) => Self::Uk,
            };
        }
        let hits = |list: &[&str]| lower.split(|c: char| !c.is_alphabetic()).filter(|w| list.contains(w)).count();
        let it = hits(&["di", "il", "la", "che", "del", "della", "e", "per", "con", "nel", "un", "una", "dal", "le"]);
        let en = hits(&["the", "of", "and", "to", "in", "is", "by", "for", "on", "with", "or", "shall", "this", "a"]);
        if it > en { Self::It } else { Self::En }
    }
}

pub fn is_cyrillic(c: char) -> bool {
    ('\u{400}'..='\u{52f}').contains(&c)
}

// ---------------------------------------------------------------- dates

/// The name of a month in another language, as it stands after a day.
pub(crate) fn month_in(word: &str, lang: Lang) -> Option<&'static str> {
    let w = word.to_lowercase();
    let find = |m: &[(&str, &str); 12]| m.iter().position(|(a, b)| *a == w || *b == w);
    let n = MONTHS.iter().find_map(|(_, m)| find(m))?;
    MONTHS.iter().find(|(l, _)| *l == lang).map(|(_, m)| m[n].1)
}

/// Months: nominative and genitive. Where the forms are the same, the string is repeated.
const MONTHS: [(Lang, [(&str, &str); 12]); 5] = [
    (
        Lang::Ru,
        [
            ("январь", "января"),
            ("февраль", "февраля"),
            ("март", "марта"),
            ("апрель", "апреля"),
            ("май", "мая"),
            ("июнь", "июня"),
            ("июль", "июля"),
            ("август", "августа"),
            ("сентябрь", "сентября"),
            ("октябрь", "октября"),
            ("ноябрь", "ноября"),
            ("декабрь", "декабря"),
        ],
    ),
    (
        Lang::Be,
        [
            ("студзень", "студзеня"),
            ("люты", "лютага"),
            ("сакавік", "сакавіка"),
            ("красавік", "красавіка"),
            ("май", "мая"),
            ("чэрвень", "чэрвеня"),
            ("ліпень", "ліпеня"),
            ("жнівень", "жніўня"),
            ("верасень", "верасня"),
            ("кастрычнік", "кастрычніка"),
            ("лістапад", "лістапада"),
            ("снежань", "снежня"),
        ],
    ),
    (
        Lang::Uk,
        [
            ("січень", "січня"),
            ("лютий", "лютого"),
            ("березень", "березня"),
            ("квітень", "квітня"),
            ("травень", "травня"),
            ("червень", "червня"),
            ("липень", "липня"),
            ("серпень", "серпня"),
            ("вересень", "вересня"),
            ("жовтень", "жовтня"),
            ("листопад", "листопада"),
            ("грудень", "грудня"),
        ],
    ),
    (
        Lang::En,
        [
            ("January", "January"),
            ("February", "February"),
            ("March", "March"),
            ("April", "April"),
            ("May", "May"),
            ("June", "June"),
            ("July", "July"),
            ("August", "August"),
            ("September", "September"),
            ("October", "October"),
            ("November", "November"),
            ("December", "December"),
        ],
    ),
    (
        Lang::It,
        [
            ("gennaio", "gennaio"),
            ("febbraio", "febbraio"),
            ("marzo", "marzo"),
            ("aprile", "aprile"),
            ("maggio", "maggio"),
            ("giugno", "giugno"),
            ("luglio", "luglio"),
            ("agosto", "agosto"),
            ("settembre", "settembre"),
            ("ottobre", "ottobre"),
            ("novembre", "novembre"),
            ("dicembre", "dicembre"),
        ],
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Date {
    pub year: Option<i32>,
    pub month: u32,
    pub day: Option<u32>,
}

impl Date {
    /// Days from a fixed point; the middle of what is not known.
    pub(crate) fn number(self) -> Option<i64> {
        Some(days_from_civil(self.year?, self.month, self.day.unwrap_or(15)))
    }

    /// Shifts by a number of days. Unknown parts stay unknown.
    pub fn shift(self, days: i64) -> Self {
        let n = days_from_civil(self.year.unwrap_or(2023), self.month, self.day.unwrap_or(15)) + days;
        let (y, m, d) = civil_from_days(n);
        Self { year: self.year.map(|_| y), month: m, day: self.day.map(|_| d) }
    }

    fn valid(self) -> bool {
        (1..=12).contains(&self.month) && self.day.is_none_or(|d| (1..=31).contains(&d))
    }
}

pub(crate) fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((yoe + era * 400 + i64::from(m <= 2)) as i32, m, d)
}

/// A date written with words only: «двадцать шестого апреля две тысячи двадцать четвёртого года».
pub fn date_in_words(text: &str) -> Option<Date> {
    let lower = text.to_lowercase().replace(['’', 'ʼ'], "'").replace('ё', "е").replace('-', " ");
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
    let (at, month) = words.iter().enumerate().find_map(|(i, w)| month_word(w).map(|m| (i, m.2)))?;
    let number = |list: &[&str]| -> Option<u32> {
        let (mut total, mut last, mut any) = (0, 0, false);
        for w in list {
            if let Ok(n) = w.parse::<u32>() {
                return Some(n);
            }
            let Some(n) = numeral(w) else { continue };
            any = true;
            match n {
                1000 => total += last.max(1) * 1000,
                100 => total += last.max(1) * 100,
                n => total += n,
            }
            if n >= 100 && last > 0 {
                total -= last;
            }
            last = if n < 100 { n } else { 0 };
        }
        any.then_some(total)
    };
    // «26 апреля» has the day before the month, "April the third" after it.
    let (day, rest) = match number(&words[..at]) {
        Some(d) => (d, &words[at + 1..]),
        None => {
            let size = words[at + 1..].iter().take_while(|w| numeral(w).is_none_or(|n| n < 100)).count().min(2);
            (number(&words[at + 1..at + 1 + size])?, &words[at + 1 + size..])
        }
    };
    let year = number(rest).map(|y| y as i32);
    let date = Date { year, month, day: Some(day) };
    (date.valid() && day > 0 && year.is_none_or(|y| (1800..2200).contains(&y))).then_some(date)
}

/// The value of one numeral in any case and any of the five languages. Hundreds and thousands stand alone: 100, 1000.
fn numeral(word: &str) -> Option<u32> {
    // Italian writes the whole number as one word.
    if let Some(rest) = word.strip_prefix("duemila") {
        return Some(2000 + if rest.is_empty() { 0 } else { numeral(rest)? });
    }
    if let Some(rest) = word.strip_prefix("millenovecento") {
        return Some(1900 + if rest.is_empty() { 0 } else { numeral(rest)? });
    }
    const ITALIAN: [(&str, u32); 8] = [
        ("vent", 20),
        ("trent", 30),
        ("quarant", 40),
        ("cinquant", 50),
        ("sessant", 60),
        ("settant", 70),
        ("ottant", 80),
        ("novant", 90),
    ];
    const ITALIAN_UNITS: [&str; 20] = [
        "zero",
        "uno",
        "due",
        "tre",
        "quattro",
        "cinque",
        "sei",
        "sette",
        "otto",
        "nove",
        "dieci",
        "undici",
        "dodici",
        "tredici",
        "quattordici",
        "quindici",
        "sedici",
        "diciassette",
        "diciotto",
        "diciannove",
    ];
    if word == "primo" {
        return Some(1);
    }
    if let Some(i) = ITALIAN_UNITS.iter().position(|u| *u == word) {
        return Some(i as u32);
    }
    for (tens, value) in ITALIAN {
        if let Some(rest) = word.strip_prefix(tens) {
            let rest = rest.strip_prefix(['i', 'a']).unwrap_or(rest).replace('é', "e");
            if rest.is_empty() {
                return Some(value);
            }
            if let Some(i) = ITALIAN_UNITS[1..10].iter().position(|u| *u == rest) {
                return Some(value + i as u32 + 1);
            }
        }
    }
    // Beginnings of words, longer ones first.
    const STEMS: &[(&str, u32)] = &[
        ("одиннадцат", 11),
        ("одинадцят", 11),
        ("адзінаццат", 11),
        ("двенадцат", 12),
        ("дванадцят", 12),
        ("дванаццат", 12),
        ("тринадцат", 13),
        ("тринадцят", 13),
        ("трынаццат", 13),
        ("четырнадцат", 14),
        ("чотирнадцят", 14),
        ("чатырнаццат", 14),
        ("пятнадцат", 15),
        ("п'ятнадцят", 15),
        ("пятнаццат", 15),
        ("шестнадцат", 16),
        ("шістнадцят", 16),
        ("шаснаццат", 16),
        ("семнадцат", 17),
        ("сімнадцят", 17),
        ("сямнаццат", 17),
        ("восемнадцат", 18),
        ("вісімнадцят", 18),
        ("васямнаццат", 18),
        ("девятнадцат", 19),
        ("дев'ятнадцят", 19),
        ("дзевятнаццат", 19),
        ("двадцат", 20),
        ("двадцят", 20),
        ("дваццат", 20),
        ("дваццац", 20),
        ("тридцат", 30),
        ("тридцят", 30),
        ("трыццат", 30),
        ("трыццац", 30),
        ("сорок", 40),
        ("сарак", 40),
        ("пятьдесят", 50),
        ("пятидесят", 50),
        ("п'ятдесят", 50),
        ("пяцьдзесят", 50),
        ("пяцідзясят", 50),
        ("шестьдесят", 60),
        ("шестидесят", 60),
        ("шістдесят", 60),
        ("шэсцьдзесят", 60),
        ("семьдесят", 70),
        ("семидесят", 70),
        ("сімдесят", 70),
        ("семдзесят", 70),
        ("восемьдесят", 80),
        ("восьмидесят", 80),
        ("вісімдесят", 80),
        ("восемдзесят", 80),
        ("девяност", 90),
        ("дев'яност", 90),
        ("дзевяност", 90),
        ("девятьсот", 900),
        ("дев'ятсот", 900),
        ("дзевяцьсот", 900),
        ("тысяч", 1000),
        ("тисяч", 1000),
        ("перв", 1),
        ("перш", 1),
        ("втор", 2),
        ("друг", 2),
        ("трет", 3),
        ("трэц", 3),
        ("четверт", 4),
        ("чацверт", 4),
        ("чацвёрт", 4),
        ("пят", 5),
        ("п'ят", 5),
        ("шест", 6),
        ("шост", 6),
        ("седьм", 7),
        ("сьом", 7),
        ("сем", 7),
        ("сём", 7),
        ("восьм", 8),
        ("дев'ят", 9),
        ("девят", 9),
        ("дзявят", 9),
        ("дзевят", 9),
        ("десят", 10),
        ("дзясят", 10),
        ("дзесят", 10),
        ("две", 2),
        ("дві", 2),
        ("дзве", 2),
        ("двух", 2),
        ("одна", 1),
        ("eleven", 11),
        ("twel", 12),
        ("thirteen", 13),
        ("fourteen", 14),
        ("fifteen", 15),
        ("sixteen", 16),
        ("seventeen", 17),
        ("eighteen", 18),
        ("nineteen", 19),
        ("twent", 20),
        ("thirt", 30),
        ("fort", 40),
        ("fift", 5),
        ("sixt", 6),
        ("sevent", 7),
        ("eight", 8),
        ("ninet", 90),
        ("first", 1),
        ("second", 2),
        ("third", 3),
        ("four", 4),
        ("nin", 9),
        ("ten", 10),
        ("hundred", 100),
        ("thousand", 1000),
    ];
    const ENGLISH: &[(&str, u32)] = &[
        ("one", 1),
        ("two", 2),
        ("three", 3),
        ("five", 5),
        ("six", 6),
        ("seven", 7),
        ("fifty", 50),
        ("sixty", 60),
        ("seventy", 70),
        ("eighty", 80),
        ("fiftieth", 50),
        ("sixtieth", 60),
        ("seventieth", 70),
        ("eightieth", 80),
    ];
    let exact = ENGLISH.iter().find(|(w, _)| *w == word);
    exact.or_else(|| STEMS.iter().find(|(s, _)| word.starts_with(s))).map(|(_, n)| *n)
}

/// The word «года» at the end, with the space before it.
pub fn year_word(text: &str) -> Option<&str> {
    let (head, last) = text.trim_end().rsplit_once(char::is_whitespace)?;
    ["года", "году", "год", "року", "рік", "годзе", "г.", "р."].contains(&last).then(|| &text[head.len()..])
}

/// A date in the usual form: «12 марта 2023».
pub fn plain_date(date: Date, lang: Lang) -> String {
    let months = MONTHS.iter().find(|(l, _)| *l == lang).map_or(&MONTHS[0].1, |(_, m)| m);
    let month = months[(date.month as usize).clamp(1, 12) - 1].1;
    let mut out = date.day.map_or_else(String::new, |d| format!("{d} "));
    out.push_str(month);
    if let Some(y) = date.year {
        out.push_str(&format!(" {y}"));
    }
    out
}

/// A date in the text with the positions of its parts, so the value can change while the format stays.
#[derive(Debug, Clone)]
pub struct DateSpot {
    pub range: Range<usize>,
    pub date: Date,
    day: Option<Range<usize>>,
    month: Range<usize>,
    year: Option<Range<usize>>,
    word: Option<(Lang, bool)>,
}

static DATE_WORDS: LazyLock<(Regex, Regex, Regex, Regex)> = LazyLock::new(|| {
    let mut names: Vec<&str> = MONTHS.iter().flat_map(|(_, m)| m.iter().flat_map(|(a, b)| [*a, *b])).collect();
    names.extend(SHORT_MONTHS);
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    names.dedup();
    let m = names.join("|");
    let re = |p: String| Regex::new(&p).expect("valid rule");
    (
        re(format!(
            r"(?i)\b(?P<d>\d{{1,2}})(?:-?(?:го|е|st|nd|rd|th)|º|°)?[»”\x22]?\s+(?:day\s+)?(?:of\s+|di\s+)?(?P<m>{m})\b(?:[,.]{{0,2}}\s+(?:del\s+)?(?P<y>\d{{4}}))?"
        )),
        re(format!(r"(?i)\b(?P<m>{m})\.?\s+(?P<d>\d{{1,2}})(?:st|nd|rd|th)?(?:,?\s+(?P<y>\d{{4}}))\b")),
        re(format!(r"(?i)\b(?P<m>{m})\s+(?P<y>\d{{4}})\b")),
        // «2016 года сентября месяца 14 числа» in certificates.
        re(format!(
            r"(?i)\b(?P<y>\d{{4}})\s+(?:года|году|г\.|року|рік|р\.|годзе)\s+(?P<m>{m})\s+(?:(?:месяца|місяця)\s+)?(?P<d>\d{{1,2}})\b"
        )),
    )
});
/// English months cut to three letters: "25 Nov 2023".
const SHORT_MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
static DATE_MDY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?P<m>\d{1,2})[/-](?P<d>\d{1,2})[/-](?P<y>\d{4}|\d{2})\b").expect("valid rule"));
static DATE_DMY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?P<d>\d{1,2})[./-](?P<m>\d{1,2})[./-](?P<y>\d{4}|\d{2})\b").expect("valid rule"));
static DATE_YMD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?P<y>\d{4})-(?P<m>\d{2})-(?P<d>\d{2})\b").expect("valid rule"));

pub fn dates(text: &str) -> Vec<DateSpot> {
    dates_in(text, false)
}

/// `american`: in a date made of numbers the month comes first.
pub fn dates_in(text: &str, american: bool) -> Vec<DateSpot> {
    let numeric = if american { &*DATE_MDY } else { &*DATE_DMY };
    let mut out: Vec<DateSpot> = Vec::new();
    for rule in [&DATE_WORDS.3, &DATE_WORDS.0, &DATE_WORDS.1, &DATE_WORDS.2, &*DATE_YMD, numeric, &*DATE_DMY] {
        for c in rule.captures_iter(text) {
            let range = c.get(0).expect("there is a match").range();
            if out.iter().any(|o| o.range.start < range.end && range.start < o.range.end) {
                continue;
            }
            let get = |n: &str| c.name(n).map(|m| m.range());
            let num = |r: &Range<usize>| text[r.clone()].parse::<i32>().ok();
            let (Some(month_at), day_at, year_at) = (get("m"), get("d"), get("y")) else {
                continue;
            };
            let word = month_word(&text[month_at.clone()]);
            let month = word.map(|w| w.2).or_else(|| num(&month_at).map(|n| n as u32));
            let year = year_at.as_ref().and_then(num).map(|y| match y {
                0..=39 => 2000 + y,
                40..=99 => 1900 + y,
                y => y,
            });
            let date = Date { year, month: month.unwrap_or(0), day: day_at.as_ref().and_then(num).map(|d| d as u32) };
            if date.valid() {
                out.push(DateSpot {
                    range,
                    date,
                    day: day_at,
                    month: month_at,
                    year: year_at,
                    word: word.map(|w| (w.0, w.1)),
                });
            }
        }
    }
    out.sort_by_key(|d| d.range.start);
    out
}

fn month_word_in(word: &str, lang: Lang) -> Option<u32> {
    let w = word.to_lowercase();
    let months = &MONTHS.iter().find(|(l, _)| *l == lang)?.1;
    months.iter().position(|(a, b)| a.to_lowercase() == w || b.to_lowercase() == w).map(|i| i as u32 + 1)
}

/// The language, whether it is genitive, the month number.
fn month_word(word: &str) -> Option<(Lang, bool, u32)> {
    let w = word.to_lowercase();
    for (lang, months) in &MONTHS {
        for (i, (nominative, genitive)) in months.iter().enumerate() {
            if w == genitive.to_lowercase() {
                return Some((*lang, true, i as u32 + 1));
            }
            if w == *nominative {
                return Some((*lang, false, i as u32 + 1));
            }
        }
    }
    let short = SHORT_MONTHS.iter().position(|m| m.to_lowercase() == w)?;
    Some((Lang::En, false, short as u32 + 1))
}

impl DateSpot {
    /// Written with numbers only.
    pub fn is_numeric(&self) -> bool {
        self.word.is_none()
    }

    /// Replacements inside the text that put another date in the same format in this place.
    pub fn edits(&self, text: &str, new: Date, lang: Lang) -> Vec<(Range<usize>, String)> {
        let same_width = |r: &Range<usize>, n: u32| {
            if text[r.clone()].starts_with('0') || (r.len() == 2 && self.word.is_none()) {
                format!("{n:02}")
            } else {
                n.to_string()
            }
        };
        let mut out = Vec::new();
        if let (Some(r), Some(d)) = (&self.day, new.day) {
            // "1st" → "14th", "1º" → "14".
            let tail = text[r.end..].to_lowercase();
            let old = ["st", "nd", "rd", "th", "º", "°"].into_iter().find(|s| tail.starts_with(s));
            let suffix = match (old, d) {
                (None, _) => "",
                (Some("º" | "°"), 1) => "º",
                (Some("º" | "°"), _) => "",
                _ => ordinal(d),
            };
            out.push((r.start..r.end + old.map_or(0, str::len), same_width(r, d) + suffix));
        }
        let month = match self.word {
            Some((guess, genitive)) => {
                // «Мая» exists in both Russian and Belarusian: the document's language decides.
                let here = month_word_in(&text[self.month.clone()], lang).is_some();
                let lang = if here { lang } else { guess };
                let table = &MONTHS.iter().find(|(l, _)| *l == lang).expect("a language from the table").1;
                let pair = table[new.month as usize - 1];
                let sample = &text[self.month.clone()];
                if lang == Lang::En && sample.len() == 3 && !sample.eq_ignore_ascii_case("may") {
                    out.push((self.month.clone(), like_case(sample, SHORT_MONTHS[new.month as usize - 1])));
                    if let (Some(r), Some(y)) = (&self.year, new.year) {
                        out.push((r.clone(), y.to_string()));
                    }
                    return out;
                }
                like_case(&text[self.month.clone()], if genitive { pair.1 } else { pair.0 })
            }
            None => same_width(&self.month, new.month),
        };
        out.push((self.month.clone(), month));
        if let (Some(r), Some(y)) = (&self.year, new.year) {
            out.push((r.clone(), if r.len() == 2 { format!("{:02}", y.rem_euclid(100)) } else { y.to_string() }));
        }
        out
    }
}

/// The English ending of an ordinal number.
pub fn ordinal(n: u32) -> &'static str {
    match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    }
}

/// Repeats the sample's letter case: ALL CAPITALS, Capitalised or lower case.
pub fn like_case(sample: &str, word: &str) -> String {
    let mut letters = sample.chars().filter(|c| c.is_alphabetic());
    let first_upper = letters.next().is_some_and(char::is_uppercase);
    let mut rest = letters.peekable();
    let all_upper = first_upper && rest.peek().is_some() && rest.all(char::is_uppercase);
    if all_upper {
        return word.to_uppercase();
    }
    let mut chars = word.chars();
    match chars.next() {
        Some(c) if first_upper => c.to_uppercase().chain(chars).collect(),
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------- Latin spelling

/// Transliteration as in passports: ICAO for Russian, their own systems for Belarusian and Ukrainian.
pub fn to_latin(text: &str, lang: Lang) -> String {
    let mut out = String::new();
    let mut word_start = true;
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let lower = c.to_lowercase().next().unwrap_or(c);
        let after_vowel = i > 0 && "аеёиоуыэюяіїє".contains(chars[i - 1].to_lowercase().next().unwrap_or(' '));
        let s: &str = match (lower, lang) {
            ('а', _) => "a",
            ('б', _) => "b",
            ('в', _) => "v",
            ('г', Lang::Ru) => "g",
            ('г', Lang::Uk) if i > 0 && matches!(chars[i - 1], 'з' | 'З') => "gh",
            ('г', _) => "h",
            ('ґ', _) => "g",
            ('д', _) => "d",
            ('е', Lang::Be) if word_start || after_vowel => "ye",
            ('е', Lang::Be) => "e",
            ('е', _) => "e",
            ('ё', Lang::Be) => "io",
            ('ё', _) => "e",
            ('є', _) if word_start => "ye",
            ('є', _) => "ie",
            ('ж', _) => "zh",
            ('з', _) => "z",
            ('и', Lang::Uk) => "y",
            ('и' | 'і', _) => "i",
            ('ї', _) if word_start => "yi",
            ('ї', _) => "i",
            ('й', Lang::Uk) if word_start => "y",
            ('й', _) => "i",
            ('к', _) => "k",
            ('л', _) => "l",
            ('м', _) => "m",
            ('н', _) => "n",
            ('о', _) => "o",
            ('п', _) => "p",
            ('р', _) => "r",
            ('с', _) => "s",
            ('т', _) => "t",
            ('у' | 'ў', _) => "u",
            ('ф', _) => "f",
            ('х', _) => "kh",
            ('ц', _) => "ts",
            ('ч', _) => "ch",
            ('ш', _) => "sh",
            ('щ', _) => "shch",
            ('ъ', _) => "ie",
            ('ы', _) => "y",
            ('ь' | '\'' | '’' | 'ʼ', _) => "",
            ('э', _) => "e",
            ('ю', Lang::Uk) if word_start => "yu",
            ('я', Lang::Uk) if word_start => "ya",
            ('ю', _) => "iu",
            ('я', _) => "ia",
            _ => {
                out.push(c);
                word_start = !c.is_alphabetic();
                continue;
            }
        };
        word_start = false;
        if c.is_uppercase() {
            // The last letter of a word in capitals has no next one: «ИЛЬЯ» is not "ILIa".
            let next = chars.get(i + 1).filter(|n| n.is_alphabetic());
            let next_upper = next.map_or(i > 0 && chars[i - 1].is_uppercase(), |n| n.is_uppercase());
            let mut it = s.chars();
            if let Some(f) = it.next() {
                out.extend(f.to_uppercase());
                if next_upper {
                    out.extend(it.flat_map(char::to_uppercase));
                } else {
                    out.extend(it);
                }
            }
        } else {
            out.push_str(s);
        }
    }
    out
}

/// An approximate Cyrillic spelling of a Latin name. A person always checks it.
pub fn to_cyrillic(text: &str, lang: Lang) -> String {
    let i = if lang == Lang::Ru { "и" } else { "і" };
    let pairs: [(&str, &str); 44] = [
        ("shch", "щ"),
        ("sch", "ш"),
        ("sh", "ш"),
        ("ch", "ч"),
        ("zh", "ж"),
        ("kh", "х"),
        ("ts", "ц"),
        ("ph", "ф"),
        ("th", "т"),
        ("ck", "к"),
        ("gli", "ли"),
        ("gn", "нь"),
        ("gh", "г"),
        ("yu", "ю"),
        ("ya", "я"),
        ("iu", "ю"),
        ("ia", "ия"),
        ("oo", "у"),
        ("ee", "и"),
        ("a", "а"),
        ("b", "б"),
        ("c", "к"),
        ("d", "д"),
        ("e", "е"),
        ("f", "ф"),
        ("g", "г"),
        ("h", "х"),
        ("i", "и"),
        ("j", "дж"),
        ("k", "к"),
        ("l", "л"),
        ("m", "м"),
        ("n", "н"),
        ("o", "о"),
        ("p", "п"),
        ("q", "к"),
        ("r", "р"),
        ("s", "с"),
        ("t", "т"),
        ("u", "у"),
        ("v", "в"),
        ("w", "в"),
        ("x", "кс"),
        ("z", "з"),
    ];
    let mut out = String::new();
    for part in split_words(text) {
        let sample = part;
        let mut rest: String = part.to_lowercase().chars().map(plain_latin).collect();
        let mut word = String::new();
        while !rest.is_empty() {
            if let Some((from, to)) = pairs.iter().find(|(f, _)| rest.starts_with(f)) {
                word.push_str(&to.replace('и', i));
                rest.drain(..from.len());
            } else {
                let c = rest.remove(0);
                match c {
                    'y' if word.is_empty() => word.push('й'),
                    'y' => word.push_str(i),
                    c => word.push(c),
                }
            }
        }
        out.push_str(&if sample.chars().any(char::is_alphabetic) { like_case(sample, &word) } else { word });
    }
    out
}

fn split_words(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev = None;
    for (i, c) in text.char_indices() {
        if prev.is_some_and(|p: bool| p != c.is_alphabetic()) {
            out.push(&text[start..i]);
            start = i;
        }
        prev = Some(c.is_alphabetic());
    }
    out.push(&text[start..]);
    out
}

pub(crate) fn plain_latin(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ä' | 'ą' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'ė' | 'ę' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ŭ' => 'u',
        'ł' => 'l',
        'ń' | 'ñ' => 'n',
        'ś' => 's',
        'ź' | 'ż' => 'z',
        'ć' => 'c',
        c => c,
    }
}

/// The consonant skeleton of a word: the same for «Ковалёвой», "Kovaleva", "Kavaliova".
pub fn skeleton(word: &str) -> String {
    let lower: String = word.to_lowercase();
    // «Кавалёў» is «Кавалёва» without the ending.
    let lower = lower.replace('ў', "в").replace('ŭ', "v");
    let latin = if lower.chars().any(is_cyrillic) { to_latin(&lower, Lang::Ru) } else { lower };
    let latin = latin.replace('š', "sh").replace('č', "ch").replace('ž', "zh");
    let latin: String = latin.chars().map(plain_latin).collect();
    // The order matters: longer combinations come first.
    let steps = [
        ("shch", "s"),
        ("sch", "s"),
        ("sh", "s"),
        ("sc", "sk"),
        ("zh", "z"),
        ("tch", "c"),
        ("ch", "c"),
        ("kh", "h"),
        ("ph", "f"),
        ("ts", "c"),
        ("tz", "c"),
        ("ck", "k"),
        ("dz", "d"),
        ("x", "ks"),
        ("w", "v"),
        ("q", "k"),
        ("g", "h"),
    ];
    let mut s = latin;
    for (from, to) in steps {
        s = s.replace(from, to);
    }
    let mut out = String::new();
    for c in s.chars() {
        // For the first vowel it matters that it is there, not which one it is.
        let c = match c {
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'j' if out.is_empty() => 'a',
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'j' => continue,
            // "Elisa" is «Элиза» in Russian.
            'z' => 's',
            c if c.is_alphanumeric() => c,
            _ => continue,
        };
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

pub fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = prev + usize::from(ca != *cb);
            prev = row[j + 1];
            row[j + 1] = cost.min(row[j] + 1).min(prev + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::splice;

    #[test]
    fn languages_of_the_corpus_are_recognised() {
        for raw in [
            include_str!("../../../tests/fixtures/synthetic/corpus.json"),
            include_str!("../../../tests/fixtures/synthetic/control.json"),
        ] {
            let docs: std::collections::BTreeMap<String, String> = serde_json::from_str(raw).unwrap();
            for (code, text) in docs {
                assert_eq!(Lang::detect(&text).code(), code);
            }
        }
    }

    #[test]
    fn dates_move_and_keep_their_look() {
        let moved = |t: &str| {
            let d = dates(t);
            assert_eq!(d.len(), 1, "{t}");
            splice(t, d[0].edits(t, d[0].date.shift(20), Lang::detect(t)))
        };
        assert_eq!(moved("от 14 марта 2024 года"), "от 3 апреля 2024 года");
        assert_eq!(moved("03.07.1981"), "23.07.1981");
        assert_eq!(moved("il 9 giugno 1974,"), "il 29 giugno 1974,");
        assert_eq!(moved("December 20, 2023"), "January 9, 2024");
        assert_eq!(moved("22 лістапада 1990"), "12 снежня 1990");
        assert_eq!(moved("2024-02-28"), "2024-03-19");
        assert_eq!(moved("ЛЮТИЙ 2025"), "БЕРЕЗЕНЬ 2025");
        assert!(dates("пункт 45.99.12").is_empty());
    }

    #[test]
    fn skeleton_joins_spellings_and_separates_names() {
        for (a, b) in
            [("Ковалёв", "Kovalev"), ("Мельникова", "Melnikava"), ("Гриценко", "Hrytsenko"), ("Шульга", "Shulga")]
        {
            assert_eq!(skeleton(a), skeleton(b), "{a} {b}");
        }
        assert_ne!(skeleton("Дубров"), skeleton("Ветров"));
    }

    #[test]
    fn passport_spelling() {
        assert_eq!(to_latin("Вольга Мельнікава", Lang::Be), "Volha Melnikava");
        assert_eq!(to_latin("Юрій Гриценко", Lang::Uk), "Yurii Hrytsenko");
        assert_eq!(to_latin("ЩУКИН Артём", Lang::Ru), "SHCHUKIN Artem");
        assert_eq!(to_latin("ИЛЬЯ ЮРЬЕВИЧ, Ю. Я. Щукин", Lang::Ru), "ILIA IUREVICH, Iu. Ia. Shchukin");
        assert_eq!(to_cyrillic("Marco Rossi", Lang::Ru), "Марко Росси");
    }
}
