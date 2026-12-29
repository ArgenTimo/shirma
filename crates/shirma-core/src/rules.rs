//! Поиск данных по правилам. Главное свойство: ни одна цифра не проходит незамеченной.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    Person,
    Org,
    Address,
    City,
    Position,
    Date,
    Amount,
    Account,
    DocNumber,
    Phone,
    Email,
    Url,
    Number,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub range: Range<usize>,
    pub kind: Kind,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("правило записано с ошибкой")
}

/// Корни названий месяцев на пяти языках. Длинные раньше коротких.
const MONTHS: &str = r"(?:январ|феврал|март|апрел|ма[йяе]|июн|июл|август|сентябр|октябр|ноябр|декабр|студзен|лют|сакавік|красавік|траўн|чэрвен|чэрвен|ліпен|жнів|верас|кастрычнік|лістапад|снежн|снежан|січ|берез|квіт|трав|черв|лип|серп|верес|жовт|листопад|груд|january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sept?|oct|nov|dec|gennaio|febbraio|marzo|aprile|maggio|giugno|luglio|agosto|settembre|ottobre|novembre|dicembre)\p{L}*\.?";

static RULES: LazyLock<Vec<(Kind, Regex)>> = LazyLock::new(|| {
    vec![
        (Kind::Email, re(r"[\p{L}\d._%+-]+@[\p{L}\d-]+(?:\.[\p{L}\d-]+)+")),
        (Kind::Url, re(r"(?i)\b(?:https?://|www\.)[^\s<>«»“”]+[^\s<>«»“”.,;:)]")),
        (Kind::Account, re(r"\b[A-Z]{2}\d{2}(?:[ \u{a0}]?[A-Z0-9]{4}){2,7}(?:[ \u{a0}]?[A-Z0-9]{1,3})?\b")),
        // BIC: восемь или одиннадцать знаков рядом с меткой, иначе это обычное слово заглавными.
        (Kind::Account, re(r"(?i)\b(?:BIC|SWIFT|БИК|БІК)(?:/SWIFT|/BIC)?[ :№-]*(?P<v>[A-Z0-9]{8,11})\b")),
        (
            Kind::Date,
            re(&format!(
                r"(?i)\b\d{{1,2}}(?:-?(?:го|st|nd|rd|th)|º|°)?[»”\x22]?\s+(?:of\s+)?{MONTHS}(?:,?\s+\d{{4}}(?:\s*(?:года|году|год|года|року|рік|г\.|р\.))?)?"
            )),
        ),
        (Kind::Date, re(&format!(r"(?i)\b{MONTHS}\s+\d{{1,2}}(?:st|nd|rd|th)?,?\s+\d{{4}}\b"))),
        (Kind::Date, re(&format!(r"(?i)\b{MONTHS}\s+\d{{4}}(?:\s*(?:года|году|год|року|г\.|р\.))?"))),
        (Kind::Date, re(r"\b(?:\d{1,2}[./-]\d{1,2}[./-](?:\d{4}|\d{2})|\d{4}-\d{2}-\d{2})\b")),
        (Kind::Phone, re(r"(?:\+|\b00)\d{1,3}(?:[ \u{a0}().-]*\d){6,13}\b")),
        (Kind::Phone, re(r"\b8[ \u{a0}-]?\(?\d{2,4}\)?(?:[ \u{a0}-]?\d){5,8}\b")),
        // Codice fiscale, личный номер РБ, паспорт из двух букв и цифр.
        (Kind::DocNumber, re(r"\b[A-Z]{6}\d{2}[A-Z]\d{2}[A-Z]\d{3}[A-Z]\b")),
        (Kind::DocNumber, re(r"\b\d{7}[A-ZА-Я]\d{3}[A-ZА-Я]{2}\d\b")),
        (Kind::DocNumber, re(r"\b[A-ZА-ЯІ]{2}[ \u{a0}№]{0,3}\d{6,7}\b")),
        (Kind::DocNumber, re(r"\b\d{2} ?\d{2} ?\d{6}\b")),
        (Kind::Amount, re(r"\b\d{1,3}(?:[ \u{a0}\u{202f}.,'’]\d{3})+(?:[.,]\d{1,2})?\b")),
        (Kind::Amount, re(r"\b\d+[.,]\d{2}\b")),
    ]
});

/// Любое слово с цифрой. Последний рубеж.
static ANY_DIGIT: LazyLock<Regex> = LazyLock::new(|| re(r"[\p{L}\d]*\d(?:[\p{L}\d]|[./\\:_-][\p{L}\d]|,\d)*"));

/// Организации с формой собственности или в кавычках и ведомства с названием места.
static ORGS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let forms =
        r"(?:ОАО|ООО|ЗАО|ПАО|АО|ОДО|ЧУП|ЧТУП|УП|РУП|КУП|ЧП|ТАА|ААТ|ЗАТ|ТДА|ПУП|РУП|КУП|АТ|ТОВ|ПАТ|ПрАТ|ПП|ДП|КП)";
    vec![
        re(&format!(r"\b(?:{forms}\s*)?[«“„\x22](?P<cap>[\p{{Lu}}\d][^«»“”„\x22\n]{{1,80}})[»”“\x22]")),
        re(
            r"\b\p{Lu}[\p{L}\d&.'’-]*(?:\s+(?:&|and|e|di|of|\p{Lu}[\p{L}\d&.'’-]*)){0,6},?\s+(?:Ltd|Limited|LLP|LLC|PLC|plc|Inc|Corp|GmbH|AG|S\.?\s?r\.?\s?l|S\.?\s?p\.?\s?A|S\.?n\.?c|S\.?a\.?s)\b\.?",
        ),
        re(
            r"(?:\p{Lu}\p{L}+(?:ск|цк)(?:ий|им|ого|ому|ом|ая|ой|ую|і|ага|аму|ім|ої|ій|ою)\s+)?(?:Р[ОУ]ВД|РАУС|ГРОВД|УВД|УМВД|ГУВД|МРЭО|ЗАГС|РВ\s+УМВС)(?:\s+\p{Lu}\p{L}+(?:ого|ага|аго)\s+(?:района|раёна|району))?(?:\s+(?:г|м)\.\s*\p{Lu}[\p{L}-]+)?",
        ),
    ]
});

static ADDRESSES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let name = r"(?:\d+-?[\p{L}]{0,3}\s+)?\p{Lu}[\p{L}’'.-]*(?:\s+\p{Lu}[\p{L}’'.-]*){0,3}";
    let slavic_tail = r"(?:,?\s*(?i:д|дом|буд|будинок|корп|корпус|к|кв|квартира|кватэра|оф|офис)\.?\s*\d+[\p{L}]?(?:/\d+)?|,\s*\d+[\p{L}]?(?:[-/]\d+)?)*";
    vec![
        re(&format!(
            r"\b(?i:ул|улица|улице|вул|вуліца|вуліцы|вулиця|вулиці|пр-т|просп|проспект|проспекте|праспект|пер|переулок|завулак|провулок|пл|площадь|плошча|площа|бул|бульвар|шоссе|шаша|наб|набережная|мкр|микрорайон)\.?\s*{name}{slavic_tail}"
        )),
        re(&format!(
            r"\b(?i:via|viale|piazza|piazzale|corso|largo|vicolo|strada|lungomare)\s+(?:(?:dei|degli|delle|della|dell['’]|del|di|da)\s*)?{name}(?:,?\s*(?:n\.\s*)?\d+[\p{{L}}]?(?:/[\p{{L}}\d]+)?)?"
        )),
        re(
            r"\b(?:(?i:flat|apt\.?|apartment|unit|suite)\s+\d+\w?,\s*)?\d+\w?\s+(?:\p{Lu}[\p{L}’'-]*\s+){1,4}(?:Street|St|Road|Rd|Avenue|Ave|Lane|Ln|Drive|Dr|Close|Court|Square|Way|Place|Terrace|Quay|Boulevard|Blvd)\b\.?",
        ),
    ]
});

pub fn addresses(text: &str) -> Vec<Range<usize>> {
    ADDRESSES.iter().flat_map(|r| r.find_iter(text).map(|m| m.range())).collect()
}

/// Числительные: be/ru/uk, en, it.
const NUMERAL: [&str; 3] = [
    r"(?:ноль|один|одна|одну|одного|одной|два|две|двух|три|трех|трёх|четыр|пят|шест|сем|восем|восьм|девят|десят|одиннадцат|двенадцат|\p{L}+надцат|двадцат|тридцат|сорок|девяност|сто|ста|двест|трист|\p{L}+сот|тысяч|миллион|адзін|адна|дзве|тры|чатыр|пяц|шэсц|сем|восем|дзевяц|дзесяц|\p{L}+наццац|дваццац|трыццац|саракав?|дзвесц|тысяч|мільён|одна|дві|чотир|п['’ʼ]ят|шіст|сім|вісім|вісьм|дев['’ʼ]ят|\p{L}+надцят|двадцят|тридцят|двіст|тисяч|мільйон)\p{L}*",
    r"(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|\w+teen|twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety|hundred|thousand|million)s?",
    r"(?:\p{L}*(?:mila|cento|venti|trenta|quaranta|cinquanta|sessanta|settanta|ottanta|novanta|milion[ei])\p{L}*)",
];

/// Числа прописью: не меньше двух числительных подряд («сто двадцать восемь»).
static NUMERALS: LazyLock<Regex> = LazyLock::new(|| {
    let [w, en, it] = NUMERAL;
    re(&format!(
        r"(?i)\b(?:{w}(?:\s+{w})+|{en}(?:[\s-]+(?:and\s+)?{en})+|{it}(?:\s*(?:e\s+)?{it})+|\p{{L}}+(?:mila|cento)\p{{L}}{{3,}})\b"
    ))
});

pub fn numerals(text: &str) -> Vec<Range<usize>> {
    // «Сто рублей»: одно числительное, но рядом деньги.
    static MONEY: LazyLock<Regex> = LazyLock::new(|| {
        let [w, en, it] = NUMERAL;
        re(&format!(
            r"(?i)\b(?P<v>{w}|{en}|{it}|mille|uno|due|tre|quattro|cinque|sei|sette|otto|nove|dieci|undici|\p{{L}}+dici|dicia\p{{L}}+)\s+(?:di\s+)?(?:белорусск\p{{L}}+\s+|беларуск\p{{L}}+\s+)?(?:руб|евро|еўра|євро|доллар|даляр|долар|грив|грыў|копе|злот|лей|лев|франк|фунт|юан|тенге|euro|pound|dollar|rubl|frank|franc|zlot|złot|lir|dollari|rubli|sterlin)"
        ))
    });
    let money = MONEY.captures_iter(text).filter_map(|c| c.name("v")).map(|m| m.range());
    NUMERALS.find_iter(text).map(|m| m.range()).chain(money).collect()
}

/// Даты прописью: «двадцать шестого апреля две тысячи двадцать четвёртого года».
pub fn written_dates(text: &str) -> Vec<Range<usize>> {
    static DATES: LazyLock<Regex> = LazyLock::new(|| {
        let [w, en, it] = NUMERAL;
        let day = format!(r"(?:{w}|(?:перв|втор|трет|четв[её]рт|перш|друг|трэц|чацв[её]рт)\p{{L}}*)");
        let en_day = r"(?:first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth|eleventh|twelfth|\w+teenth|twentieth|thirtieth|twenty|thirty)";
        let it_day = r"(?:primo|due|tre|quattro|cinque|sei|sette|otto|nove|dieci|\p{L}*dici|dicia\p{L}+|venti\p{L}*|trent\p{L}+)";
        let en_month = "(?:January|February|March|April|May|June|July|August|September|October|November|December)";
        let it_month =
            "(?:gennaio|febbraio|marzo|aprile|maggio|giugno|luglio|agosto|settembre|ottobre|novembre|dicembre)";
        re(&format!(
            r"(?i)\b(?:{day}(?:\s+{day})?\s+{MONTHS}(?:\s+{day})*|{en_month}\s+(?:the\s+)?{en_day}(?:[\s-]+{en_day})?(?:,?\s+{en}(?:[\s-]+(?:and\s+)?{en})*)?|{en_day}(?:[\s-]+{en_day})?\s+(?:day\s+)?(?:of\s+)?{en_month}(?:,?\s+(?:in\s+the\s+year\s+)?{en}(?:[\s-]+(?:and\s+)?{en})*)?|{it_day}\s+{it_month}(?:\s+(?:{it}|duemila\p{{L}}*))?)\b"
        ))
    });
    DATES.find_iter(text).map(|m| m.range()).collect()
}

/// Кандидаты в организации; роли в кавычках («Продавец») отсеивает вызывающий.
pub fn organisations(text: &str) -> Vec<Range<usize>> {
    ORGS.iter().flat_map(|r| r.find_iter(text).map(|m| m.range())).collect()
}

/// Нормативные акты: их номер и дата открыты и помогают переводу.
///
/// Вид акта должен быть однозначно государственным: «постановление» суда или пристава, «приказ» по
/// фирме сюда не попадают.
/// Чем ведают министерства: en, ru, be, uk, it.
const SUBJECTS: [&str; 5] = [
    r"(?:Tax(?:es|ation)|Duties|Finance|Justice|Health|Education|Labou?r|Defen[cs]e|Interior|Economy|Foreign|Internal|Social|Affairs|Protection|Policy|Transport|Agriculture|Culture|Trade|Industry|Communications?)",
    r"(?:налогам|сборам|финансов|юстиции|здравоохранения|образования|науки|труда|социальной|защиты|обороны|внутренних|иностранных|дел|экономики|транспорта|коммуникаций|связи|информатизации|культуры|сельского|хозяйства|продовольствия|торговли|промышленности|архитектуры|строительства|энергетики|спорта|туризма|природных|ресурсов|охраны|окружающей|среды|антимонопольного|регулирования)",
    r"(?:падатках|зборах|фінансаў|юстыцыі|аховы|здароўя|адукацыі|працы|сацыяльнай|абароны|унутраных|замежных|спраў|эканомікі|транспарту|камунікацый|сувязі|інфарматызацыі|культуры|сельскай|гаспадаркі|харчавання|гандлю|прамысловасці)",
    r"(?:фінансів|юстиції|охорони|здоров['’]я|освіти|науки|праці|соціальної|політики|оборони|внутрішніх|закордонних|справ|економіки|інфраструктури|культури|аграрної|енергетики|цифрової|трансформації)",
    r"(?:Finanze|Giustizia|Salute|Istruzione|Lavoro|Difesa|Interno|Economia|Affari|Esteri)",
];

/// «Companies Act 2006». Слова перед Act любые, поэтому среди них может оказаться и чужое имя.
static ACT: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(?:[A-Z][\p{L}’'()-]+\s+(?:(?:of|and|the|in|for)\s+)*){1,8}Act\s+\d{4}\b"));

pub fn acts(text: &str) -> Vec<Range<usize>> {
    ACT.find_iter(text).map(|m| m.range()).collect()
}

static LAWS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let num = r"(?:(?:№|N[o°.]?\.?|n\.|nr\.?)\s*\d[\p{L}\d/-]*)";
    let date =
        format!(r"(?:\d{{1,2}}[./]\d{{1,2}}[./]\d{{2,4}}|\d{{1,2}}\s+{MONTHS}\s+\d{{4}})(?:\s*(?:года|року|г\.|р\.))?");
    // Между видом акта и номером допускаются только слова о государстве: иначе под исключение попал
    // бы любой текст.
    let country = r"(?:\s+(?:Республик[иі]|Рэспублік[іа]|Беларусь|Российской|Федерации|РФ|РБ|України|Украины|Итальянской|Президента|Прэзідэнта|о|об|аб|про|и|і|та|в|у|\(|\)|браке|семье|шлюбе|сям'і|Гражданск\p{L}{2,3}|Трудов\p{L}{2,3}|Налогов\p{L}{2,3}))*";
    let ending = format!(
        r"\s*,?\s*(?:{num}(?:\s*[-,(]?\s*(?:от|dated|of|del|від|ад|з|dd\.?)?\s*{date})?|(?:от|dated|of|del|від|ад|dd\.?)\s*{date}(?:\s*,?\s*{num})?|{date}\s*,?\s*{num})"
    );
    let tail = format!(r"\b{country}{ending}");
    // Между органом и номером — только слова из списка. Любое другое слово обрывает исключение,
    // и номер скрывается: иначе открытым остался бы номер паспорта или договора из той же фразы.
    let [en, ru, be, uk, it] = SUBJECTS;
    let body = format!(
        r"(?:\s+(?:{ru}|{be}|{uk}|по|па|и|і|й|та|Республик[иі]|Рэспублік[іа]|Беларусь|Российской|Федерации|РФ|РБ|України|Украины|СССР|БССР|Суда|Верховного|Министров|Міністраў|Міністрів)){{0,12}}{ending}"
    );
    let latin_body = format!(
        r"(?:\s+(?:{en}|{it}|of|the|and|for|e|di|del|della|delle|degli|dei|Republic|Belarus|Russian|Federation|Ukraine|Italian|Italy|Ministers|Repubblica|Italiana)){{0,14}}{ending}"
    );
    let state = r"(?:Министерств\p{L}{1,2}|Министров|Правительств\p{L}{1,2}|Совет\p{L}{0,2}\s+Министров|Пленум\p{L}{0,2}|Верховн\p{L}{2,3}\s+Суд\p{L}{0,2}|Президент\p{L}{0,2}|Национальн\p{L}{2,3}\s+банк\p{L}{0,2}|Міністэрств\p{L}{1,2}|Савет\p{L}{0,2}\s+Міністраў|Міністерств\p{L}{1,2}|Кабінет\p{L}{0,2}\s+Міністрів|Ministry|Council\s+of\s+Ministers|Government|Ministero|Consiglio\s+dei\s+[Mm]inistri|КМУ|МНС|Минюст\p{L}{0,2}|Минфин\p{L}{0,2})\b";
    vec![
        re(&format!(
            r"\b(?:Закон(?:ом|а|у|е|і)?|Кодекс(?:ом|а|у|е)?|Указ(?:ом|а|у|е|і)?|Декрет(?:ом|а|у|е|і)?|Дэкрэт(?:ам|а|у|е)?){tail}"
        )),
        re(&format!(
            r"\b(?i:постановлени(?:е|я|ю|ем|и)|приказ(?:ом|а|у|е)?|пастанов(?:а|ы|е|ай|у)|загад(?:ам|а|у|зе)?|постанов(?:а|и|і|ою|у)|наказ(?:ом|у|і)?)\s+{state}{body}"
        )),
        re(&format!(
            r"\b(?i:enactment|resolution|decree|order|regulation|decreto)\s+(?:of\s+the\s+|of\s+|del\s+)?{state}{latin_body}"
        )),
        re(&format!(
            r"(?i)\b(?:legge(?:\s+regionale)?|decreto(?:\s+legislativo|\s+legge|-legge|\s+ministeriale|\s+del\s+presidente\s+della\s+repubblica)|d\.\s?lgs\.?|d\.\s?l\.|d\.\s?p\.\s?r\.|d\.\s?m\.|l\.)\s*(?:(?:{num}\s*(?:del|/)\s*(?:{date}|\d{{4}}))|(?:(?:del\s+)?{date}\s*,?\s*{num})|(?:n\.\s*)?\d{{1,4}}/\d{{4}})"
        )),
        ACT.clone(),
        re(
            r"\b(?:Regulation|Directive|Regolamento|Direttiva|Регламент|Директива)\s+\((?:EU|EC|EEC|UE|CE|ЕС|ЄС)\)\s*(?:No\.?\s*|n\.\s*|№\s*)?\d{2,4}/\d{1,4}\b",
        ),
    ]
});

/// Номера пунктов и ссылки на статьи.
static CLAUSE_START: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^\s*(?i:(?:статья|артыкул|стаття|article|articolo|art\.|section|clause|раздел|раздзел|розділ|пункт|п\.|§)\s*)?(?P<n>\d{1,2}(?:\.\d{1,2}){0,3})(?:[.)]|\s*[.)]?\s+\p{Lu}|\s*$)",
    )
});
static CLAUSE_REF: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:^|[^\p{L}])(?:ст|стать\p{L}*|статт\p{L}*|артыкул\p{L}*|п|пп|пункт\p{L}*|подпункт\p{L}*|articles?|articol[oi]|artt?|sections?|clauses?|paragraphs?|commi?a?|§)\.?\s*(?P<n>\d{1,4}(?:\.\d{1,3}){0,3}(?:\s*(?:,|и|та|і|and|e|-|–)\s*\d{1,4}(?:\.\d{1,3}){0,3})*)",
    )
});

/// Что внутри ссылки на закон можно не скрывать. Имена, счета и документы скрываются и там.
pub fn law_covers(kind: Kind) -> bool {
    matches!(kind, Kind::Date | Kind::Number | Kind::Amount)
}

/// Места, которые остаются как есть: ссылки на законы.
pub fn laws(text: &str) -> Vec<Range<usize>> {
    LAWS.iter().flat_map(|r| r.find_iter(text)).map(|m| m.range()).collect()
}

/// Только номера и даты законов: их не считаем утечкой, а слова вокруг проверяем как обычно.
pub fn law_numbers(text: &str) -> Vec<Range<usize>> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"\d[\p{L}\d./-]*"));
    let mut out: Vec<Range<usize>> = Vec::new();
    for law in laws(text) {
        let shift = |r: Range<usize>| law.start + r.start..law.start + r.end;
        let part = &text[law.clone()];
        let days = crate::lang::dates(part).into_iter().map(|d| d.range);
        for r in days.chain(NUMBER.find_iter(part).map(|m| m.range())).map(shift) {
            if !out.iter().any(|o| overlaps(o, &r)) {
                out.push(r);
            }
        }
    }
    out.sort_by_key(|r| r.start);
    out
}

/// Общеизвестное: страны и министерства. Скрывать нечего, а замена путает переводчика.
pub struct Public {
    pub range: Range<usize>,
    pub ministry: bool,
}

pub fn public(text: &str) -> Vec<Public> {
    static COUNTRY: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?x)\b(?:
            (?:Республик(?:а|и|е|у|ой)|Рэспублік(?:а|і|у|ай)|Республік(?:а|и|і|у|ою))\s+Беларусь
            |Беларус(?:ь|и|і|ью|сю)|Российск(?:ая|ой|ую)\s+Федераци(?:я|и|ю|ей)|Росси(?:я|и|ю|ей)
            |Украин(?:а|ы|е|у|ой)|Україн(?:а|и|і|у|ою)|Итали(?:я|и|ю|ей)|Італі(?:я|ї|ю|єю|і)
            |(?:the\s+)?Republic\s+of\s+Belarus|Belarus|(?:the\s+)?Russian\s+Federation|Ukraine|Italy|Italian\s+Republic
            |United\s+Kingdom|England\s+and\s+Wales|European\s+Union
            |Repubblica\s+(?:di\s+)?(?:Belarus|Bielorussia)|Bielorussia|Repubblica\s+Italiana|Italia|Ucraina|Federazione\s+Russa
        )\b")
    });
    // Только известные ведомства: «Ministry of Sound Ltd» — это уже фирма.
    static MINISTRY: LazyLock<Regex> = LazyLock::new(|| {
        let [en, ru, be, uk, it] = SUBJECTS;
        re(&format!(
            r"\b(?:Ministry\s+of\s+(?:the\s+)?{en}(?:\s+(?:and\s+)?{en})*|(?i:министерств)\p{{L}}*\s+(?:по\s+)?{ru}(?:\s+(?:и\s+)?{ru})*|(?i:міністэрств)\p{{L}}*\s+(?:па\s+)?{be}(?:\s+(?:і\s+)?{be})*|(?i:міністерств)\p{{L}}*\s+{uk}(?:\s+(?:та\s+|і\s+|й\s+)?{uk})*|Ministero\s+(?:della\s+|delle\s+|del\s+|degli\s+|dell['’])?{it}(?:\s+(?:e\s+(?:delle\s+)?)?{it})*)\b"
        ))
    });
    let countries = COUNTRY.find_iter(text).map(|m| Public { range: m.range(), ministry: false });
    countries.chain(MINISTRY.find_iter(text).map(|m| Public { range: m.range(), ministry: true })).collect()
}

fn structure(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    if let Some(c) = CLAUSE_START.captures(text) {
        let n = c.name("n").expect("группа есть в правиле").range();
        // Абзац или ячейка из одного числа — это данные, а не номер пункта.
        let rest = text[n.end..].trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ')'));
        if !rest.is_empty() {
            out.push(n);
        }
    }
    out.extend(CLAUSE_REF.captures_iter(text).filter_map(|c| c.name("n")).map(|m| m.range()));
    out
}

pub(crate) fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Находки в одном абзаце, по порядку и без пересечений.
pub fn find(text: &str) -> Vec<Finding> {
    let laws = laws(text);
    let mut out: Vec<Finding> = Vec::new();
    for (kind, rule) in RULES.iter() {
        for c in rule.captures_iter(text) {
            let range = c.name("v").or(c.get(0)).expect("совпадение есть").range();
            let in_law = law_covers(*kind) && laws.iter().any(|l| overlaps(l, &range));
            if !in_law && !out.iter().any(|f| overlaps(&f.range, &range)) {
                out.push(Finding { range, kind: *kind });
            }
        }
    }
    let structure = structure(text);
    for m in ANY_DIGIT.find_iter(text) {
        let range = m.range();
        // Номер пункта снимает только сеть безопасности и только целиком.
        let skip = structure.iter().any(|s| s.start <= range.start && range.end <= s.end)
            || laws.iter().any(|l| l.start <= range.start && range.end <= l.end);
        if skip {
            continue;
        }
        // Уже найденное не трогаем, но хвосты вокруг него закрываем.
        let mut pos = range.start;
        // Закон вычитаем из числа, а не пропускаем число целиком: «Закон № 14,40817».
        let known = out.iter().map(|f| f.range.clone()).chain(laws.iter().cloned());
        let mut inside: Vec<_> = known.filter(|r| overlaps(r, &range)).collect();
        inside.sort_by_key(|r| r.start);
        for r in inside.into_iter().chain(std::iter::once(range.end..range.end)) {
            if r.start > pos && text[pos..r.start].chars().any(char::is_alphanumeric) {
                out.push(Finding { range: pos..r.start, kind: Kind::Number });
            }
            pos = pos.max(r.end);
        }
    }
    out.sort_by_key(|f| f.range.start);
    out
}

/// Строка с номерами граф («1 2 3 … 9»): номера абзацев, которые не надо скрывать.
pub fn column_numbers(cells: &[(bool, &str)]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < cells.len() {
        let mut n = 0;
        while let Some((true, t)) = cells.get(i + n)
            && t.trim() == (n + 1).to_string()
        {
            n += 1;
        }
        if n >= 3 {
            out.extend(i..i + n);
        }
        i += n.max(1);
    }
    out
}
