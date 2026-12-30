//! Labels of forms and heads of tables: «УЛИЦА», "POSTCODE", «ДОЛЖНОСТЬ». A label is never a question, and it tells
//! what stands beside or under it.

use crate::docx::Paragraph;
use std::collections::{BTreeMap, BTreeSet};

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
        for rows in tables.into_values() {
            let known = |cell: &Vec<usize>| cell.first().and_then(|i| label(&ps[*i].text)).filter(|_| cell.len() == 1);
            let first = |row: &BTreeMap<usize, Vec<usize>>| row.values().next().and_then(known);
            let beside = rows.values().filter(|r| r.len() > 1 && first(r).is_some()).count();
            let head = rows.values().next().map_or(0, |r| r.values().filter(|c| known(c).is_some()).count());
            let answered = |r: &BTreeMap<usize, Vec<usize>>| r.values().any(|c| known(c).is_none());
            // «Город | Пинск», «Улица | Лесная»: a label in the first cell of the rows. One row alone may be a head.
            if beside >= 2 || beside == 1 && rows.len() == 1 && rows.values().all(answered) {
                for row in rows.values() {
                    let mut last = None;
                    for cell in row.values() {
                        match known(cell) {
                            // «Документ | Паспорт»: the second one is an answer.
                            Some(l) if last.is_none_or(|(_, used)| used) => {
                                last = Some(((l, cell[0]), false));
                                out.own.insert(cell[0]);
                            }
                            _ => {
                                if let Some((l, used)) = &mut last {
                                    out.of.extend(cell.iter().map(|i| (*i, *l)));
                                    *used = true;
                                }
                            }
                        }
                    }
                }
            } else if head >= 1 && rows.len() > 1 {
                let mut heads: BTreeMap<usize, (Label, usize)> = BTreeMap::new();
                for (n, row) in rows.values().enumerate() {
                    // Most of the row is known: the rest of it is heads too.
                    if n == 0 {
                        let all = 2 * head > row.len();
                        out.own.extend(row.values().filter(|c| all || known(c).is_some()).flatten());
                    }
                    for (column, cell) in row {
                        match known(cell).filter(|_| n == 0) {
                            Some(l) => drop(heads.insert(*column, (l, cell[0]))),
                            None if n > 0 => {
                                out.of.extend(
                                    heads.get(column).into_iter().flat_map(|h| cell.iter().map(move |i| (*i, *h))),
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
