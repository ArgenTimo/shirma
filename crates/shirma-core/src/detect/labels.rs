//! Labels of forms and heads of tables: «УЛИЦА», "POSTCODE", «ДОЛЖНОСТЬ». A label is never a question, and it tells
//! what stands beside or under it.

use super::judge::{is_common, is_dictionary, is_frequent_surname};
use super::words;
use crate::docx::Paragraph;
use crate::mock;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Label {
    Town,
    Street,
    House,
    Postcode,
    /// A whole address, a region or a place in general.
    Place,
    /// A name, a phone, a paper: the rules know what to do with it.
    Personal,
    /// Whatever stands there gives nobody away: a trade, a mark, a level.
    Neutral,
    /// Free words: they may name anybody.
    Free,
}

const TOWN: &str = "город|горад|місто|населённый пункт|населенный пункт|населены пункт|населений пункт|нас. пункт|село|\
    деревня|вёска|town|city|town/city|city/town|town or city|village|comune|città|citta|citta'|località|localita";
const STREET: &str = "улица|вуліца|вулиця|проспект|переулок|улица, дом|вуліца, дом|вулиця, будинок|street|street address|\
    road|via|via/piazza|strada|piazza";
const HOUSE: &str = "дом|дом №|№ дома|номер дома|нумар дома|корпус|квартира|кв.|кв|дом, квартира|кватэра|будинок|буд.|\
    № будинку|house|house no.|house no|house number|flat|flat no.|apartment|apt|apt.|n.|n. civico|nr.|civico|\
    numero civico|interno";
const POSTCODE: &str = "индекс|почтовый индекс|паштовы індэкс|індэкс|індекс|поштовий індекс|postcode|post code|\
    postal code|zip|zip code|cap|c.a.p.|codice postale";
const PLACE: &str = "адрес|адрас|адреса|место рождения|месца нараджэння|місце народження|место жительства|\
    место регистрации|область|вобласць|район|раён|регион|рэгіён|address|home address|place of birth|county|region|\
    indirizzo|residenza|luogo di nascita|provincia|domicilio";
const PERSONAL: &str = "фамилия|имя|отчество|имя, отчество|фамилия, имя|фамилия, имя, отчество|ф.и.о.|фио|прозвішча|імя|\
    імя па бацьку|прізвище|ім'я|по батькові|піб|дата рождения|дата нараджэння|дата народження|телефон|тэлефон|\
    контактный телефон|мобильный телефон|паспорт|пашпарт|серия|номер|серия и номер|личный номер|подпись|подпіс|підпис|\
    электронная почта|пошта|surname|name|first name|first names|last name|full name|forename|forenames|date of birth|\
    telephone|phone|telephone number|phone number|mobile|email|e-mail|signature|passport|passport number|cognome|nome|\
    data di nascita|telefono|cellulare|codice fiscale|firma|documento";
const NEUTRAL: &str = "пол|гражданство|образование|специальность|профессия|должность|отдел|цех|участок|смена|\
    семейное положение|дата|вид|тип|дней|дни|количество|кол-во|отметка|результат|оценка|статус|состояние|дисциплина|\
    день|время|кабинет|класс|группа|уровень|год|месяц|срок|цена|сумма|итого|единица|ед. изм.|национальность|стаж|\
    разряд|язык|курс|пасада|прафесія|аддзел|адукацыя|спецыяльнасць|грамадзянства|колькасць|адзнака|дзень|клас|група|\
    узровень|тэрмін|кошт|сума|стать|громадянство|освіта|спеціальність|професія|посада|відділ|гурток|дисципліна|\
    кімната|аудиторія|кількість|відмітка|оцінка|рівень|рік|місяць|термін|ціна|стан|час|sex|gender|nationality|\
    marital status|occupation|profession|position|job title|department|availability|education|check|result|year|\
    month|date|day|time|type|status|level|grade|mark|quantity|amount|price|total|room|class|unit|crates|language|\
    sesso|cittadinanza|nazionalità|stato civile|titolo di studio|professione|qualifica|mansione|reparto|corso|\
    giorno|livello|tipo|stato|esito|data|anno|mese|ora|aula|voto|quantità|importo|prezzo|totale|lingua|classe";
const FREE: &str = "подразделение|причина|примечание|примечания|наименование|название|предмет|документ|прычына|\
    заўвага|назва|прадмет|примітка|примітки|reason|reason for leaving|task|subject|item|items|description|notes|\
    remarks|title|motivo|materia|descrizione|note";
/// Labels that are people too: "MARK PRICE".
const NAMES: &str = "mark|price|day|street|road|house|town|class|grade|room|card|page";
/// Words of titles and headings in capitals that no list of ordinary words has in this form.
const TITLES: &str = "карточка|карточки|карта|анкета|анкеты|заявление|заявления|расписание|сведения|опись|ведомость|журнал|\
    справка|бланк|форма|печать|документов|работника|работников|сотрудника|учащегося|ученика|ученица|пациента|клиента|\
    пункт|населённый|населенный|населены|населений|\
    картка|анкета|заява|заяву|розклад|занять|батьків|відомості|відомість|довідка|учня|працівника|\
    заява|расклад|заняткаў|звесткі|даведка|работніка|бацькоў|\
    form|application|request|storage|registration|enrolment|enrollment|record|card|sheet|list|office|use|only|signature|\
    schedule|timetable|references|employment|previous|work|\
    modulo|domanda|scheda|richiesta|iscrizione|elenco|registro|documenti|corsi|scelti|firma|orario";

/// Usual answers of forms that the lists of ordinary words do not have.
const ANSWERS: &str = "швейный|раскройный|раскроя|сборочный|складской|смены|швея|ученица|уборщица|\
    использован|использована|оплачен|оплачена|оплачено|согласован|согласована|согласовано|\
    утверждён|утвержден|утверждена|утверждено|принят|принята|уволен|уволена|сдан|сдана|выдан|выдана|продлён|продлен";

/// The same letters whatever the case, the spaces and the apostrophe.
fn even(text: &str) -> String {
    let text = text.trim().trim_end_matches(':').to_lowercase().replace(['’', 'ʼ', '`'], "'");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn label(text: &str) -> Option<Label> {
    if text.chars().count() > 40 {
        return None;
    }
    let text = even(text);
    let lists = [
        (TOWN, Label::Town),
        (STREET, Label::Street),
        (HOUSE, Label::House),
        (POSTCODE, Label::Postcode),
        (PLACE, Label::Place),
        (PERSONAL, Label::Personal),
        (NEUTRAL, Label::Neutral),
        (FREE, Label::Free),
    ];
    lists.into_iter().find(|(list, _)| list.split('|').any(|w| w.trim() == text)).map(|(_, l)| l)
}

/// A word of a label, a head or a title of a form: not worth a question in a line of capitals.
pub(super) fn is_label_word(word: &str) -> bool {
    let word = even(word);
    if NAMES.split('|').any(|w| w == word) {
        return false;
    }
    TITLES.split('|').any(|w| w.trim() == word) || label(&word).is_some()
}

fn list(text: &'static str) -> BTreeSet<&'static str> {
    text.split_whitespace().collect()
}

/// An ordinary English or Italian word of forms, checked by hand: the few surnames in it are usual answers too.
fn is_answer(word: &str) -> bool {
    static WORDS: LazyLock<BTreeSet<&str>> = LazyLock::new(|| list(include_str!("../answers.txt")));
    WORDS.contains(even(word).as_str())
}

/// An ordinary word and a surname of a thousand people or more: "Price", "Powers".
pub(super) fn is_surname(word: &str) -> bool {
    static WORDS: LazyLock<BTreeSet<&str>> = LazyLock::new(|| list(include_str!("../surnames.txt")));
    WORDS.contains(even(word).as_str()) || is_frequent_surname(word)
}

/// A word of the English dictionary that is nobody's surname. It is silent only where nothing speaks for a person.
pub(super) fn is_english(word: &str) -> bool {
    static WORDS: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("../english.txt").split_whitespace().collect());
    WORDS.binary_search(&word.to_lowercase().as_str()).is_ok()
}

/// Known as an ordinary word by a list made for forms or papers, and not as a first name.
pub(super) fn is_known(word: &str) -> bool {
    let listed = ANSWERS.split('|').any(|a| a.trim() == even(word)) || is_answer(word);
    (listed || !is_surname(word) && (is_label_word(word) || is_common(word) || is_dictionary(word)))
        && mock::known_name(word).is_none()
}

/// A label or a head that asks for a person: whatever stands there is a name.
pub(super) fn asks_name(text: &str) -> bool {
    const LIST: &str = "surname|name|names|first name|first names|last name|middle name|full name|maiden name|forename|\
        forenames|name and surname|holder|account holder|cardholder|signature|signed|signed by|witness|witnesses|\
        contact name|contact person|next of kin|mother|father|spouse|cognome|nome|nome e cognome|cognome e nome|\
        intestatario|intestataria|titolare|firma|firmato|testimone|padre|madre|coniuge|фамилия|имя|отчество|ф.и.о.|\
        фио|подпись|прозвішча|імя|подпіс|прізвище|ім'я|піб|підпис";
    let text = even(text);
    LIST.split('|').any(|w| w.trim() == text)
}

/// Only a surname can stand there.
pub(super) fn asks_surname(text: &str) -> bool {
    const LIST: &str = "surname|last name|maiden name|cognome|фамилия|прозвішча|прізвище";
    let text = even(text);
    LIST.split('|').any(|w| w == text)
}

/// Every word is known as an ordinary one and none is a first name. Whatever no list knows may be somebody.
pub(super) fn is_plain(text: &str) -> bool {
    words(text).into_iter().map(|w| &text[w]).filter(|w| w.chars().count() > 2).all(is_known)
}

/// «37», «12-А»: a part of an address in a cell of its own.
fn is_house(text: &str) -> bool {
    let text = text.trim();
    text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().count() <= 5
}

/// What the labels of all tables say about their cells.
#[derive(Default)]
pub(super) struct Labels {
    /// Cells that are labels or heads themselves.
    own: BTreeSet<usize>,
    /// The label a cell answers.
    of: BTreeMap<usize, (Label, usize)>,
}

impl Labels {
    pub fn new(ps: &[Paragraph]) -> Self {
        type Rows = BTreeMap<usize, BTreeMap<usize, Vec<usize>>>;
        let mut tables: BTreeMap<(&str, usize), Rows> = BTreeMap::new();
        for (i, p) in ps.iter().enumerate().filter(|(_, p)| !p.text.trim().is_empty()) {
            if let Some(c) = p.cell {
                let row = tables.entry((&p.part, c.table)).or_default().entry(c.row).or_default();
                row.entry(c.column).or_default().push(i);
            }
        }
        let mut out = Self::default();
        // A neutral label says nothing about a word that no list knows: a name may stand there.
        let answer = |i: usize, (l, at): (Label, usize)| {
            let l = if l == Label::Neutral && !is_plain(&ps[i].text) { Label::Free } else { l };
            (i, (l, at))
        };
        for rows in tables.into_values() {
            let known = |cell: &Vec<usize>| cell.first().and_then(|i| label(&ps[*i].text)).filter(|_| cell.len() == 1);
            let first = |row: &BTreeMap<usize, Vec<usize>>| row.values().next().and_then(known);
            let beside = rows.values().filter(|r| r.len() > 1 && first(r).is_some()).count();
            let head = rows.values().next().map_or(0, |r| r.values().filter(|c| known(c).is_some()).count());
            let answered = |r: &BTreeMap<usize, Vec<usize>>| r.values().any(|c| known(c).is_none());
            // «Город | Пинск», «Улица | Лесная»: a label in the first cell of the rows. One row alone may be a head.
            if beside >= 2 || beside == 1 && rows.len() == 1 && rows.values().all(answered) {
                for row in rows.values() {
                    // The label and how many cells have answered it.
                    let mut last: Option<((Label, usize), usize)> = None;
                    for cell in row.values() {
                        let new = known(cell).filter(|_| last.is_none_or(|(_, answers)| answers > 0));
                        match (new, &mut last) {
                            (Some(l), _) => {
                                last = Some(((l, cell[0]), 0));
                                out.own.insert(cell[0]);
                            }
                            // «Документ | Паспорт»: the second one is an answer.
                            (None, Some((l, answers))) => {
                                // One cell answers a label. Only «УЛИЦА, ДОМ | ЛЕСНАЯ | 37» says itself that it has two.
                                let more = *answers == 1
                                    && matches!(l.0, Label::Street | Label::House)
                                    && ps[l.1].text.contains(',')
                                    && cell.iter().all(|i| is_house(&ps[*i].text));
                                if *answers == 0 {
                                    out.of.extend(cell.iter().map(|i| answer(*i, *l)));
                                } else if more {
                                    out.of.extend(cell.iter().map(|i| (*i, (Label::House, l.1))));
                                }
                                *answers += 1;
                            }
                            (None, None) => {}
                        }
                    }
                }
            } else if head >= 1 && rows.len() > 1 {
                let mut heads: BTreeMap<usize, (Label, usize)> = BTreeMap::new();
                for (n, row) in rows.values().enumerate() {
                    // Most of the row is known: the rest of it is heads too, unless it may be a name.
                    if n == 0 {
                        let all = 2 * head > row.len();
                        out.own.extend(
                            row.values()
                                .filter(|c| known(c).is_some() || all && c.iter().all(|i| is_plain(&ps[*i].text)))
                                .flatten(),
                        );
                    }
                    for (column, cell) in row {
                        match known(cell).filter(|_| n == 0) {
                            Some(l) => drop(heads.insert(*column, (l, cell[0]))),
                            None if n > 0 => {
                                out.of.extend(
                                    heads.get(column).into_iter().flat_map(|h| cell.iter().map(|i| answer(*i, *h))),
                                );
                            }
                            None => {}
                        }
                    }
                }
            }
        }
        out
    }

    pub fn is_label(&self, i: usize) -> bool {
        self.own.contains(&i)
    }

    /// The paragraph of that label.
    pub fn source(&self, i: usize) -> Option<usize> {
        self.of.get(&i).map(|(_, at)| *at)
    }

    pub fn of(&self, i: usize) -> Option<Label> {
        self.of.get(&i).map(|(l, _)| *l)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FindError, Finder, detect};
    use super::*;
    use crate::docx::Cell;
    use crate::rules::Kind;

    struct Silent;
    impl Finder for Silent {
        fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
            Ok(vec![])
        }
    }

    fn table(rows: &[&str]) -> Vec<Paragraph> {
        let cell = |row: usize, column: usize, text: &str| Paragraph {
            part: "d".into(),
            text: text.trim().into(),
            in_table: true,
            page_break_before: false,
            segments: vec![],
            pictures: vec![],
            comb: false,
            cell: Some(Cell { table: 1, row: row + 1, column: column + 1 }),
        };
        let row = |(n, row): (usize, &&str)| row.split('|').enumerate().map(|(k, t)| cell(n, k, t)).collect::<Vec<_>>();
        rows.iter().enumerate().flat_map(row).collect()
    }

    /// Whether every word is hidden or asked about, without a model.
    fn silent<'a>(rows: &[&str], names: &[&'a str]) -> Vec<&'a str> {
        let ps = table(rows);
        let d = detect(&ps, &mut Silent, |_, _| {});
        let seen = |name: &str| {
            ps.iter().enumerate().any(|(i, p)| {
                let Some(at) = p.text.find(name) else { return false };
                let shut = d.findings[i].iter().any(|f| f.kind.hidden_by_default() && f.range.contains(&at));
                shut || d.doubts.iter().any(|(k, r)| *k == i && r.contains(&at))
            })
        };
        names.iter().filter(|n| !seen(n)).copied().collect()
    }

    fn asked(rows: &[&str]) -> Vec<String> {
        let ps = table(rows);
        let d = detect(&ps, &mut Silent, |_, _| {});
        d.doubts.iter().map(|(i, r)| ps[*i].text[r.clone()].to_string()).collect()
    }

    #[test]
    fn a_latin_name_alone_is_a_question() {
        for name in ["CLARA", "ROSSETTI", "Clara", "Rossetti", "Baker", "D'AMICO", "MAEVE", "CONTI"] {
            let row = format!("{name} | 12");
            assert_eq!(silent(&["ITEM | QUANTITY", &row], &[name]), [""; 0], "{name}");
            assert_eq!(silent(&["REPARTO | CUCINA", &format!("ESITO | {name}")], &[name]), [""; 0], "{name}");
            // Without a table: the label stands in the line before.
            for label in ["DEPARTMENT", "Reparto", "Seen by:"] {
                let ps = [label, name].map(|t| Paragraph { in_table: false, cell: None, ..table(&[t]).remove(0) });
                let d = detect(&ps, &mut Silent, |_, _| {});
                let shut = d.findings[1].iter().any(|f| f.kind.hidden_by_default());
                assert!(shut || d.doubts.iter().any(|(i, _)| *i == 1), "{label} {name}");
            }
        }
    }

    #[test]
    fn ordinary_words_alone_in_a_cell_are_not_questions() {
        for rows in [
            &["ITEM | QUANTITY | STATUS", "PAPER | 12 | DELIVERED", "Chairs | 4 | Damaged"][..],
            &["CORSO | GIORNO | LIVELLO", "CERAMICA | LUNEDI | BASE", "Cucito | Martedì | Avanzato"],
            &["NATIONALITY | BRITISH", "MARITAL STATUS | SINGLE", "HEALTH | PASSED"],
            &["SESSO | FEMMINA", "CITTADINANZA | ITALIANA", "RICEVUTA | MANCANTE"],
        ] {
            assert_eq!(asked(rows), [""; 0], "{rows:?}");
        }
        // The word stands in small letters elsewhere in the paper.
        assert_eq!(asked(&["ITEM | NOTE", "Trombax | every trombax is new"]), [""; 0]);
    }

    /// The dictionary keeps silent only where nothing speaks for a person.
    #[test]
    fn a_dictionary_word_beside_a_person_is_a_question() {
        // Nobody's surname, and no word of forms.
        assert_eq!(asked(&["UNIT | COUNT", "TOASTER | 12", "Sofa | 4"]), [""; 0]);
        for rows in [
            &["SURNAME | TOASTER", "STATUS | PAID"][..],
            &["Holder | Toaster", "Status | Paid"],
            &["SURNAME | PRICE", "STATUS | PAID"],
            &["COGNOME | TOASTER", "ESITO | PAGATO"],
            &["Signature | Status", "Toaster | Paid"],
            &["Item | Dr | Toaster", "Item | Paid | 12"],
        ] {
            let name = if rows[0].ends_with("PRICE") { "PRICE" } else { "TOASTER" };
            let shown = if rows.concat().contains("Toaster") { "Toaster" } else { name };
            assert_eq!(silent(rows, &[shown]), [""; 0], "{rows:?}");
        }
        // Frequent surnames are questions anywhere, though other lists know them as words.
        for name in ["BAKER", "PRICE", "Ward", "CHURCH", "Cook", "Powers", "MARK"] {
            assert_eq!(silent(&["No. 1 | No. 2", &format!("12 | {name}")], &[name]), [""; 0], "{name}");
        }
    }

    /// Prints which words of a file are questions when each stands alone in a cell.
    #[test]
    #[ignore = "a measurement: WORDS=<file>"]
    fn measure_words_in_cells() {
        let Ok(path) = std::env::var("WORDS") else { return };
        let list = std::fs::read_to_string(path).unwrap();
        for w in list.split_whitespace() {
            let hit = silent(&["No. 1 | No. 2", &format!("12 | {w}")], &[w]).is_empty();
            println!("{} {w}", if hit { "ASKED" } else { "SILENT" });
        }
    }

    #[test]
    fn a_label_answers_one_cell() {
        let rows = ["ОТДЕЛ | ЦЕХ | БАРАНКЕВИЧ", "ДОЛЖНОСТЬ | МАСТЕР | ЖУРАВСКАЯ", "СТАТУС | | ОПЛАЧЕН | СЕРГЕЙЧИК"];
        assert_eq!(silent(&rows, &["БАРАНКЕВИЧ", "ЖУРАВСКАЯ", "СЕРГЕЙЧИК"]), [""; 0]);
        let rows = ["POSITION | COOK | CLARA ROSSETTI", "STATUS | FULL TIME | MAEVE THORNBY"];
        assert_eq!(silent(&rows, &["CLARA", "ROSSETTI", "MAEVE", "THORNBY"]), [""; 0]);
        // One address over two cells is certain.
        assert_eq!(silent(&["УЛИЦА, ДОМ | ВАТУТИНА | 37", "ДОЛЖНОСТЬ | МАСТЕР"], &["ВАТУТИНА", "37"]), [""; 0]);
    }

    #[test]
    fn a_name_in_the_first_row_is_not_a_head() {
        for name in ["ИВАНОВ", "БАРАНКЕВИЧ", "ГУРИНОВИЧ ЕВА"] {
            let rows = [&format!("ДОЛЖНОСТЬ | ДАТА | {name}"), "МАСТЕР | 03.02.2020 | ОПЛАЧЕН"];
            assert_eq!(silent(&rows, &[name]), [""; 0]);
        }
        let heads = ["ОТМЕТКА | ОТДЕЛ | ПОДПИСЬ РАБОТНИКА", "ОПЛАЧЕН | ЦЕХ | 12"];
        assert_eq!(asked(&heads), [""; 0]);
    }

    #[test]
    fn a_neutral_label_does_not_silence_a_name() {
        let rows = ["ОТДЕЛ | БАРАНКЕВИЧ", "ДОЛЖНОСТЬ | МАСТЕР ЖУРАВСКАЯ", "СТАТУС | ОПЛАЧЕН"];
        assert_eq!(silent(&rows, &["БАРАНКЕВИЧ", "ЖУРАВСКАЯ"]), [""; 0]);
        let rows = ["ДАТА | ОТДЕЛ", "03.02.2020 | СЕРГЕЙЧИК", "04.02.2020 | ШВЕЙНЫЙ ЦЕХ"];
        assert_eq!(silent(&rows, &["СЕРГЕЙЧИК"]), [""; 0]);
        assert_eq!(asked(&rows[1..]).iter().filter(|w| *w == "ЦЕХ").count(), 0);
    }
}
