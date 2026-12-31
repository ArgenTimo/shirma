//! A hidden value written once more in other letters: capitals, spaced letters, other blanks, hyphens or quotes.

use shirma_core::detect::{self, FindError, Finder};
use shirma_core::docx::Package;
use shirma_core::hide;
use shirma_core::rules::{Finding, Kind};
use std::collections::BTreeSet;

/// A model that knows one value and only in this form.
struct Knows(Kind, &'static str);
impl Finder for Knows {
    fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
        Ok(if page.contains(self.1) { vec![(self.0, self.1.to_string())] } else { vec![] })
    }
}

/// The value, how it is written elsewhere.
const SURE: &[(Kind, &str, &[&str])] = &[
    (
        Kind::Address,
        "Suite 5, 12 High Street",
        &[
            "SUITE 5, 12 HIGH STREET",
            "12 HIGH STREET",
            "HIGH STREET",
            "Suite 5,\u{a0}12 High\u{2011}Street",
            "S U I T E   5 ,   1 2   H I G H   S T R E E T",
        ],
    ),
    (Kind::Address, "ул. Лесная, д. 5", &["УЛ. ЛЕСНАЯ, Д. 5", "Ул.Лесная,\u{a0}д.5", "УЛ. ЛЕСНАЯ"]),
    (Kind::Address, "ул. Новая, д. 5", &["УЛ. НОВАЯ, Д. 5", "УЛ. НОВАЯ"]),
    (Kind::Address, "вул. Вялікая, 5", &["ВУЛ. ВЯЛІКАЯ, 5"]),
    (Kind::Address, "вул. Нова, буд. 5", &["ВУЛ. НОВА, БУД. 5"]),
    (Kind::Address, "Via Nuova 5", &["VIA NUOVA 5"]),
    (Kind::Address, "вул. Лясная, 5", &["ВУЛ. ЛЯСНАЯ, 5"]),
    (Kind::Address, "вул. Лісова, буд. 5", &["ВУЛ. ЛІСОВА, БУД. 5"]),
    (Kind::Address, "Via del Mulino 5", &["VIA DEL MULINO 5", "VIA DEL MULINO"]),
    (Kind::Address, "5 Mill Lane, Long Green", &["LONG GREEN"]),
    (
        Kind::Org,
        "ООО «Северный причал»",
        &["ООО СЕВЕРНЫЙ ПРИЧАЛ", "«СЕВЕРНЫЙ ПРИЧАЛ»", "ООО \"Северный\u{a0}причал\"", "СЕВЕРНЫЙ ПРИЧАЛ"],
    ),
    (Kind::Org, "Marine Supplies Ltd", &["MARINE SUPPLIES LTD", "MARINE SUPPLIES"]),
    (Kind::Person, "Grace May", &["GRACE MAY", "G R A C E   M A Y"]),
];

/// Ordinary words: the program is not sure, but it says so.
const ASKED: &[(Kind, &str, &[&str])] = &[
    (Kind::Address, "Минский район, д. Новая, д. 5", &["Д. НОВАЯ"]),
    (Kind::Org, "ООО «Ромашка»", &["ООО ромашка", "ООО РОМАШКА", "«РОМАШКА»"]),
    (Kind::Org, "ООО «Северный причал»", &["Зимой северный причал закрыт."]),
];

fn paper(value: &str, other: &str) -> Package {
    Package::plain(&[&format!("This is about {value} and nothing else."), "Something stands between them.", other])
}

#[test]
fn a_hidden_value_in_other_letters_is_hidden_too() {
    let mut open = Vec::new();
    for (list, sure) in [(SURE, true), (ASKED, false)] {
        for (kind, value, others) in list {
            for other in *others {
                let ps = paper(value, other).paragraphs().unwrap();
                let d = detect::detect(&ps, &mut Knows(*kind, value), |_, _| ());
                let hidden = d.findings[2].iter().filter(|f| f.kind.hidden_by_default()).map(|f| f.range.clone());
                let asked = d.doubts.iter().filter(|(i, _)| *i == 2).map(|(_, r)| r.clone());
                let seen: Vec<_> = if sure { hidden.collect() } else { hidden.chain(asked).collect() };
                let word = |i: usize, c: char| c.is_alphanumeric() && !seen.iter().any(|r| r.contains(&i));
                let left = ps[2].text.char_indices().filter(|(i, c)| word(*i, *c)).count();
                // The legal form may stay.
                if seen.is_empty() || sure && left > 3 {
                    open.push(format!("{other}: {seen:?}"));
                }
            }
        }
    }
    assert!(open.is_empty(), "{open:#?}");
}

#[test]
fn the_check_before_saving_knows_it_too() {
    let mut silent = Vec::new();
    for (kind, value, others) in SURE.iter().chain(ASKED) {
        for other in *others {
            let p = paper(value, other);
            let ps = p.paragraphs().unwrap();
            let at = ps[0].text.find(value).unwrap();
            let findings = vec![vec![Finding::new(at..at + value.len(), *kind)], vec![], vec![]];
            let asked = hide::exposed(&ps, &findings, &BTreeSet::new());
            let h = hide::hide(&p, &ps, &findings, 1).unwrap();
            if !asked.iter().any(|(i, _)| *i == 2) || !h.leaks.contains(&2) {
                silent.push(*other);
                continue;
            }
            // What the person leaves visible is not asked about again.
            let left = asked.iter().flat_map(|(i, r)| hide::forms(&ps[*i].text[r.clone()])).collect();
            assert_eq!(hide::exposed(&ps, &findings, &left), [], "{other}");
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

#[test]
fn parts_that_say_nothing_stay() {
    for (value, other) in [
        ("Suite 5, 12 High Street", "Suite 5 is a word of a plan."),
        ("ул. Лесная, д. 5, кв. 12", "Смотри д. 5 и кв. 12."),
        ("ул. Новая, д. 5", "Новая дорога закрыта."),
    ] {
        let ps = paper(value, other).paragraphs().unwrap();
        let at = ps[0].text.find(value).unwrap();
        let findings = vec![vec![Finding::new(at..at + value.len(), Kind::Address)], vec![], vec![]];
        assert_eq!(hide::exposed(&ps, &findings, &BTreeSet::new()), [], "{other}");
    }
}

/// What of the third paragraph is hidden or asked about.
fn seen(kind: Kind, value: &'static str, other: &str) -> Vec<String> {
    let ps = paper(value, other).paragraphs().unwrap();
    let d = detect::detect(&ps, &mut Knows(kind, value), |_, _| ());
    let hidden = d.findings[2].iter().filter(|f| f.kind.hidden_by_default()).map(|f| f.range.clone());
    let asked = d.doubts.iter().filter(|(i, _)| *i == 2).map(|(_, r)| r.clone());
    hidden.chain(asked).map(|r| ps[2].text[r].to_string()).collect()
}

#[test]
fn dates_and_pages_stay() {
    let mut wrong = Vec::new();
    for (kind, value, other) in [
        (Kind::Org, "ОАО «8 Марта»", "Договор действует до 8 марта 2027 года."),
        (Kind::Org, "ОАО «8 Марта»", "Праздник 8 Марта не рабочий день."),
        (Kind::Org, "ООО «1 Мая»", "Оплата до 1 мая."),
        (Kind::Address, "г. Москва, ул. Новая, д. 5, стр. 2", "Перечень дан на стр. 2 приложения."),
        (Kind::Address, "г. Москва, ул. Новая, д. 5, пом. 3", "Смотри пом. 3 плана."),
        (Kind::Address, "ул. Новая, д. 5, лит. А", "Согласно лит. А пункта 3."),
    ] {
        let seen = seen(kind, value, other);
        if !seen.is_empty() {
            wrong.push(format!("{value}: {seen:?} in {other}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // A firm or a street called by a date is still found where it is written as one.
    for (kind, value, other) in [
        (Kind::Org, "ОАО «8 Марта»", "ОАО 8 МАРТА"),
        (Kind::Org, "ОАО «8 Марта»", "Фабрика «8 МАРТА» закрыта."),
        (Kind::Address, "ул. 8 Марта, д. 5", "УЛ. 8 МАРТА"),
        (Kind::Address, "5 March Street", "5 MARCH STREET"),
    ] {
        assert!(!seen(kind, value, other).is_empty(), "{other}");
    }
}
