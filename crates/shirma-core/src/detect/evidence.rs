//! What the words around say: after initials, a title, a label or «жена» stands a person, whatever a list of words
//! says. «Липень» and "Price" are ordinary words and surnames; here none of them stays visible in silence.
//!
//! The rules hide every name that no list knows. This is the second look at what they left out.

use super::judge::{is_listed_trade, is_national, is_patronymic, is_quality, is_rubbish};
use super::labels::{Label, asks_name, asks_surname, is_surname, label};
use super::{is_capitalised, is_common, is_none, is_role, words};
use crate::docx::Paragraph;
use crate::mock;
use crate::rules::{self, Finding, Kind, overlaps};
use regex::Regex;
use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::LazyLock;

fn re(rule: &str) -> Regex {
    Regex::new(rule).expect("valid rule")
}

/// How well a word can be a name where a name is expected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Fit {
    /// An action, a label of a person: never a name there.
    No,
    /// «Продавец», "Swift", "Holder": only right after a title or initials, and only as a question.
    Role,
    /// «Директор»: a name only if nothing else can be one.
    Post,
    /// «Город», "Price": less likely than any other word.
    Label,
    Good,
}

/// «Согласовано», "Approved": what is done with a paper stands beside a signature.
fn is_action(word: &str) -> bool {
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^\p{L}{2,}(?:[оу]ван|влен|ржд[её]н|ржан|ждан|жден|джан|дпис[аы]н|дготовлен|луч[ае]н|ра[вў]лен|несен|ладзен|верджан|годнен|писан)(?:о|а|ы|и|і|ий|ы[йм]|ая)?$",
        )
    });
    const LIST: &str = " утверждаю согласен согласна одобряю рекомендую сдал сдала принял приняла составил составила \
        проверил проверила подписал подписала получил получила выполнил выполнила разрешаю дата date data зацвярджаю згодны згодна \
        згоден затверджую прийняв прийняла склав склала перевірив перевірила підписав підписала отримав отримала здав здала \
        прыняў прыняла склаў праверыў праверыла падпісаў падпісала атрымаў атрымала здаў верно вярно вірно копия копія \
        принято прынята прийнято принят принята выдано выдана видано сдано здано открыто закрыто approved signed agreed received \
        accepted confirmed checked prepared witnessed authorised authorized verified certified issued dated copy approvato \
        approvata firmato firmata visto letto confermato ricevuto accettato sottoscritto verificato rilasciato autorizzato ";
    let low = word.to_lowercase();
    SHAPE.is_match(&low) || LIST.contains(&format!(" {low} "))
}

pub(super) fn is_post(word: &str) -> bool {
    const MORE: &str = " судья судьи суддя судді суддзя врач лікар урач нотариус нотаріус натарыус прокурор пракурор \
        следователь слідчий следчы заместитель заступник намеснік руководитель керівник кіраўнік учитель вчитель настаўнік \
        профессор прафесар професор доцент дацэнт капитан капітан майор маёр лейтенант лейтэнант полковник палкоўнік \
        водитель водій вадзіцель president judge secretary doctor captain solicitor giudice notaio medico segretario \
        segretaria responsabile insegnante ";
    let named = MORE.contains(&format!(" {} ", word.to_lowercase()));
    !is_listed_trade(word) && (named || rules::posts(word).iter().any(|r| r.start == 0 && r.end == word.len()))
}

pub(super) fn fit(word: &str) -> Fit {
    let of = label(word);
    let role = is_role(word) || word.eq_ignore_ascii_case("holder");
    if is_none(word) || is_action(word) || !role && (asks_name(word) || of == Some(Label::Personal)) {
        Fit::No
    } else if role {
        Fit::Role
    } else if is_post(word) {
        Fit::Post
    } else if of.is_some() {
        Fit::Label
    } else {
        Fit::Good
    }
}

/// «СУДДЗЯ РЭУТ», "JUDGE MARLOCK": the word in capitals right after the role of a person is a surname, whatever the
/// model calls it. Only where the word cannot be the place of the work: «ДИРЕКТОР ШКОЛЫ», «ДИРЕКТОР ТЭЦ». What is
/// left out here is no less visible than without the rule.
pub(super) fn after_role(text: &str, ordinary: impl Fn(&str) -> bool) -> Vec<Range<usize>> {
    static ROLE: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?ix)(?:^|[^\p{L}])(?:
            судья|судд?[ьз]?я|адв[ао]кат|нот[ао]р[иі]ус|натарыус|секретарь|секретар|сакратар|д[иіы]р[еэ]ктор|дырэктар
            |рект[оа]р|рэктар|декан|дэкан|врач|лікар|урач|прокурор|пракурор|след[оа]ватель|слідчий|следчы|юрист|юрыст
            |председатель|старшыня|голова|начальник|начальнік|заведующий|загадчык|завідувач|бухгалтер|бухгалтар
            |инспектор|інспектар|інспектор|инженер|інженер|інжынер|механик|механік|экспертъ?|эксперт|експерт
            |переводчик|перакладчык|перекладач|учитель|вчитель|настаўнік
            |judge|advocate|attorney|lawyer|barrister|solicitor|notary|secretary|director|doctor|prosecutor|manager|chairman
            |giudice|avvocato|notaio|segretari[oa]|direttore|direttrice|dottore|dottoressa|medico|procuratore|presidente
            )(?:\s(?:судебного\s|судовага\s|судового\s)?(?:заседания|пасяджэння|засідання))?
            [\x20\u{a0}]*:?[\x20\u{a0}\t_]+(?-i:(?P<v>\p{Lu}[\p{Lu}'’ʼ]+(?:-\p{Lu}[\p{Lu}'’ʼ]+)?))(?P<end>[^\p{L}\p{N}]|$)")
    });
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = ROLE.captures_at(text, at) {
        let Some(v) = c.name("v") else { break };
        // «СЕКРЕТАРЬ СУДЬЯ РЭУТ»: the word may be a role itself.
        at = text[..v.start()].char_indices().next_back().map_or(0, |(i, _)| i);
        let own = v.as_str();
        let label = text[v.end()..].trim_start().starts_with(':');
        let form = rules::legal_form(&text[v.start()..]).is_some_and(|f| f.start == 0);
        let hyphen = |w: &str| w.split('-').any(&ordinary);
        if !label
            && !form
            && is_in_first_case(own)
            && !is_short_name(own)
            && !is_work(own)
            && fit(own) == Fit::Good
            && !hyphen(own)
        {
            out.push(v.range());
        }
    }
    out
}

/// What [`after_role`] cannot tell, but the lists know as a surname: «ДИРЕКТОР ШУЛЬГА», «Адвоката Полоза», "Judge
/// Price". Each is a question, in capitals and with one capital letter.
pub(super) fn surnames_after_role(text: &str) -> Vec<Range<usize>> {
    static ROLE: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?ix)(?:^|[^\p{L}])(?:(?P<first>
            судья|суддя|суддзя|голова|старшыня|заведующий|завідувач|загадчык
            |(?:адв[ао]кат|нотар[иі]ус|натарыус|д[иы]р[эе]ктар|директор|рект[оа]р|рэктар|декан|дэкан|врач|лікар|урач|прокурор
            |пракурор|следователь|слідчий|следчы|юрист|юрыст|председатель|начальник|начальнік|бухгалтер|бухгалтар|инспектор
            |інспектар|інспектор|инженер|інженер|інжынер|механик|механік|эксперт|експерт|секретарь|секретар|сакратар
            |переводчик|перакладчык|перекладач|учитель|вчитель|настаўнік)
            |judge|advocate|attorney|lawyer|barrister|solicitor|notary|secretary|director|doctor|prosecutor|manager|chairman
            |giudice|avvocato|notaio|segretari[oa]|direttore|direttrice|dottore|dottoressa|medico|procuratore|presidente)
            |судь[иеюё]й?|судд[іею]ю?|суддз[іею]й?|голов[иіуо]ю?|заведующ(?:его|ему|им)|загадчык[ау]
            |(?:адв[ао]кат|нотар[иі]ус|натарыус|д[иы]р[эе]ктар|директор|рект[оа]р|рэктар|декан|дэкан|врач|лікар|урач|прокурор
            |пракурор|следовател|слідч|следч|юрист|юрыст|председател|начальник|начальнік|бухгалтер|бухгалтар|инспектор
            |інспектар|інспектор|инженер|інженер|інжынер|механик|механік|эксперт|експерт|секретар|сакратар|завідувач
            |переводчик|перакладчык|перекладач|учител|вчител|настаўнік)
            (?:а|у|ом|ем|ём|е|ы|и|і|я|ю|ові|еві|єві|ого|ому|ага|аму|им|ім|ым))
            (?:\s(?:судебного\s|судовага\s|судового\s)?(?:заседания|пасяджэння|засідання))?
            [\x20\u{a0}]*:?[\x20\u{a0}\t_]+(?-i:(?P<v>\p{Lu}[\p{L}'’ʼ]+(?:-\p{Lu}[\p{L}'’ʼ]+)?))(?:[^\p{L}\p{N}]|$)")
    });
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = ROLE.captures_at(text, at) {
        let Some(v) = c.name("v") else { break };
        at = text[..v.start()].char_indices().next_back().map_or(0, |(i, _)| i);
        let first = c.name("first").is_some();
        if goes_on_after_role(v.as_str()) {
            continue;
        }
        if fit(v.as_str()) >= Fit::Label && v.as_str().split('-').any(|w| is_listed_surname(w, first)) {
            out.push(v.range());
        }
    }
    out
}

/// "THE ATTORNEY MAY SELL": in a line of capitals the sentence goes on. "Judge May" is a person. «Procuratore speciale»
/// is a title however it is written.
pub(super) fn goes_on_after_role(word: &str) -> bool {
    const SMALL: &str = " may can will shall must than then such over every been born given her his our you your that \
        this per che chi cui dai dal del dell dove нам нами ";
    let low = format!(" {} ", word.to_lowercase());
    low == " speciale " || !word.contains(char::is_lowercase) && SMALL.contains(&low)
}

/// Whether a list has the surname. `first`: only in the first case, as it stands after a role in the first case:
/// «НАЧАЛЬНИК ЦЕХА» is nobody called Цех.
pub(super) fn is_listed_surname(word: &str, first: bool) -> bool {
    static EAST: LazyLock<BTreeSet<String>> =
        LazyLock::new(|| include_str!("../surnames_east.txt").lines().map(|l| l.replace('ё', "е")).collect());
    static STEMS: LazyLock<BTreeSet<String>> = LazyLock::new(|| EAST.iter().map(|w| super::stem(w)).collect());
    let low = word.to_lowercase().replace('ё', "е").replace(['’', 'ʼ'], "'");
    if !super::is_cyrillic(&low) {
        return is_surname(&low);
    }
    // «Лисовская» is in the list as «Лисовский».
    let man = || {
        let of = |tail: &str, ends: &[&str]| {
            low.strip_suffix(tail).is_some_and(|s| ends.iter().any(|e| EAST.contains(&format!("{s}{e}"))))
        };
        of("ая", &["ий", "ый", "ой", "і", "ы"])
            || ["ова", "ева", "ина", "іна", "їна", "ына"].iter().any(|e| low.ends_with(e)) && of("а", &[""])
            || low.ends_with("ька") && of("а", &["ий"])
    };
    // «Соловья» is «Соловей»: a vowel that comes and goes.
    let fleeting = || {
        low.strip_suffix(['я', 'ю']).and_then(|s| s.strip_suffix('ь')).is_some_and(|s| EAST.contains(&format!("{s}ей")))
    };
    EAST.contains(&low) || man() || !first && (STEMS.contains(&super::stem(&low)) || fleeting())
}

/// A surname after a role stands in the first case. Most ordinary words there are in the second one: «ШКОЛЫ»,
/// «РЕЕСТРА», «ГОРОДСКОГО». A surname that ends like them («ГАЛУШКА») is not certain.
pub(super) fn is_in_first_case(word: &str) -> bool {
    static SECOND: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?:[аеиіїуэюяы]|[оеаяё]г[оа]|[оеаэ]му|[оеаэ][йїю]|[ыиі][ймх])$"));
    static FIRST: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?:[оеё]ва|ска[яа]|цка[яа]|дзе|швил[иі]|[сц]к[іи]|[сцз]ь?к[иі]й)$"));
    let low = word.to_lowercase();
    !super::is_cyrillic(word) || FIRST.is_match(&low) || !SECOND.is_match(&low)
}

/// Where people work and what they are: «ДИРЕКТОР ЛЕСХОЗ», «ИНЖЕНЕР ТЕХНОЛОГ», «НАЧАЛЬНИК СКЛАДОВ». No list of ordinary
/// Russian, Belarusian or Ukrainian words is at hand, so these are the shapes and the words that stand after a role.
pub(super) fn is_work(word: &str) -> bool {
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?:хоз|гас|госп|канал|сбыт|збут|строй|трест|комб[иі]нат|камбінат|маш|пром|торг|транс|снаб|реестр|[тд]ор|ктар|лог|лаг|[иі]ст|певт|пеўт|трик|трык|[еэ]нт|ант|граф|метр)$",
        )
    });
    const LIST: &str = " депо складов складів складоў проектов проєктів проектів праектаў закупок закупівель закупак кадров \
        кадрів кадраў перевозок перевезень перавозак продаж работ робіт услуг послуг паслуг заводов заводів заводаў \
        цехов цехів цэхаў домов будинків магазинов магазинів сетей систем курсов курсів курсаў отпуск отпусков відпусток \
        адпачынак больничный персонал баз касс кас ферм шахт судов судів судоў участков unesco cantiere verbalizzante \
        supplente reggente uscente гараж карьер вокзал вакзал штаб бассейн экипаж питомник розплідник заповедник \
        заповідник запаведнік об'ект аб'ект об'єкт пассажир расчетов оригинал арыгінал оригінал временно тимчасово \
        часова особисто асабіста кассир касир касір слесарь слюсар слесар наладчик помощник помічник памочнік \
        спорткомплекс canteen helper mensa cassiere aiutante odontoiatra ";
    let low = word.to_lowercase();
    super::is_cyrillic(word) && SHAPE.is_match(&low) || LIST.contains(&format!(" {low} "))
}

/// «ТЭЦ», «БГУИР», «ЗАГС», "NASA": letters of a long name, or too few letters to tell.
pub(super) fn is_short_name(word: &str) -> bool {
    const LIST: &str = " сизо роно гороно облоно районо овир белаз камаз детсад завуч медпункт юнеско юнисеф ";
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^[^аеёиоуыэюяіїє]*$|^[бвгдйклмнпртфцч][бгджзйкпстфхцчшщ]|[бвгджзкпстфхцчшщ]{2}$|[бвгджзйклмнпрстўфхцчшщ]{3}$",
        )
    });
    let count = word.chars().count();
    let low = word.to_lowercase();
    count < 4
        || !super::is_cyrillic(word) && count < 5
        || LIST.contains(&format!(" {low} "))
        || super::is_cyrillic(word) && count <= 5 && SHAPE.is_match(&low) && !low.ends_with("ст")
}

/// Whether the word can stand where a name is asked for.
pub(super) fn can_be_name(word: &str) -> bool {
    fit(word) > Fit::No && !is_national(word)
}

/// Words after which a letter is a number of a list: «Витамин С. Препарат …», «форма Б».
fn counts_by_letters(before: &str) -> bool {
    static MORE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b(?:форм|бланк|гепатит|гэпатыт|hepatitis|form|plan|план|модел|мадэл|model|уров|узров|рівен|level|grade|option|опци|шкал|сери|серы|сері|букв|літар|лит|литер|билет|білет|кабинет|кабінет|подъезд|пад'езд|під'їзд|зон|точк|zone|room|unit|annexe|item|clause|modello|zona|opzione|scala|interno|учащ|вучн|клас)\p{L}{0,3}[ \u{a0}]*$",
        )
    });
    rules::ends_with_lettered(before) || MORE.is_match(before)
}

/// "U.S. Treasury", "P.O. Box": letters that belong to nobody.
fn is_known_letters(two: &str) -> bool {
    const LIST: &str = " US UK EU UN UE PO NB ID SA SR SP PA CF BC AD DC LP NV BV QC PM AM IE EG PS SS TV HR IT PI PR AG CV CI NY LA VA CD CA RE ";
    let letters: String = two.chars().filter(|c| c.is_alphabetic()).collect();
    LIST.contains(&format!(" {letters} "))
}

/// The look at one text. `taken`: what is hidden already.
struct Look<'a> {
    text: &'a str,
    taken: &'a [Range<usize>],
    public: Vec<Range<usize>>,
    /// The place and whether it is certain.
    out: Vec<(Range<usize>, bool)>,
}

impl<'a> Look<'a> {
    fn new(text: &'a str, taken: &'a [Range<usize>]) -> Self {
        let laws = rules::laws(text);
        let public = rules::public(text).into_iter().map(|p| p.range).chain(laws).collect();
        Self { text, taken, public, out: Vec::new() }
    }

    fn is_taken(&self, r: &Range<usize>) -> bool {
        self.taken.iter().any(|t| overlaps(t, r))
    }

    fn fit(&self, r: &Range<usize>) -> Fit {
        let word = &self.text[r.clone()];
        if self.public.iter().any(|p| overlaps(p, r)) || is_national(word) { Fit::No } else { fit(word) }
    }

    /// Letters that a scanner could not read are never certain.
    fn hide(&mut self, whole: Range<usize>, word: &Range<usize>) {
        let sure = !is_rubbish(&self.text[word.clone()]);
        self.out.push(if sure { (whole, true) } else { (word.clone(), false) });
    }

    fn ask(&mut self, r: &Range<usize>) {
        self.out.push((r.clone(), false));
    }

    /// Nothing but the end of a line or a mark follows.
    fn closes(&self, end: usize) -> bool {
        let rest = self.text[end..].trim_start_matches([' ', '\u{a0}', '\t']);
        rest.is_empty() || rest.starts_with(['\n', ',', '.', ';', ')', '/', '(', '«', '"', '_', '!'])
    }

    fn goes_on(&self, end: usize) -> bool {
        self.text[end..].trim_start().starts_with(char::is_lowercase)
    }

    /// The capitalised words from `at` on with nothing but a space between them.
    fn run(&self, at: usize, most: usize) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for w in words(&self.text[at..]) {
            let w = at + w.start..at + w.end;
            let from = out.last().map_or(at, |l| l.end);
            let gap = &self.text[from..w.start];
            let near = gap.chars().all(|c| matches!(c, ' ' | '\u{a0}' | '.' | '_')) || out.is_empty() && gap.len() < 4;
            // «жены В. Липень»: an initial goes with the name.
            let letter = self.text[w.clone()].chars().count() == 1;
            if out.len() == most
                || !near
                || !is_capitalised(&self.text[w.clone()])
                || gap.contains('.') && !letter && !self.initial_before(w.start)
            {
                break;
            }
            out.push(w);
        }
        out.retain(|w| self.text[w.clone()].chars().count() > 1);
        out
    }

    fn initial_before(&self, at: usize) -> bool {
        static INITIAL: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|[^\p{L}])\p{Lu}\.[ \u{a0}]?$"));
        INITIAL.is_match(&self.text[..at])
    }

    /// «Начальник [подпись] О. Т. Липень», «Липень О. Т.»: two initials are stronger than any list of words.
    fn two_initials(&mut self) {
        static TWO: LazyLock<Regex> = LazyLock::new(|| {
            re(
                r"(?:(?P<before>\p{Lu}[\p{L}’'ʼ]+(?:-\p{Lu}[\p{L}’'ʼ]+)?),?[ \u{a0}]{1,2}|\b)(?P<two>[А-ЯЁІЇЄҐЎ]\.[ \u{a0}]?[А-ЯЁІЇЄҐЎ]\.|[A-Z]\.[ \u{a0}]?[A-Z]\.)(?:[ \u{a0}]{0,2}(?P<after>\p{Lu}[\p{L}’'ʼ]+(?:-\p{Lu}[\p{L}’'ʼ]+)?))?",
            )
        });
        for c in TWO.captures_iter(self.text) {
            let Some(two) = c.name("two").map(|m| m.range()) else { continue };
            let own = &self.text[two.clone()];
            // «М.П.» is the place of the stamp more often than a person.
            let stamp = own.chars().filter(|c| c.is_alphabetic()).eq("МП".chars());
            let tight = own.is_ascii() && own.len() == 4 || stamp;
            if tight && is_known_letters(&self.text[two.clone()]) || self.text[..two.start].ends_with('.') {
                continue;
            }
            let side = |n| c.name(n).map(|m| m.range());
            let (before, after) = (side("before"), side("after"));
            let taken = |s: &Option<Range<usize>>| s.as_ref().is_some_and(|r| self.is_taken(r));
            let of = |s: &Option<Range<usize>>| s.as_ref().map_or(Fit::No, |r| self.fit(r));
            let (b, a) = (of(&before), of(&after));
            if taken(&before) || taken(&after) {
                // «Ратуша О. Т. Ковальчук»: one side is the name, the other may be it too.
                let (other, fit) = if taken(&before) { (after, a) } else { (before, b) };
                let named = |r: &Range<usize>| fit == Fit::Good || fit == Fit::Label && self.closes(r.end);
                let other = other.filter(|r| named(r) && !self.is_taken(r));
                if let Some(r) = other {
                    self.ask(&r);
                }
                continue;
            }
            let first = match (before, after) {
                (None, None) => continue,
                (Some(x), None) => (x, b, None, two.end),
                (None, Some(y)) => (y, a, None, two.start),
                (Some(x), Some(y)) => {
                    // «Принял Липень О. Т. Оплата произведена»: the next sentence.
                    let next = self.goes_on(y.end) && !super::starts_sentence(self.text, x.start);
                    if b > a || b == a && next {
                        (x, b, Some((y, a)), two.end)
                    } else {
                        (y, a, Some((x, b)), two.start)
                    }
                }
            };
            let (name, fit, other, edge) = first;
            // "The Rules N. A. Sales": Latin letters without a space may be an abbreviation.
            match fit {
                Fit::No => continue,
                // «Продавец О. Т.»
                Fit::Role if name.start < two.end && !self.text[name.clone()].is_ascii() => continue,
                Fit::Good if !tight => self.hide(name.start.min(edge)..name.end.max(edge), &name),
                // «О. Т. Майстер» is a person, «Директор О. Т.» a question.
                Fit::Post | Fit::Label if name.start >= two.end && !tight => {
                    self.hide(name.start.min(edge)..name.end.max(edge), &name)
                }
                _ => self.ask(&name),
            }
            if let Some((r, f)) = other
                && (f == Fit::Good
                    || (f > Fit::Role || f == Fit::Role && fit < Fit::Good) && r.start >= two.end && self.closes(r.end))
            {
                self.ask(&r);
            }
        }
    }

    /// «Р. Липень», "B. Price", «Липень Р.»: one initial is a question.
    fn one_initial(&mut self, list: bool) {
        static AFTER: LazyLock<Regex> =
            LazyLock::new(|| re(r"(?:^|[^\p{L}\d.])\p{Lu}\.[ \u{a0}]{0,2}(?P<v>\p{Lu}[\p{L}'’ʼ-]{2,})"));
        static BEFORE: LazyLock<Regex> = LazyLock::new(|| {
            re(r"(?P<v>\p{Lu}[\p{L}'’ʼ-]{2,})[ \u{a0}]{1,2}\p{Lu}\.(?:[ \u{a0}]*(?:$|[\n,;)/]|\p{Ll}))")
        });
        for c in AFTER.captures_iter(self.text) {
            let (Some(all), Some(v)) = (c.get(0), c.name("v")) else { continue };
            let letter = all.start() + all.as_str().find(char::is_uppercase).unwrap_or(0);
            let before = &self.text[..letter];
            let item = list && before.trim().is_empty();
            if !item && !self.initial_before(letter) && !counts_by_letters(before) && self.fit(&v.range()) > Fit::No {
                self.ask(&v.range());
            }
        }
        for v in BEFORE.captures_iter(self.text).filter_map(|c| c.name("v")) {
            if !counts_by_letters(&self.text[..v.end()]) && self.fit(&v.range()) >= Fit::Label {
                self.ask(&v.range());
            }
        }
    }

    /// "Mr Price", «господин Липень», "SIG. MARZO".
    fn titled(&mut self) {
        static LATIN: LazyLock<Regex> = LazyLock::new(|| {
            re(
                r"\b(?:(?:Mr|Mrs|Ms|Miss|Dr|MR|MRS|MS|MISS|DR)\b\.?|(?:[Ss]ig|SIG)\.(?:\s?(?:ra|na|RA|NA))?|[Ss]ignor[ae]?|SIGNOR[AE]?|(?:[Dd]ott|DOTT)\.(?:\s?(?:ssa|SSA))?|[Dd]ottor(?:e|essa)|DOTTOR(?:E|ESSA)|(?:[Aa]vv|AVV|[Ii]ng|ING|[Gg]eom|GEOM|[Rr]ag|RAG|[Pp]rof|PROF)\.)[ \u{a0}]+",
            )
        });
        static CYRILLIC: LazyLock<Regex> = LazyLock::new(|| {
            re(
                r"(?i)(?:^|[^\p{L}])(?P<t>господин(?:а|у|ом|е)?|госпож[аеиу]|госпожой|г-н[ауе]?|г-жа|г-ж[еиу]|г-ном|пан(?:а|у|ом|ові|і|и|ы|е|ою|яй)?|спадар(?:а|у|ом|ыня|ыні)?|тов\.|товарищ(?:а|у)?|проф\.|инж\.|гр\.|(?:гражданин|гражданк|громадянин|громадянк|грамадзянін|грамадзянк|грамадзянц)(?:а|у|ом|и|е|ой|і|ою|ы|ай)?)[ \u{a0}]+",
            )
        });
        const PROGRAMS: [&str; 7] = ["Word", "Office", "Excel", "Windows", "Teams", "Outlook", "Access"];
        let latin = LATIN.find_iter(self.text).map(|m| (m.end(), m.as_str().trim().to_string()));
        let all: Vec<(usize, String)> = latin
            .chain(CYRILLIC.captures_iter(self.text).filter_map(|c| Some((c.get(0)?.end(), c["t"].to_lowercase()))))
            .collect();
        for (at, title) in all {
            let list = self.run(at, 3);
            if title.eq_ignore_ascii_case("ms")
                && list.first().is_some_and(|w| PROGRAMS.contains(&&self.text[w.clone()]))
            {
                continue;
            }
            // «гражданин Литвы»: a country or a town follows as often as a name.
            let sure = !title.starts_with("гр") && !title.starts_with("громад") && title != "MS";
            self.expected(&list, sure);
        }
    }

    /// Where the first of these words must be a name: it is hidden if `sure`, the words after it are asked about.
    fn expected(&mut self, list: &[Range<usize>], sure: bool) {
        let named = list.iter().any(|w| self.is_taken(w));
        for (n, w) in list.iter().enumerate() {
            let fit = self.fit(w);
            if fit == Fit::No || fit == Fit::Role && n > 0 {
                break;
            }
            if self.is_taken(w) {
                continue;
            }
            if !named && n == 0 {
                if sure && fit == Fit::Good { self.hide(w.clone(), w) } else { self.ask(w) }
            } else if fit == Fit::Good {
                self.ask(w);
            }
        }
    }

    /// «Фамилия: Липень», «Прізвище ЛИПЕНЬ», "Signature: May".
    fn labelled(&mut self) {
        static BARE: LazyLock<Regex> = LazyLock::new(|| {
            re(
                r"\b(?i:фамилия|имя|отчество|прізвище|ім['’ʼ]я|по батькові|прозвішча|імя|імя па бацьку|surname|forename|cognome|nome)[ \u{a0}]+(?:\p{Lu})",
            )
        });
        static TITLE: LazyLock<Regex> =
            LazyLock::new(|| re(r"^[\s\u{a0}_]*(?:(?:Mrs?|Ms|Miss|Dr|Prof|Sig|Sig\.ra|Dott|Dott\.ssa)\.?\s+)?"));
        let mut places: Vec<(usize, bool)> = Vec::new();
        for (at, _) in self.text.match_indices(':') {
            let before = &self.text[..at];
            let own = before.rsplit(['.', ',', ';', ':', '\n', '\t', ')', '(']).next().unwrap_or("");
            let list = words(own);
            let tails = list.iter().rev().take(4).map(|w| own[w.start..].trim());
            let whole = std::iter::once(before.rsplit(['\n', '\t', ';', ':']).next().unwrap_or("").trim());
            let found: Vec<&str> = tails.chain(whole).filter(|t| asks_name(t) || is_patient(t)).collect();
            if !found.is_empty() {
                let skip = TITLE.find(&self.text[at + 1..]).map_or(0, |m| m.end());
                places.push((at + 1 + skip, found.into_iter().any(asks_surname)));
            }
        }
        for m in BARE.find_iter(self.text) {
            let last = m.as_str().chars().next_back().map_or(0, char::len_utf8);
            places.push((m.end() - last, false));
        }
        for (at, sure) in places {
            let list = self.run(at, 3);
            // «Подпись: Дата:» are two labels.
            let next = list.first().is_some_and(|w| self.text[w.end..].trim_start().starts_with(':'));
            if !next {
                self.expected(&list, sure);
            }
        }
    }

    /// «Исп. Липень», and «Липень 55 04 19» on a line of its own: who prepared a letter and how to call them.
    fn prepared(&mut self) {
        const SERVICES: &str = " факс телефакс приёмная приемная бухгалтерия бухгалтэрыя бухгалтерія канцелярия канцылярыя \
            канцелярія касса каса склад регистратура рэгістратура реєстратура справочная даведачная довідкова дежурный \
            дзяжурны черговий секретариат сакратарыят секретаріат кадры охрана ахова охорона fax tel office reception \
            accounts итого всего усяго разам сумма код счёт счет ";
        for at in rules::after_prepared(self.text) {
            let list = self.run(at, 3);
            self.expected(&list, false);
        }
        for line in self.text.split_inclusive('\n') {
            let start = line.as_ptr() as usize - self.text.as_ptr() as usize + line.len() - line.trim_start().len();
            let list = self.run(start, 3);
            let (Some(first), Some(last)) = (list.first(), list.last()) else { continue };
            // An empty line has no words of its own: those that were found stand after it.
            let Some(number) = self.text.get(last.end..start + line.trim_start().len()).map(str::trim) else {
                continue;
            };
            let phone = number.contains([' ', '\u{a0}', '-', '–']) && rules::is_town_phone(number);
            let word = self.text[first.clone()].to_lowercase();
            if first.start == start && phone && !SERVICES.contains(&format!(" {word} ")) && self.fit(first) == Fit::Good
            {
                self.expected(&list, false);
            }
        }
    }

    /// «со слов жены Веры», «муж Май», "Dear Price".
    fn introduced(&mut self) {
        const ADDRESSED: &str = " sir sirs madam all customer customers client clients colleague colleagues team friend friends \
            parent parents member members господа господин госпожа клиент клиенты коллега коллеги друзья друг пан пани пане пані \
            панове родители партнёры партнеры покупатель пользователь калегі сябры спадар спадарыня колеги друзі добродію \
            signore signora signori cliente clienti collega colleghi amici socio soci utente ";
        for (r, greeted) in rules::by_kin(self.text) {
            let list = self.run(r.start, 3);
            let first = list.first().map_or("", |w| &self.text[w.clone()]).to_lowercase();
            if !greeted || !ADDRESSED.contains(&format!(" {first} ")) {
                self.expected(&list, false);
            }
        }
    }

    /// «Липень Игорь Сергеевич», «Игорь Сергеевич Липень»: beside a first name and a patronymic stands a surname.
    fn with_patronymic(&mut self) {
        const KIN: &str = " отец мать сын дочь брат сестра муж жена бабушка дедушка бацька маці дачка сястра жонка батько мати \
            син донька дружина чоловік учитель учительница врач настаўнік вчитель лікар ";
        static POLITE: LazyLock<Regex> = LazyLock::new(|| {
            re(
                r"(?i)^(?:(?:много|глубоко|высоко)?уваж|дорог|дораг|мил(?:ый|ая)|шан[оа]в|шаноўн|вельмиш|паважан|(?:главн|галоўн|головн|старш|младш)(?:ый|ий|ы|ого|ому|ага|аму|ая|а)$)",
            )
        });
        let all = words(self.text);
        let word = |w: &Range<usize>| &self.text[w.clone()];
        let near = |a: &Range<usize>, b: &Range<usize>| super::is_near(self.text, a, b);
        let mut found = Vec::new();
        for (i, p) in all.iter().enumerate().skip(1) {
            let given = &all[i - 1];
            let pair =
                is_capitalised(word(p)) && is_patronymic(word(p)) && near(given, p) && is_capitalised(word(given));
            if !pair || !(self.is_taken(given) || mock::known_name(word(given)).is_some()) {
                continue;
            }
            let side = |n: Option<usize>, to: &Range<usize>| {
                let w = n.and_then(|n| all.get(n)).filter(|w| near(w, to) && is_capitalised(word(w)) && w.len() > 2)?;
                Some((w.clone(), self.fit(w)))
            };
            let (before, after) = (side(i.checked_sub(2), given), side(Some(i + 1), p));
            // The whole name is hidden as one place: its ends tell whether a surname is in it.
            let known = |s: &Option<(Range<usize>, Fit)>| s.as_ref().is_some_and(|(r, _)| self.is_taken(r));
            if known(&after) {
                continue;
            }
            if known(&before) {
                // «Принят Игорь Сергеевич Липень»: the word before was taken for a surname.
                let last = after.filter(|(r, f)| *f >= Fit::Label && (self.closes(r.end) || self.goes_on(r.end)));
                found.extend(last.map(|(r, _)| (r, false)));
                continue;
            }
            let labelled = |w: &Range<usize>| self.text[w.end..].trim_start().starts_with(':');
            let after = after.filter(|(r, f)| *f > Fit::Role && !labelled(r));
            let polite = |w: &str| {
                POLITE.is_match(w)
                    || mock::is_title(w)
                    || is_post(w)
                    || KIN.contains(&format!(" {} ", w.to_lowercase()))
            };
            let before = before.filter(|(r, f)| *f > Fit::Role && !polite(word(r)));
            let only = before
                .as_ref()
                .is_some_and(|(r, _)| self.text[..r.start].trim().is_empty() && self.text[p.end..].trim().is_empty());
            if let Some((r, f)) = after {
                let sure = f == Fit::Good && before.is_none() && (self.closes(r.end) || self.goes_on(r.end));
                found.push((r, sure));
            }
            if let Some((r, f)) = before {
                found.push((r, only && f == Fit::Good));
            }
        }
        for (r, sure) in found {
            if sure { self.hide(r.clone(), &r) } else { self.ask(&r) }
        }
    }
}

/// «Пациент:», "Holder:": labels of a person that are no labels of a table.
fn is_patient(text: &str) -> bool {
    const LIST: &str = "|пациент|пациентка|пацыент|пацыентка|пацієнт|пацієнтка|patient|paziente|al nome di|";
    LIST.contains(&format!("|{}|", text.to_lowercase()))
}

/// Places where somebody must be named and nothing is hidden: `true` if it is certain, `false` for a question.
pub(super) fn look(ps: &[Paragraph], found: &[Vec<Finding>]) -> Vec<(usize, Range<usize>, bool)> {
    let taken: Vec<Vec<Range<usize>>> = (found.iter())
        .map(|l| l.iter().filter(|f| f.kind.hidden_by_default()).map(|f| f.range.clone()).collect())
        .collect();
    let letters: BTreeSet<char> = ps.iter().filter_map(|p| item(&p.text)).collect();
    let mut out = Vec::new();
    for (i, p) in ps.iter().enumerate() {
        if !p.text.contains(char::is_uppercase) {
            continue;
        }
        let mut look = Look::new(&p.text, &taken[i]);
        look.two_initials();
        look.one_initial(item(&p.text).is_some_and(|c| in_order(c, &letters)));
        look.titled();
        look.labelled();
        look.introduced();
        look.prepared();
        look.with_patronymic();
        // Two rules may see one place: what is certain wins.
        look.out.sort_by_key(|(r, sure)| (!sure, r.start));
        out.extend(look.out.into_iter().map(|(r, sure)| (i, r, sure)));
    }
    out
}

/// «В. Приложения»: the letter of a list item.
fn item(text: &str) -> Option<char> {
    let mut chars = text.trim_start().chars();
    let letter = chars.next().filter(|c| c.is_uppercase())?;
    chars.next().is_some_and(|c| matches!(c, '.' | ')')).then_some(letter)
}

/// Another line begins with the letter before or after this one.
fn in_order(c: char, letters: &BTreeSet<char>) -> bool {
    ["ABCDEFGHIJKLMNOPQRSTUVWXYZ", "АБВГДЕЖЗИКЛМНОПРСТ", "АБВГҐДЕЄЖЗИІ"].iter().any(|row| {
        let row: Vec<char> = row.chars().collect();
        row.windows(2).any(|w| w[0] == c && letters.contains(&w[1]) || w[1] == c && letters.contains(&w[0]))
    })
}

/// «Принят Игорь Липень», "John Price": an ordinary word right beside a first name that is hidden alone.
pub(super) fn beside_first_name(text: &str, found: &[Finding]) -> Vec<Range<usize>> {
    let all = words(text);
    let hidden = |w: &Range<usize>| found.iter().any(|f| f.kind.hidden_by_default() && overlaps(&f.range, w));
    let alone = |w: &Range<usize>| {
        let own = |f: &&Finding| f.kind == Kind::Person && overlaps(&f.range, w);
        found.iter().find(own).is_some_and(|f| f.range == *w) && text[w.clone()].chars().count() >= 3
    };
    let look = Look::new(text, &[]);
    let mut out = Vec::new();
    for pair in all.windows(2).filter(|p| matches!(&text[p[0].end..p[1].start], " " | "\u{a0}")) {
        let (w, first) = match (alone(&pair[0]), alone(&pair[1])) {
            (true, false) => (&pair[1], false),
            (false, true) => (&pair[0], true),
            _ => continue,
        };
        let word = &text[w.clone()];
        let whole = text.trim().len() == pair[1].end - pair[0].start;
        let named = match look.fit(w) {
            Fit::Good => true,
            Fit::Label => look.closes(w.end) || look.goes_on(w.end),
            _ => false,
        };
        // «Вчера Игорь …»: at the start any word has a capital letter.
        let opens = first && super::starts_sentence(text, w.start) && !whole;
        let name = is_capitalised(word)
            && word.chars().count() >= 3
            && !hidden(w)
            && (is_common(word) || is_rubbish(word) && word.chars().count() >= 5);
        if name && !opens && named && !(first && is_quality(word)) {
            out.push(w.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::detect::judge::{is_common, is_rubbish};
    use crate::detect::{Detection, FindError, Finder, detect};
    use crate::docx::{Cell, Paragraph};
    use crate::rules::{Kind, overlaps};

    struct Silent;
    impl Finder for Silent {
        fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
            Ok(vec![])
        }
    }

    /// Lines; «a | b» is a row of a table.
    fn paper(lines: &[&str]) -> (Vec<Paragraph>, Detection) {
        let mut ps = Vec::new();
        for (row, line) in lines.iter().enumerate() {
            let table = line.contains(" | ");
            for (column, text) in line.split(" | ").enumerate() {
                ps.push(Paragraph {
                    part: "d".into(),
                    text: text.into(),
                    in_table: table,
                    page_break_before: false,
                    segments: vec![],
                    pictures: vec![],
                    comb: false,
                    cell: table.then_some(Cell { table: 1, row: row + 1, column: column + 1 }),
                });
            }
        }
        let d = detect(&ps, &mut Silent, |_, _| ());
        (ps, d)
    }

    #[derive(Debug, PartialEq)]
    enum Fate {
        Hidden,
        Asked,
        Silent,
    }

    /// What becomes of the last place of the word.
    fn fate(lines: &[&str], word: &str) -> Fate {
        let (ps, d) = paper(lines);
        let (i, at) = ps.iter().enumerate().rev().find_map(|(i, p)| Some((i, p.text.rfind(word)?))).unwrap();
        let r = at..at + word.len();
        if d.findings[i].iter().any(|f| f.kind.hidden_by_default() && f.range.start <= r.start && r.end <= f.range.end)
        {
            Fate::Hidden
        } else if d.doubts.iter().any(|(n, x)| *n == i && overlaps(x, &r)) {
            Fate::Asked
        } else {
            Fate::Silent
        }
    }

    /// Ordinary words that are surnames: months, trades, animals, colours, objects.
    const PEOPLE: [(&str, &str, &[&str]); 5] = [
        (
            "ru",
            "Май Март Апрель Мороз Мельник Писарь Кузнец Медведь Цвет Белый Молоток Город",
            &[
                "Начальник отдела [подпись] О. Т. {}",
                "НАЧАЛЬНИК ОТДЕЛА В.Р. {U}",
                "Начальник отдела {} О. Т.",
                "Ратуша О. Т. {}",
                "Приказ подготовил {} В.Р., копия верна",
                "Начальник Р. {}",
                "Р. {}",
                "Приказ подготовил {} Р.",
                "Фамилия: {}",
                "ФАМИЛИЯ: {U}",
                "Фамилия {}",
                "Фамилия | {}",
                "Подпись | {}",
                "со слов жены {}",
                "её муж {} согласен",
                "Уважаемый {}!",
                "Принят гражданин {} на работу",
                "Принят г-н {} на работу",
                "Принят Игорь Сергеевич {} на работу",
                "{} Игорь Сергеевич",
                "Принят Игорь {} на работу",
                "Исп. {}",
                "Исп. {} 55 04 19",
            ],
        ),
        (
            "be",
            "Ліпень Травень Жнівень Люты Каваль Ганчар Кравец Воўк Заяц Чорны Молат Мост",
            &[
                "Начальнік аддзела [подпіс] О. Т. {}",
                "НАЧАЛЬНІК АДДЗЕЛА В.Р. {U}",
                "Начальнік аддзела {} О. Т.",
                "Ратуша О. Т. {}",
                "Начальнік Р. {}",
                "Прозвішча: {}",
                "Прозвішча | {}",
                "Подпіс | {}",
                "са слоў жонкі {}",
                "Паважаны {}!",
                "Прыняты грамадзянін {} на працу",
                "Прыняты Ігар Сяргеевіч {} на працу",
                "{} Ігар Сяргеевіч",
                "Выканаўца: {}, 55 04 19",
                "{} 55 04 19",
            ],
        ),
        (
            "uk",
            "Липень Серпень Квітень Травень Лютий Майстер Писар Вовк Кіт Білий Молот Стіл",
            &[
                "Начальник відділу [підпис] О. Т. {}",
                "НАЧАЛЬНИК ВІДДІЛУ В.Р. {U}",
                "Начальник відділу {} О. Т.",
                "Ратуша О. Т. {}",
                "Начальник Р. {}",
                "Прізвище: {}",
                "Прізвище | {}",
                "Підпис | {}",
                "зі слів дружини {}",
                "Шановний {}!",
                "Прийнято громадянина {} на роботу",
                "Прийнято пана {} на роботу",
                "Прийнято Ігор Сергійович {} на роботу",
                "{} Ігор Сергійович",
                "Виконавець {}",
                "{} 55-04-19",
            ],
        ),
        (
            "en",
            "Price May March Cook Baker Judge Fox Wolf Green Stone Bishop Street",
            &[
                "The manager, J. R. {}",
                "MANAGER J. R. {U}",
                "Signed by J.R. {}",
                "Prepared by {} J. R.",
                "Prepared by B. {}",
                "B. {}",
                "We met Mr {} yesterday",
                "WE MET MR {U} YESTERDAY",
                "We met Dr. J. {} yesterday",
                "Surname: {}",
                "Surname | {}",
                "Signature | {}",
                "his wife {} agreed",
                "Dear {},",
                "Holder: {}",
            ],
        ),
        (
            "it",
            "Marzo Maggio Agosto Sarto Fabbro Lupo Gatto Rosso Martello Porta Conte Piazza",
            &[
                "Il responsabile M. R. {}",
                "IL RESPONSABILE M. R. {U}",
                "Firmato da {} M. R.",
                "Il responsabile M. {}",
                "Presente il sig. {} di persona",
                "PRESENTE IL SIG. {U} DI PERSONA",
                "Presente la dott.ssa {} di persona",
                "Cognome: {}",
                "Cognome | {}",
                "Firma | {}",
                "sua moglie {} presente",
                "Gentile {},",
                "Intestatario: {}",
            ],
        ),
    ];

    /// A silent refusal must not exist where the words around speak for a person.
    #[test]
    fn a_surname_that_is_an_ordinary_word_is_never_silent() {
        let mut silent = Vec::new();
        let (mut all, mut hidden) = (0, 0);
        for (language, names, places) in PEOPLE {
            for place in places {
                let mut lost = Vec::new();
                for name in names.split_whitespace() {
                    let upper = name.to_uppercase();
                    let word = if place.contains("{U}") { upper.as_str() } else { name };
                    let line = place.replace("{U}", word).replace("{}", word);
                    all += 1;
                    match fate(&[&line], word) {
                        Fate::Hidden => hidden += 1,
                        Fate::Asked => {}
                        Fate::Silent => lost.push(word.to_string()),
                    }
                }
                if !lost.is_empty() {
                    silent.push(format!("{language} «{place}»: {}", lost.join(" ")));
                }
            }
        }
        let lost: usize = silent.iter().map(|s| s.rsplit(": ").next().unwrap_or("").split(' ').count()).sum();
        println!("places {all}, hidden {hidden}, silent {lost}");
        assert!(silent.is_empty(), "silent {lost} of {all}:\n{}", silent.join("\n"));
    }

    fn questions(lines: &[&str]) -> Vec<String> {
        let (ps, d) = paper(lines);
        d.doubts.iter().map(|(i, r)| ps[*i].text[r.clone()].to_string()).collect()
    }

    fn shown(lines: &[&str]) -> Vec<String> {
        let (ps, d) = paper(lines);
        let on = |i: usize| d.findings[i].iter().filter(|f| f.kind.hidden_by_default()).rev();
        let mask = |(i, p): (usize, &Paragraph)| {
            let mut t = p.text.clone();
            on(i).for_each(|f| t.replace_range(f.range.clone(), "#"));
            t
        };
        ps.iter().enumerate().map(mask).collect()
    }

    /// Signs of several bytes from web pages, chats and other alphabets, put at every place of ordinary lines: whatever
    /// a paper holds, the search goes through.
    #[test]
    fn no_sign_at_any_place_stops_the_search() {
        let lines = [
            "Фамилия: Рогаль, паспорт МР 3127745, г. Минск",
            "Mr Price J. R., 14 Ashfield Lane, tel. +375 29 123-45-67",
            "Rossi L. 12/2024, L. 241/1990, S.r.l. «Marzo»",
            "ул. Лесная, д. 5, кв. 7; 1 850,00 руб., mail@example.org",
            "жены В. Липень 12 марта 2024 г. № 27/б",
        ];
        for sign in [
            "\u{2010}", "\u{2011}", "–", "—", "\u{a0}", "\u{202f}", "\u{200b}", "\u{ad}", "…", "№", "’", "\u{301}",
            "𝐀", "😀", "\n", "\n\n", "\n \n", "\t", "\t\n",
        ] {
            let spoiled = |line: &str| {
                let places = line.char_indices().map(|(i, _)| i).chain([line.len()]);
                places.map(|i| format!("{}{sign}{}", &line[..i], &line[i..])).collect::<Vec<_>>()
            };
            let all: Vec<String> = lines.iter().flat_map(|l| spoiled(l)).collect();
            let all: Vec<&str> = all.iter().map(String::as_str).collect();
            assert_eq!(shown(&all).len(), all.len(), "{sign:?}");
        }
    }

    /// Breaks inside a paragraph: a line or a page may begin with one, and two may follow each other.
    #[test]
    fn a_paragraph_may_begin_with_a_break_or_hold_an_empty_line() {
        for text in
            ["\nБухгалтер Ковалевич", "Договор\n\nКовалевич 17 203-45-67", "\n\nРогаль", "\n \n\tСтороны", "Да\n\n"]
        {
            assert_eq!(shown(&[text]).len(), 1, "{text:?}");
        }
    }

    #[test]
    fn two_initials_hide_an_ordinary_word() {
        assert_eq!(shown(&["Начальник отдела О. Т. Липень"]), ["Начальник отдела #"]);
        assert_eq!(shown(&["Начальник отдела _______ В.Р. МАЙ"]), ["Начальник отдела _______ #"]);
        assert_eq!(shown(&["Приказ подготовил Липень О. Т."]), ["Приказ подготовил #"]);
        assert_eq!(shown(&["The manager, J. R. Price"]), ["The manager, #"]);
        assert_eq!(shown(&["Липень О. Т. Согласовано"]), ["# Согласовано"]);
        assert_eq!(
            shown(&["Приказ подготовил Липень О. Т. Оплата произведена"]),
            ["Приказ подготовил # Оплата произведена"]
        );
    }

    /// What is no name beside a real one stays, without a question where it is an action or a post.
    #[test]
    fn words_beside_a_name_stay() {
        for line in [
            "Ковальчук О. Т. Согласовано",
            "Ковальчук О. Т. Директор",
            "Директор О. Т. Ковальчук",
            "Покупатель О. Т. Ковальчук",
            "Суддя О. Т. Ковальчук",
        ] {
            let word = line.split(' ').find(|w| w.chars().count() > 2 && *w != "Ковальчук").unwrap();
            assert_eq!(fate(&[line], word), Fate::Silent, "{line}");
        }
        for lines in [
            &["Уважаемые коллеги!", "Уважаемый Клиент!", "Dear Sir,", "Dear Customer,"][..],
            &["А. Оплата", "Б. Поставка", "В. Приложения"],
            &["A. Payments", "B. Delivery"],
            &["Витамин С. Цена указана за упаковку"],
            &["Section B. Payments are due monthly"],
            &["U.S. Treasury notes", "P.O. Box 12"],
            &["Подпись: Дата:"],
            &["Фамилия Имя Отчество"],
            &["Гражданин Республики Беларусь"],
            &["Фамилия: нет"],
            &["М.П. Выписана из больницы"],
        ] {
            assert_eq!(questions(lines), [""; 0], "{lines:?}");
            assert_eq!(shown(lines), lines, "{lines:?}");
        }
    }

    #[test]
    fn a_service_before_a_phone_is_no_question() {
        assert_eq!(questions(&["Телефон 55 04 19", "Приёмная 55 04 19", "Бухгалтерия 55 04 19"]), [""; 0]);
        // Inside a sentence nothing speaks for a person.
        assert_eq!(fate(&["Партия принята, Цвет 55 04 19 по каталогу"], "Цвет"), Fate::Silent);
    }

    /// The surname follows in other cases, the word and the month stay.
    #[test]
    fn an_ordinary_surname_is_found_again() {
        let lines = [
            "Начальник отдела О. Т. Липень",
            "Назначить на должность Липеня с понедельника",
            "Премию выдать Липеню и сообщить ему",
            "Отпуск за липень перенести, 12 липеня 2026 г. рабочий день",
        ];
        let out = shown(&lines);
        assert_eq!(out[1], "Назначить на должность # с понедельника");
        assert_eq!(out[2], "Премию выдать # и сообщить ему");
        assert_eq!(out[3], lines[3]);
        let out = shown(&["Начальнік аддзела О. Т. Ліпень", "Прэмію выдаць Ліпеню 5 Ліпеня 2026 года"]);
        assert_eq!(out[1], "Прэмію выдаць # 5 Ліпеня 2026 года");
        let out = shown(&["We met Mr March on 5 March 2026", "We told March about it"]);
        assert!(out[0].ends_with("on 5 March 2026") && !out[1].contains("March"), "{out:?}");
        // At the start of a sentence it may be the word.
        assert_eq!(questions(&["The manager, J. R. Price", "Price: 100"]), ["Price"]);
    }

    /// Real surnames that the lists or the shapes refuse, in every place of the table: NAMES=<folder with ru.txt …>.
    #[test]
    #[ignore = "a measurement: NAMES=<folder>"]
    fn measure_real_surnames() {
        let Ok(folder) = std::env::var("NAMES") else { return };
        for (language, _, places) in PEOPLE {
            let text = std::fs::read_to_string(format!("{folder}/{language}.txt")).unwrap();
            let refused: Vec<&str> = text.split_whitespace().filter(|w| is_common(w) || is_rubbish(w)).collect();
            let rubbish = refused.iter().filter(|w| !is_common(w)).count();
            println!(
                "{language}: {} surnames, {} refused ({rubbish} unreadable)",
                text.split_whitespace().count(),
                refused.len()
            );
            let step = refused.len().div_ceil(400).max(1);
            let tried: Vec<&&str> = refused.iter().step_by(step).collect();
            let mut silent = std::collections::BTreeMap::new();
            for place in places {
                let mut lost = Vec::new();
                for name in &tried {
                    let upper = name.to_uppercase();
                    let word = if place.contains("{U}") { upper.as_str() } else { name };
                    if fate(&[&place.replace("{U}", word).replace("{}", word)], word) == Fate::Silent {
                        lost.push(**name);
                        *silent.entry(**name).or_insert(0) += 1;
                    }
                }
                println!(
                    "  «{place}»: silent {} of {}: {}",
                    lost.len(),
                    tried.len(),
                    lost.iter().take(12).copied().collect::<Vec<_>>().join(" ")
                );
            }
            println!("  WORDS {silent:?}");
        }
    }
}
