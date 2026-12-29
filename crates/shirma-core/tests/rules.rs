#![allow(clippy::single_range_in_vec_init)]
use shirma_core::rules::{Kind, column_numbers, find, written_dates};

fn hits(text: &str) -> Vec<(Kind, &str)> {
    find(text).into_iter().map(|f| (f.kind, &text[f.range])).collect()
}

/// The text after hiding: makes it easy to see what is left.
fn left(text: &str) -> String {
    let mut out = text.to_string();
    for f in find(text).into_iter().rev() {
        out.replace_range(f.range, "#");
    }
    out
}

/// Markup like [[TYPE|text]] → the text and the positions.
type Gold = Vec<(String, std::ops::Range<usize>)>;

const CORPUS: &str = include_str!("../../../tests/fixtures/synthetic/corpus.json");
const DOCUMENTS: &str = include_str!("../../../tests/fixtures/synthetic/documents.json");

fn marked(raw: &str) -> Vec<(String, Gold)> {
    let docs: std::collections::BTreeMap<String, String> = serde_json::from_str(raw).unwrap();
    docs.into_values()
        .flat_map(|d| d.lines().map(str::to_string).collect::<Vec<_>>())
        .map(|line| {
            let (mut text, mut gold, mut rest) = (String::new(), vec![], line.as_str());
            while let Some(i) = rest.find("[[") {
                text.push_str(&rest[..i]);
                let end = rest.find("]]").unwrap();
                let (kind, value) = rest[i + 2..end].split_once('|').unwrap();
                gold.push((kind.to_string(), text.len()..text.len() + value.len()));
                text.push_str(value);
                rest = &rest[end + 2..];
            }
            text.push_str(rest);
            (text, gold)
        })
        .collect()
}

#[test]
fn every_exact_number_in_the_corpus_is_covered_completely() {
    let mut missed = vec![];
    for (text, gold) in marked(CORPUS).into_iter().chain(marked(DOCUMENTS)) {
        let found = find(&text);
        for (kind, r) in gold {
            if !["ACCOUNT", "DOCNUM", "PHONE", "EMAIL", "NUMBER"].contains(&kind.as_str()) {
                continue;
            }
            let hidden = |i: usize| found.iter().any(|f| f.range.contains(&i));
            if !text[r.clone()].char_indices().all(|(i, c)| !c.is_alphanumeric() || hidden(r.start + i)) {
                missed.push(text[r].to_string());
            }
        }
    }
    assert!(missed.is_empty(), "{missed:?}");
}

#[test]
fn no_digit_survives_except_structure() {
    for (text, _) in marked(CORPUS) {
        let rest = left(&text);
        let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
        assert!(digits.len() <= 1, "{rest}");
    }
}

#[test]
fn laws_stay_but_contracts_and_court_papers_do_not() {
    for keep in [
        "to Enactment of the Ministry of Taxes and Duties of the Republic of Belarus No. 14 dated 26.04.2013",
        "согласно Постановлению Министерства по налогам и сборам от 26.04.2013 № 14",
        "Закон Республики Беларусь от 05.07.2004 № 300-З",
        "Закон України від 02.07.2015 № 580-VIII",
        "ai sensi della legge 27 luglio 1978, n. 392",
        "il D.Lgs. 196/2003 e",
        "under the Data Protection Act 2018",
        "Regulation (EU) 2016/679",
        "в силу ст. 14 и п. 3.2 договора",
    ] {
        assert_eq!(left(keep), keep);
    }
    for hide in [
        "Договор № 45/7 от 12.03.2024",
        "Постановление судебного пристава № 881 от 12.03.2024",
        "Приказ № 17-к от 01.02.2023",
        "Sentenza n. 1204/2022",
        "Указанная сумма на счёт № 40817 от 12.03.2024",
        "Законный представитель Иванов, паспорт № 2847561",
        "Закон соблюдён, договор с Петровым № 45 от 12.03.2024",
        "Resolution of the Ministry of Justice on passport No. 45 dated 12.03.2024",
        "Приказ Министерства юстиции по доверенности № 45 от 12.03.2024",
        "Order of the Ministry of Finance and Smith Farm lease agreement No. 45 dated 12.03.2024",
        "Resolution of the Ministry of Justice under contract No. 45 dated 12.03.2024",
        "Приказ Министерства, Иванов, договор № 45 от 12.03.2024",
        "Приказ директора ООО № 17 от 01.02.2023",
    ] {
        assert!(!left(hide).contains(|c: char| c.is_ascii_digit()), "{}", left(hide));
    }
}

#[test]
fn same_date_outside_the_law_is_hidden() {
    let t = "Закон Республики Беларусь от 05.07.2004 № 300-З. Родился 05.07.2004.";
    assert_eq!(left(t), "Закон Республики Беларусь от 05.07.2004 № 300-З. Родился #.");
}

#[test]
fn clause_numbers_stay_and_lonely_numbers_go() {
    assert_eq!(left("3.1. Срок аренды 11 месяцев"), "3.1. Срок аренды # месяцев");
    assert_eq!(left("Art. 2. Il canone"), "Art. 2. Il canone");
    assert_eq!(left("10304"), "#");
    assert_eq!(left("7"), "#");
}

#[test]
fn ukrainian_phones_are_one_piece() {
    assert_eq!(hits("тел. 067 000 88 03, є"), [(Kind::Phone, "067 000 88 03")]);
    assert_eq!(hits("тел. (0352) 00-04-17"), [(Kind::Phone, "(0352) 00-04-17")]);
    for whole in ["+38 (067) 000-17-42", "+38 067 000 17 42", "+380 50 000 64 29", "38 (067) 000-17-42"] {
        assert_eq!(hits(&format!("тел. {whole}, є")), [(Kind::Phone, whole)]);
    }
    assert_eq!(hits("від 05-04-17"), [(Kind::Date, "05-04-17")]);
}

#[test]
fn dates_and_amounts_are_whole() {
    assert_eq!(hits("от 14 марта 2024 года."), [(Kind::Date, "14 марта 2024 года")]);
    assert_eq!(hits("on March 3rd, 2021"), [(Kind::Date, "March 3rd, 2021")]);
    assert_eq!(hits("il 9 giugno 1974"), [(Kind::Date, "9 giugno 1974")]);
    assert_eq!(hits("22 лістапада 1990 года"), [(Kind::Date, "22 лістапада 1990 года")]);
    assert_eq!(hits("5 жовтня 2020 року"), [(Kind::Date, "5 жовтня 2020 року")]);
    assert_eq!(hits("187 500 рублей"), [(Kind::Amount, "187 500")]);
    assert_eq!(hits("€ 1.280,00"), [(Kind::Amount, "1.280,00")]);
}

#[test]
fn row_of_column_numbers_is_recognised() {
    let c = [(true, "итог"), (true, "1"), (true, "2"), (true, "3"), (true, "0"), (false, "1")];
    assert_eq!(column_numbers(&c), [1, 2, 3]);
    assert!(column_numbers(&[(true, "1"), (true, "2")]).is_empty());
}

#[test]
fn streets_and_written_numbers_do_not_depend_on_the_model() {
    use shirma_core::rules::{addresses, numerals};
    for t in [
        "ул. Барыкина, д. 148, кв. 27",
        "вул. Сурганава, д. 61, кв. 12",
        "вул. Соборності, буд. 33, кв. 8",
        "via dei Tigli 18",
        "viale Europa 77",
        "29 Quayside Lane",
        "Flat 6, 112 Corn Mill Road",
    ] {
        assert_eq!(addresses(t), [0..t.len()].to_vec(), "{t}");
    }
    for t in [
        "сто двадцать восемь",
        "двести сорок тысяч пятьсот",
        "twelve thousand five hundred",
        "дві тисячі двадцять п'ятого",
        "дзве тысячы сто",
        "quattordicimilatrecentocinquanta",
    ] {
        assert_eq!(numerals(t), [0..t.len()].to_vec(), "{t}");
    }
    for t in [
        "двадцать шестого апреля две тысячи двадцать четвёртого",
        "третьего мая",
        "дваццатага красавіка",
        "першого вересня дві тисячі двадцятого",
        "twenty-sixth day of April two thousand and twenty-four",
        "third of May",
        "May the third, two thousand and twenty",
        "ventisei aprile duemilaventiquattro",
    ] {
        assert_eq!(shirma_core::rules::written_dates(t), [0..t.len()].to_vec(), "{t}");
    }
    assert_eq!(numerals("сто рублей"), [0..6].to_vec());
    assert_eq!(numerals("mille euro"), [0..5].to_vec());
    assert_eq!(numerals("cento euro"), [0..5].to_vec());
    for t in [
        "Стороны договорились",
        "один экземпляр",
        "улица закрыта",
        "in one copy",
        "семья и стаж работы",
        "documento",
        "accento",
    ] {
        assert!(numerals(t).is_empty() && addresses(t).is_empty(), "{t}: {:?}", numerals(t));
    }
}

#[test]
fn phone_or_account_inside_a_law_reference_is_still_hidden() {
    let t = "Постановление Министерства финансов BY86AKBB30120000751930000000 № 14";
    assert!(!left(t).contains("BY86"), "{}", left(t));
}

#[test]
fn a_number_glued_to_a_law_is_still_hidden() {
    let t = "Закон № 14,40817 и далее";
    let hidden: String = find(t).iter().map(|f| &t[f.range.clone()]).collect();
    assert!(hidden.contains("40817"), "{hidden}");
}

#[test]
fn whole_written_date_is_found_in_every_language() {
    for t in [
        "п'ятого лютого дві тисячі двадцять п'ятого року",
        "двадцать шестого апреля две тысячи двадцать четвёртого года",
        "дванаццатага сакавіка дзве тысячы дваццаць трэцяга года",
    ] {
        let long = format!("Місто Полтава, {t}.");
        let found: Vec<&str> = written_dates(&long).into_iter().map(|r| &long[r]).collect();
        let year = t.rsplit_once(' ').unwrap().0;
        assert!(found.iter().any(|f| f.starts_with(year)), "{t}: {found:?}");
    }
}

#[test]
fn the_word_year_belongs_to_a_written_date() {
    for t in [
        "п'ятого лютого дві тисячі двадцять п'ятого року",
        "п’ятого лютого дві тисячі двадцять п’ятого року",
        "двадцать шестого апреля две тысячи двадцать четвёртого года",
        "дванаццатага сакавіка дзве тысячы дваццаць трэцяга года",
        "дваццаць сёмага ліпеня дзве тысячы дзевятнаццатага года",
        "седьмого мая две тысячи семнадцатого года",
        "двадцять сьомого травня дві тисячі шостого року",
    ] {
        assert_eq!(written_dates(&format!("Полтава, {t}.")).len(), 1, "{t}");
        assert_eq!(written_dates(t), [0..t.len()].to_vec(), "{t}");
    }
}

#[test]
fn nine_digits_of_a_passport_are_not_a_phone() {
    assert_eq!(hits("holder of passport No. 831904825, residing"), [(Kind::DocNumber, "831904825")]);
    assert_eq!(hits("паспорт № 008417263 выдан"), [(Kind::DocNumber, "008417263")]);
    assert_eq!(hits("номер 831904825"), [(Kind::Number, "831904825")]);
    for phone in ["8 (017) 392-48-16", "8 029 614-73-05", "80296147305", "8 (02233) 5-12-34", "8 (0212) 36-12-34"] {
        assert_eq!(hits(&format!("тел. {phone}")), [(Kind::Phone, phone)]);
    }
}

#[test]
fn a_title_points_at_a_person() {
    use shirma_core::rules::titled;
    let names = |t: &'static str| titled(t).into_iter().map(|(all, name)| (&t[all], &t[name])).collect::<Vec<_>>();
    assert_eq!(names("and Mr Tobias Fennimore (the"), [("Mr Tobias Fennimore", "Tobias Fennimore")]);
    assert_eq!(names("Tra il sig. Lorenzo Battistella, nato"), [("Lorenzo Battistella", "Lorenzo Battistella")]);
    assert_eq!(names("la signora Giulia Marchetto e"), [("Giulia Marchetto", "Giulia Marchetto")]);
    assert_eq!(names("dott.ssa Anna Dal Pozzo"), [("Anna Dal Pozzo", "Anna Dal Pozzo")]);
    for t in ["la signora ha firmato", "Mr and Mrs", "insignora Rossa", "MRS IT"] {
        assert!(titled(t).is_empty(), "{t}");
    }
}

/// The new documents refer to laws and articles; what is left there must be exactly these references.
#[test]
fn only_laws_articles_and_clause_numbers_keep_digits_in_the_documents() {
    let mut kept: Vec<String> = vec![];
    for (text, _) in marked(DOCUMENTS) {
        let rest = left(&text);
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit()).to_string();
        kept.extend(rest.split_whitespace().filter(|w| w.chars().any(|c| c.is_ascii_digit())).map(str::to_string));
    }
    kept.sort();
    let want = [
        "09.07.1999",
        "1",
        "10",
        "1402-VIII",
        "14/11/2002",
        "17",
        "17",
        "1971.",
        "2",
        "2000.",
        "2003,",
        "02.06.2016",
        "24",
        "278-З,",
        "3",
        "313",
        "36,",
        "4",
        "5",
        "6.",
        "625",
        "92",
    ];
    let mut want = want.map(str::to_string);
    want.sort();
    assert_eq!(kept, want);
}

#[test]
fn letters_of_a_company_or_a_name_are_not_a_law() {
    for t in [
        "Zambetti S.r.l. n. 345 del 12/03/2024",
        "Zambetti S.r.l. 1234/2024",
        "Zambetti S. r. l. 1234/2024",
        "Rossi L. n. 345 del 12/03/2024",
    ] {
        assert!(!left(t).contains(|c: char| c.is_ascii_digit()), "{}", left(t));
    }
    for t in
        ["ai sensi della L. 241/1990", "l'art. 3 L. 7 agosto 1990, n. 241", "Vista la l. n. 241/1990", "(L. 241/1990)"]
    {
        assert_eq!(left(t), t);
    }
}

#[test]
fn a_list_of_articles_ends_before_an_amount() {
    assert_eq!(left("Согласно ст. 5, 1870 рублей"), "Согласно ст. 5, # рублей");
    assert_eq!(left("ст. 5, 7 и 1870 USD"), "ст. 5, 7 и # USD");
    assert_eq!(left("by section 5 and 30 days"), "by section 5 and # days");
    for t in [
        "ст. 36, 92 Кодекса",
        "ст. 1064, 1079 ГК РФ",
        "статей 15, 393.",
        "sections 5 and 7 of the Act",
        "artt. 1321 e 1322 c.c.",
    ] {
        assert_eq!(left(t), t);
    }
}

#[test]
fn a_raised_digit_belongs_to_its_number() {
    assert_eq!(left("Паспорт МР 284756¹, выдан давно"), "Паспорт #, выдан давно");
    // A broken number may be found in pieces, but nothing of it stays visible.
    for t in ["родился 14.07.198⁵ в Минске", "дата ¹4.07.1985", "дата 1⁴.07.1985", "МР 28⁴7561", "тел. 63-19-8⁵"]
    {
        let rest = left(t);
        assert!(!rest.contains(|c: char| c.is_numeric()), "{t} → {rest}");
    }
    assert_eq!(left("белорусских рублей¹"), "белорусских рублей¹");
}

#[test]
fn laws_with_titles_codes_and_long_references_stay() {
    for t in [
        "Законам Рэспублікі Беларусь ад 24 кастрычніка 2016 г. № 439-З «Аб вядзенні»",
        "артыкуламі 91 і 92 Кодэкса Рэспублікі Беларусь аб шлюбе і сям'і ад 9 ліпеня 1999 г. № 278-З",
        "Грамадзянскім кодэксам Рэспублікі Беларусь ад 07.12.1998 № 218-З",
        "статьями 807–811 Гражданского кодекса Российской Федерации (часть вторая) от 26.01.1996 № 14-ФЗ",
        "с Федеральным законом от 27.07.2006 № 152-ФЗ",
        "Закону України «Про дорожній рух» від 30.06.1993 № 3353-XII",
        "the Civil Evidence Act 1995 (c. 38) of 8 November 1995",
        "del Regolamento (UE) 2016/679 del 27 aprile 2016",
    ] {
        assert_eq!(left(t), t);
    }
    for t in ["Закон «Ромашка» № 45 от 12.03.2024", "кодекс компании № 45 от 12.03.2024"]
    {
        assert!(!left(t).contains("45") && !left(t).contains("2024"), "{}", left(t));
    }
}

#[test]
fn letters_of_a_document_number_are_hidden_with_it() {
    for t in ["ЗГ-0835", "INV-88214", "IMQ/1", "TC-2025/0617", "СХТ 581934", "ВІ 6042 КЕ", "КП-7318/26-Л"] {
        assert_eq!(left(&format!("номер {t}, далее")), "номер #, далее", "{t}");
    }
    assert_eq!(left("свідоцтво серії І-ЖЛ № 582039, видане"), "свідоцтво серії #, видане");
}

#[test]
fn kopecks_in_words_are_an_amount() {
    let t = "шэсцьсот трыццаць сем рублёў трыццаць капеек";
    let got: Vec<&str> = shirma_core::rules::numerals(t).into_iter().map(|r| &t[r]).collect();
    assert_eq!(got.last(), Some(&"трыццаць"), "{got:?}");
}
