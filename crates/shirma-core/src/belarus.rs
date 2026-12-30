//! Russian names in Belarusian spelling. First names, patronymics and towns have traditional forms and are in lists;
//! other words follow the rules that need no stress: «ци» → «цы», «ди» → «дзі», «в» after a vowel → «ў». Whether an
//! «о» or «е» without stress becomes «а» or «я» cannot be seen in the letters: it stays, and the person looks at it.

use crate::lang::like_case;
use crate::mock::{Class, split};
use std::sync::LazyLock;

/// Six cases: nominative, genitive, dative, accusative, instrumental, locative.
type Forms = [String; 6];

struct Row {
    be: Forms,
    ru: Forms,
    town: bool,
    female: bool,
}

static ROWS: LazyLock<Vec<Row>> = LazyLock::new(|| {
    let given = include_str!("given.txt").lines().map(|l| (l, false));
    let more = include_str!("belarus.txt").lines().map(|l| (l, l.ends_with("|town")));
    let row = |(line, town): (&str, bool)| {
        let mut cells = line.split('|').map(str::to_lowercase);
        let (be, ru) = (cells.next()?, cells.next()?);
        Some(Row { female: ru.ends_with(['а', 'я']), be: belarusian(&be, town), ru: russian(&ru), town })
    };
    given.chain(more).filter(|(l, _)| !l.starts_with('#')).filter_map(row).collect()
});

/// The name inside a patronymic, up to «-ич» or «-на»: be|ru.
const FATHERS: &str = "аляксандрав|александров аляксеев|алексеев анатольев|анатольев андрэев|андреев антонав|антонов \
аркадзьев|аркадьев арцёмав|артёмов барысав|борисов багданав|богданов вадзімав|вадимов валянцінав|валентинов \
валер'ев|валерьев васільев|васильев віктарав|викторов вітальев|витальев уладзімірав|владимиров \
уладзіславав|владиславов вячаславав|вячеславов генадзьев|геннадьев георгіев|георгиев рыгорав|григорьев \
дзянісав|денисов дзмітрыев|дмитриев яўгенав|евгеньев ягорав|егоров іванав|иванов ігарав|игорев казімірав|казимиров \
канстанцінав|константинов леанідав|леонидов максімав|максимов міхайлав|михайлов мікалаев|николаев алегав|олегов \
паўлав|павлов пятров|петров раманав|романов русланав|русланов сямёнав|семёнов сяргеев|сергеев станіславав|станиславов \
сцяпанав|степанов фёдарав|фёдоров эдуардав|эдуардов юр'ев|юрьев яраславав|ярославов";

fn forms(name: &str, stem: &str, ends: [&str; 5]) -> Forms {
    let [a, b, c, d, e] = ends.map(|e| format!("{stem}{e}"));
    [name.to_string(), a, b, c, d, e]
}

/// Only the nominative is known.
fn alone(name: &str) -> Forms {
    let mut out = Forms::default();
    out[0] = name.to_string();
    out
}

fn cut(name: &str) -> &str {
    name.char_indices().next_back().map_or(name, |(i, _)| &name[..i])
}

fn russian(name: &str) -> Forms {
    let stem = cut(name);
    match name {
        "павел" => forms(name, "павл", ["а", "у", "а", "ом", "е"]),
        "пётр" => forms(name, "петр", ["а", "у", "а", "ом", "е"]),
        _ if name.ends_with(['о', 'е', 'ы', 'и']) || name.ends_with("ок") || name.ends_with("ец") => {
            alone(name)
        }
        // «Сморгонь» is feminine, unlike «Гомель».
        "сморгонь" => forms(name, stem, ["и", "и", "ь", "ью", "и"]),
        "мстиславль" => alone(name),
        _ if name.ends_with("ия") => forms(name, stem, ["и", "и", "ю", "ей", "и"]),
        _ if name.ends_with('я') => forms(name, stem, ["и", "е", "ю", "ей", "е"]),
        _ if name.ends_with(['а']) => {
            let soft = stem.ends_with(['г', 'к', 'х', 'ж', 'ш', 'ч']);
            let ins = if stem.ends_with(['ж', 'ш', 'ч', 'ц']) { "ей" } else { "ой" };
            forms(name, stem, [if soft { "и" } else { "ы" }, "е", "у", ins, "е"])
        }
        _ if name.ends_with("ий") => forms(name, stem, ["я", "ю", "я", "ем", "и"]),
        _ if name.ends_with(['й', 'ь']) => forms(name, stem, ["я", "ю", "я", "ем", "е"]),
        _ => forms(name, name, ["а", "у", "а", "ом", "е"]),
    }
}

fn belarusian(name: &str, town: bool) -> Forms {
    let stem = cut(name);
    match name {
        "павел" => forms(name, "паўл", ["а", "у", "а", "ам", "е"]),
        "пётр" => forms(name, "пятр", ["а", "у", "а", "ом", "ы"]),
        "васіль" => forms(name, stem, ["я", "ю", "я", "ём", "і"]),
        "смаргонь" => forms(name, stem, ["і", "і", "ь", "ню", "і"]),
        _ if name.ends_with(['о', 'е', 'ы', 'і']) || name.ends_with("ак") || name.ends_with("ец") => {
            alone(name)
        }
        _ if name.ends_with('я') => forms(name, stem, ["і", "і", "ю", "яй", "і"]),
        _ if name.ends_with('а') => {
            // «Вольга» → «Вользе», «Вераніка» → «Вераніцы», «Тамара» → «Тамары».
            let last = stem.chars().next_back().unwrap_or(' ');
            let dative = match last {
                'г' => "зе",
                'к' => "цы",
                'х' => "се",
                'д' => "дзе",
                'т' => "це",
                'р' => "ры",
                'ш' => "шы",
                'ц' => "цы",
                _ => "",
            };
            let dative = if dative.is_empty() { format!("{stem}е") } else { format!("{}{dative}", cut(stem)) };
            let mut out = forms(name, stem, [if "гкх".contains(last) { "і" } else { "ы" }, "", "у", "ай", ""]);
            (out[2], out[5]) = (dative.clone(), dative);
            out
        }
        _ if name.ends_with(['й', 'ь']) => forms(name, stem, ["я", "ю", "я", "ем", "і"]),
        _ => {
            let whole = name.strip_suffix('ў').map_or(name.to_string(), |s| format!("{s}в"));
            let place = match whole.chars().next_back() {
                _ if town && whole.ends_with("цк") || whole.ends_with("ск") => "у",
                Some('р' | 'ж' | 'ш') => "ы",
                Some('г' | 'к' | 'х') => "у",
                _ => "е",
            };
            forms(name, &whole, ["а", "у", "а", "ам", place])
        }
    }
}

fn plain(word: &str) -> String {
    word.to_lowercase().replace('ё', "е")
}

fn row(word: &str, town: bool, female: Option<bool>) -> Option<(&'static Row, usize)> {
    let word = plain(word);
    let list = || ROWS.iter().filter(|r| r.town == town && (town || female.is_none_or(|f| f == r.female)));
    // A nominative is more likely: «Александра» is a woman unless something tells otherwise.
    let find = |cases: std::ops::Range<usize>| {
        list().find_map(|r| cases.clone().find(|c| plain(&r.ru[*c]) == word).map(|c| (r, c)))
    };
    find(0..1).or_else(|| find(1..6)).filter(|(r, c)| !r.be[*c].is_empty())
}

/// «Олеговне» → «Алегаўне».
fn patronymic(word: &str) -> Option<String> {
    let w = plain(word);
    FATHERS.split_whitespace().filter_map(|p| p.split_once('|')).find_map(|(be, ru)| {
        let tail = w.strip_prefix(plain(ru).as_str())?;
        if let Some(end) = tail.strip_prefix("ич") {
            let end = ["", "а", "у", "ем", "е"].iter().position(|e| *e == end)?;
            return Some(format!("{be}іч{}", ["", "а", "у", "ам", "у"][end]));
        }
        let end = ["а", "ы", "е", "у", "ой", "ою"].iter().position(|e| Some(*e) == tail.strip_prefix('н'))?;
        Some(format!("{}ўн{}", cut(be), ["а", "ы", "е", "у", "ай", "аю"][end]))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sort {
    Given,
    Surname,
    /// A town, or a word of an address.
    Place,
}

/// A Russian word in Belarusian letters, in the same case.
pub(crate) fn word(word: &str, sort: Sort, female: Option<bool>) -> String {
    let known = match sort {
        Sort::Given => row(word, false, female).map(|(r, c)| r.be[c].clone()).or_else(|| patronymic(word)),
        Sort::Place => row(word, true, None).map(|(r, c)| r.be[c].clone()),
        Sort::Surname => None,
    };
    like_case(word, &known.unwrap_or_else(|| by_rules(word, sort)))
}

/// A first name of the original in the case in which the stand-in is found: «Марыі» for «Ганна» is «Ганне».
pub(crate) fn in_case(original: &str, mock: &str, found: &str, female: Option<bool>) -> Option<String> {
    let (own, _) = row(original, false, female)?;
    let (other, _) = row(mock, false, female)?;
    let case = (0..6).find(|c| sound(&other.be[*c]) == sound(found))?;
    Some(like_case(found, &own.be[case])).filter(|t| !t.is_empty())
}

fn by_rules(word: &str, sort: Sort) -> String {
    let w = word.to_lowercase();
    let (class, _, ending) = split(&w, false);
    let adjective = class == Class::Adjective && w.ends_with(&ending);
    let stem = w.strip_suffix(ending.as_str()).unwrap_or(&w);
    let new = match (class, ending.as_str()) {
        (Class::Adjective, "ий") if adjective => Some("и"),
        (Class::Adjective, "ого") if adjective => Some("ага"),
        (Class::Adjective, "ому") if adjective => Some("аму"),
        (Class::Adjective, "ом") if adjective => Some("им"),
        // «Рудаковой» is a woman; «Городской» in an address may be the nominative of a man.
        (Class::Adjective | Class::Ov | Class::In, "ой") if sort != Sort::Place => Some("ай"),
        _ => None,
    };
    let mut text = new.map_or_else(|| w.clone(), |new| format!("{stem}{new}"));
    if let Some(s) = text.strip_suffix("ый") {
        text = format!("{s}ы");
    } else if let (Some(s), true) = (text.strip_suffix("енко"), sort != Sort::Place) {
        text = format!("{s}енка");
    }
    letters(&text)
}

fn letters(word: &str) -> String {
    // «Дмитрук» → «Дзмітрук», as «Дмитрий» → «Дзмітрый».
    if let Some(rest) = word.strip_prefix("дми") {
        return format!("дзмі{}", letters(rest));
    }
    let c: Vec<char> = word.chars().collect();
    let vowel = |c: Option<&char>| c.is_some_and(|c| "аеёиоуыэюя".contains(*c));
    let soft = |c: Option<&char>| c.is_some_and(|c| "еёиюяь".contains(*c));
    let mut out = String::new();
    for (i, &x) in c.iter().enumerate() {
        let before = i.checked_sub(1).map(|b| &c[b]);
        let next = c.get(i + 1);
        let hard = before.is_some_and(|b| "жшчщцр".contains(*b));
        // «Матвеев» → «Мацвееў»: softness goes through «в».
        let softened = soft(next) || next == Some(&'в') && soft(c.get(i + 2)) && c.get(i + 2) != Some(&'ь');
        match x {
            'и' if hard => out.push('ы'),
            'и' => out.push('і'),
            'е' if hard => out.push('э'),
            'ё' if hard => out.push('о'),
            'щ' => out.push_str("шч"),
            'ъ' => out.push('\''),
            'д' if softened => out.push_str("дз"),
            'т' if softened => out.push('ц'),
            'в' if vowel(before) && !vowel(next) && next != Some(&'ь') => out.push('ў'),
            _ => out.push(x),
        }
    }
    out
}

/// What is left of a word when vowels without stress and soft consonants are written in any way.
pub(crate) fn sound(word: &str) -> String {
    let w = word.to_lowercase().replace("дз", "д");
    w.chars()
        .filter(|c| !matches!(c, 'ь' | '\'' | '’'))
        .map(|c| match c {
            'о' | 'э' | 'е' | 'я' | 'ё' => 'а',
            'и' | 'і' => 'ы',
            'ў' => 'в',
            'ц' => 'т',
            c => c,
        })
        .collect()
}

/// Whether this may be the stand-in as a Belarusian translator writes it, in any case: «Титова» → «Цітовай».
pub(crate) fn written(mock: &str, found: &str, given: bool) -> bool {
    let found = sound(found);
    let sorts = [if given { Sort::Given } else { Sort::Surname }, Sort::Place];
    sorts.into_iter().any(|sort| {
        let ending = split(mock, given).2.chars().count();
        let whole = sound(&word(mock, sort, None));
        let size = whole.chars().count().saturating_sub(ending);
        let stem: String = whole.chars().take(size).collect();
        size >= 3 && found.strip_prefix(&stem).is_some_and(|tail| tail.chars().count() <= 3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_have_their_belarusian_spelling_in_every_case() {
        let check = |sort: Sort, list: &[(&str, &str)]| {
            for (ru, be) in list {
                assert_eq!(word(ru, sort, None), *be, "{ru}");
            }
        };
        check(
            Sort::Given,
            &[
                ("Виктории", "Вікторыі"),
                ("Олеговне", "Алегаўне"),
                ("Николай", "Мікалай"),
                ("Николаем", "Мікалаем"),
                ("Сергеевича", "Сяргеевіча"),
                ("Ольге", "Вользе"),
                ("Петром", "Пятром"),
                ("Петрович", "Пятровіч"),
                ("Владиславу", "Уладзіславу"),
                ("Юрьевной", "Юр'еўнай"),
                ("НАТАЛЬЕ", "НАТАЛЛІ"),
            ],
        );
        check(
            Sort::Surname,
            &[
                ("Рудаковой", "Рудаковай"),
                ("Притыцкого", "Прытыцкага"),
                ("Жилинская", "Жылінская"),
                ("Фрунзенским", "Фрунзенскім"),
                ("Савка", "Саўка"),
                ("Дмитрик", "Дзмітрык"),
                ("Матвеев", "Мацвееў"),
                ("Грачёв", "Грачоў"),
                ("Левченко", "Леўчэнка"),
                ("Щучкин", "Шчучкін"),
                ("Белый", "Белы"),
            ],
        );
        check(
            Sort::Place,
            &[
                ("Борисова", "Барысава"),
                ("Минске", "Мінску"),
                ("Орши", "Оршы"),
                ("Волковыск", "Ваўкавыск"),
                ("Притыцкого", "Прытыцкага"),
                ("Городской", "Городской"),
            ],
        );
        assert_eq!(word("Александра", Sort::Given, Some(false)), "Аляксандра");
        assert_eq!(in_case("Виктория", "Анна", "Ганнай", None).as_deref(), Some("Вікторыяй"));
    }
}
