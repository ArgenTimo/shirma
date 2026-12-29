//! Finds data by rules. The key property: not a single digit goes unnoticed.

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
    Regex::new(pattern).expect("the rule is written incorrectly")
}

/// Roots of month names in five languages. Longer ones before shorter ones.
const MONTHS: &str = r"(?:январ|феврал|март|апрел|ма[йяе]|июн|июл|август|сентябр|октябр|ноябр|декабр|студзен|лют|сакавік|красавік|траўн|чэрвен|чэрвен|ліпен|жнів|верас|кастрычнік|лістапад|снежн|снежан|січ|берез|квіт|трав|черв|лип|серп|верес|жовт|листопад|груд|january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sept?|oct|nov|dec|gennaio|febbraio|marzo|aprile|maggio|giugno|luglio|agosto|settembre|ottobre|novembre|dicembre)\p{L}*\.?";

static RULES: LazyLock<Vec<(Kind, Regex)>> = LazyLock::new(|| {
    vec![
        (Kind::Email, re(r"[\p{L}\d._%+-]+@[\p{L}\d-]+(?:\.[\p{L}\d-]+)+")),
        (Kind::Url, re(r"(?i)\b(?:https?://|www\.)[^\s<>«»“”]+[^\s<>«»“”.,;:)]")),
        // A site without «www»: only well-known endings, so that «д.Лида» or "e.g" is not a site.
        (
            Kind::Url,
            re(
                r"(?i)\b[\p{L}\d][\p{L}\d-]+(?:\.[\p{L}\d-]{2,})*\.(?:by|ru|ua|com|org|net|info|biz|eu|uk|it|бел|рф|укр)\b(?:/[^\s<>«»“”]*[^\s<>«»“”.,;:)])?",
            ),
        ),
        // The label decides: nine digits of a passport look like a phone.
        (
            Kind::DocNumber,
            re(
                r"(?i)\b(?:passport|паспорт|пашпарт|passaporto)\p{L}{0,3}(?:\s+(?:number|серия|серыя|серія|номер|нумар|numero))?[\s:]*(?:№|no\.?|n\.)?[\s:]*(?P<v>(?:\p{L}{2}[ \u{a0}]?)?\d{6,9})\b",
            ),
        ),
        // Ukrainian numbers without the country code: «067 000 88 03», «(0352) 00-04-17» (before dates, which look alike).
        (Kind::Phone, re(r"(?:(?:\+?\b38|\b8)[ \u{a0}-]?)?\b0\d{2}[ \u{a0}-]?\d{3}[ \u{a0}-]?\d{2}[ \u{a0}-]?\d{2}\b")),
        (
            Kind::Phone,
            re(r"(?:(?:\+?\b38|\b8)[ \u{a0}-]?)?\(0\d{2,4}\)[ \u{a0}]?\d{1,3}[ \u{a0}-]?\d{2}[ \u{a0}-]?\d{2}\b"),
        ),
        (Kind::Account, re(r"\b[A-Z]{2}\d{2}(?:[ \u{a0}]?[A-Z0-9]{4}){2,7}(?:[ \u{a0}]?[A-Z0-9]{1,3})?\b")),
        // BIC: eight or eleven characters next to a label; otherwise it is an ordinary word in capitals.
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
        (Kind::Phone, re(r"(?:\+\d{1,3}(?:[ \u{a0}().-]*\d){6,13}|\b00\d{1,3}(?:[ \u{a0}().-]*\d){8,13})\b")),
        // The leading 8 needs eleven digits or separators: nine digits in a row are not a phone.
        (
            Kind::Phone,
            re(
                r"\b8(?:\d{10}|(?:[ \u{a0}-]?\(\d{2,5}\)|[ \u{a0}-]\d{2,5})(?:[ \u{a0}-]?\d){5,8}|\d{2,4}[ \u{a0}-]\d{2,3}[ \u{a0}-]?\d{2}[ \u{a0}-]?\d{2})\b",
            ),
        ),
        // Codice fiscale, Belarusian personal number, a passport of two letters and digits.
        (Kind::DocNumber, re(r"\b[A-Z]{6}\d{2}[A-Z]\d{2}[A-Z]\d{3}[A-Z]\b")),
        (Kind::DocNumber, re(r"\b\d{7}[A-ZА-Я]\d{3}[A-ZА-Я]{2}\d\b")),
        // A series before the number: «серії І-ЖЛ № 582039».
        (
            Kind::DocNumber,
            re(
                r"(?i:сери[яию]|серы[яіюй]|сері[яїює])[ \u{a0}]+(?P<v>[\p{Lu}\d][\p{Lu}\d-]{0,6}[ \u{a0}]*(?:№|N)?[ \u{a0}]*\d{4,9})\b",
            ),
        ),
        (Kind::DocNumber, re(r"\b[A-ZА-ЯІ]{2}[ \u{a0}№]{0,3}\d{6,7}\b")),
        (Kind::DocNumber, re(r"\b[А-ЯІЇЄҐ]{3}[ \u{a0}]\d{6}\b")),
        // Number plates: «ВІ 6042 КЕ», «М 318 ОР 44».
        (Kind::DocNumber, re(r"\b[A-ZА-ЯІЇЄ]{2}[ \u{a0}]?\d{4}[ \u{a0}]?[A-ZА-ЯІЇЄ]{2}\b")),
        (Kind::DocNumber, re(r"\b[A-ZА-Я][ \u{a0}]\d{3}[ \u{a0}][A-ZА-Я]{2}[ \u{a0}]\d{2,3}\b")),
        (Kind::DocNumber, re(r"\b\d{2} ?\d{2} ?\d{6}\b")),
        (Kind::Amount, re(r"\b\d{1,3}(?:[ \u{a0}\u{202f}.,'’]\d{3})+(?:[.,]\d{1,2})?\b")),
        (Kind::Amount, re(r"\b\d+[.,]\d{2}\b")),
    ]
});

/// Any word with a digit. The last line of defence.
static ANY_DIGIT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?:\b\p{Lu}[\p{Lu}\d]{0,7}[-/])*[\p{L}\d]*\d(?:[\p{L}\d]|[./\\:_-][\p{L}\d]|,\d)*"));

/// Organisations with a legal form or in quotes, and agencies with a place name.
static ORGS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let forms =
        r"(?:ОАО|ООО|ЗАО|ПАО|АО|ОДО|ЧУП|ЧТУП|УП|РУП|КУП|ЧП|ТАА|ААТ|ЗАТ|ТДА|ПУП|РУП|КУП|АТ|ТОВ|ПАТ|ПрАТ|ПП|ДП|КП)";
    vec![
        re(&format!(r"\b(?:{forms}\s*)?[«“„\x22](?P<cap>[\p{{Lu}}\d][^«»“”„\x22\n]{{1,80}})[»”“\x22]")),
        re(
            r"\b\p{Lu}[\p{L}\d&.'’-]*(?:\s+(?:&|and|e|di|of|\p{Lu}[\p{L}\d&.'’-]*)){0,6},?\s+(?:Ltd|Limited|LLP|LLC|PLC|plc|Inc|Corp|GmbH|AG|S\.?\s?r\.?\s?l|S\.?\s?p\.?\s?A|S\.?n\.?c|S\.?a\.?s)\b\.?",
        ),
        re(r"\bСуд\p{L}{0,2}\s+\p{Lu}\p{L}+(?:ого|ага)\s+(?:района|раёна|району)(?:\s+(?:г|м)\.\s*\p{Lu}[\p{L}-]+)?"),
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

/// Numerals: be/ru/uk, en, it.
const NUMERAL: [&str; 3] = [
    r"(?:ноль|один|одна|одну|одного|одной|два|две|двух|три|трех|трёх|четыр|пят|шест|сем|восем|восьм|девят|десят|одиннадцат|двенадцат|\p{L}+надцат|двадцат|тридцат|сорок|девяност|сто|ста|двест|трист|\p{L}+сот|тысяч|миллион|адзін|адна|дзве|тры|чатыр|пяц|шэсц|сем|восем|дзевяц|дзесяц|\p{L}+наццац|дваццац|трыццац|саракав?|дзвесц|тысяч|мільён|одна|дві|чотир|п['’ʼ]ят|шіст|сім|вісім|вісьм|дев['’ʼ]ят|\p{L}+надцят|двадцят|тридцят|двіст|тисяч|мільйон)\p{L}*",
    r"(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|\w+teen|twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety|hundred|thousand|million)s?",
    r"(?:\p{L}*(?:mila|cento|venti|trenta|quaranta|cinquanta|sessanta|settanta|ottanta|novanta|milion[ei])\p{L}*)",
];

/// Numbers in words: at least two numerals in a row («сто двадцать восемь»).
static NUMERALS: LazyLock<Regex> = LazyLock::new(|| {
    let [w, en, it] = NUMERAL;
    re(&format!(
        r"(?i)\b(?:{w}(?:\s+{w})+|{en}(?:[\s-]+(?:and\s+)?{en})+|{it}(?:\s*(?:e\s+)?{it})+|\p{{L}}+(?:mila|cento)\p{{L}}{{3,}})\b"
    ))
});

pub fn numerals(text: &str) -> Vec<Range<usize>> {
    // «Сто рублей»: one numeral, but money is next to it.
    static MONEY: LazyLock<Regex> = LazyLock::new(|| {
        let [w, en, it] = NUMERAL;
        re(&format!(
            r"(?i)\b(?P<v>{w}|{en}|{it}|mille|uno|due|tre|quattro|cinque|sei|sette|otto|nove|dieci|undici|\p{{L}}+dici|dicia\p{{L}}+)\s+(?:di\s+)?(?:белорусск\p{{L}}+\s+|беларуск\p{{L}}+\s+)?(?:руб|евро|еўра|євро|доллар|даляр|долар|грив|грыў|копе|капе|копі|копій|злот|лей|лев|франк|фунт|юан|тенге|euro|pound|dollar|rubl|frank|franc|zlot|złot|lir|dollari|rubli|sterlin)"
        ))
    });
    let money = MONEY.captures_iter(text).filter_map(|c| c.name("v")).map(|m| m.range());
    NUMERALS.find_iter(text).map(|m| m.range()).chain(money).collect()
}

/// Dates in words: «двадцать шестого апреля две тысячи двадцать четвёртого года».
pub fn written_dates(text: &str) -> Vec<Range<usize>> {
    static DATES: LazyLock<Regex> = LazyLock::new(|| {
        let [w, en, it] = NUMERAL;
        let day = format!(
            r"(?:{w}|(?:перв|втор|трет|четв[её]рт|перш|друг|трэц|чацв[её]рт|седьм|сьом|шост|сём|пят|дзевят|дзесят|дзясят|\p{{L}}+наццат|дваццат|трыццат)\p{{L}}*)"
        );
        let en_day = r"(?:first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth|eleventh|twelfth|\w+teenth|twentieth|thirtieth|twenty|thirty)";
        let it_day = r"(?:primo|due|tre|quattro|cinque|sei|sette|otto|nove|dieci|\p{L}*dici|dicia\p{L}+|venti\p{L}*|trent\p{L}+)";
        let en_month = "(?:January|February|March|April|May|June|July|August|September|October|November|December)";
        let it_month =
            "(?:gennaio|febbraio|marzo|aprile|maggio|giugno|luglio|agosto|settembre|ottobre|novembre|dicembre)";
        re(&format!(
            r"(?i)\b(?:{day}(?:\s+{day})?\s+{MONTHS}(?:(?:\s+{day})+(?:\s+(?:года|году|год|року))?)?|{en_month}\s+(?:the\s+)?{en_day}(?:[\s-]+{en_day})?(?:,?\s+{en}(?:[\s-]+(?:and\s+)?{en})*)?|{en_day}(?:[\s-]+{en_day})?\s+(?:day\s+)?(?:of\s+)?{en_month}(?:,?\s+(?:in\s+the\s+year\s+)?{en}(?:[\s-]+(?:and\s+)?{en})*)?|{it_day}\s+{it_month}(?:\s+(?:{it}|duemila\p{{L}}*))?)\b"
        ))
    });
    DATES.find_iter(text).map(|m| m.range()).collect()
}

/// Posts that are hidden next to a name; elsewhere («назначается директор») they are ordinary words.
pub fn posts(text: &str) -> Vec<Range<usize>> {
    static POSTS: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b(?:(?:генеральн|главн|исполнительн|галоўн|головн|виконавч|комерційн|коммерческ|камерцыйн|старш|ведущ|вядуч|провідн)\p{L}{2,3}\s+)?(?:(?:директор|дырэктар|ректор|рэктар|декан|дэкан|бухгалт[еа]р|председател|начальни[кцч]|начальні[кцч]|старшын|заведующ|загадчы[кц]|завідувач|секретар|сакратар|адвокат|адвакат|инженер|інженер|інжынер|механик|механік|специалист|спеціаліст|спецыяліст|м(?:а|ай)стар|мастер|майст[еа]?р|менеджер|юрист|юрыст)\p{L}{0,3}(?:-\p{L}+)?(?:\s+(?:по\s+\p{Ll}+|па\s+\p{Ll}+|з\s+\p{Ll}+|суд\p{Ll}+\s+(?:заседания|пасяджэння|засідання)|склад[ау]|участка|дільниці|отдела|аддзела|відділу|отделения|аддзялення|відділення|филиала|філіяла|філії))?)\b|\b(?:(?:managing|finance|general|executive|sales|warehouse|office)\s+)?(?:director|manager|partner|supervisor|chairman|chairwoman)\b|\b(?:amministrat(?:ore|rice)(?:\s+(?:unic[oa]|delegat[oa]))?|direttor[ei](?:\s+generale)?|direttrice(?:\s+generale)?|presidente|rettore|rettrice)\b",
        )
    });
    POSTS.find_iter(text).map(|m| m.range()).collect()
}

/// People after a title: «sig. Rossi», "Mr Smith". The whole place and the name in it.
///
/// An English title is hidden with the name: the replacement keeps it and takes the gender from it.
pub fn titled(text: &str) -> Vec<(Range<usize>, Range<usize>)> {
    static TITLED: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?:(?P<en>(?:Mr|Mrs|Ms|Miss|Dr)\b\.?)|(?:[Ss]ig\.(?:\s?ra|na)?|[Ss]ignor[ae]?|[Dd]ott\.(?:\s?ssa)?|[Dd]ottor(?:e|essa)|[Aa]vv\.|[Ii]ng\.|[Gg]eom\.|[Rr]ag\.))[ \u{a0}]+(?P<name>(?:\p{Lu}\.[ \u{a0}]?){0,3}\p{Lu}[\p{L}'’-]*\p{Ll}(?:[ \u{a0}]+\p{Lu}[\p{L}'’-]*\p{L}){0,3})",
        )
    });
    let place = |c: regex::Captures| {
        let name = c.name("name").expect("the group is in the rule").range();
        (c.name("en").map_or(name.start, |t| t.start())..name.end, name)
    };
    TITLED.captures_iter(text).map(place).collect()
}

/// Candidates for organisations; the caller filters out roles in quotes («Продавец»).
pub fn organisations(text: &str) -> Vec<Range<usize>> {
    ORGS.iter().flat_map(|r| r.find_iter(text).map(|m| m.range())).collect()
}

/// A surname with two initials: «Жабриков Н.С.», «О. М. Жовтобрюх». `is_name` rejects roles and ordinary words.
///
/// With possible names on both sides («Директор О. М. Жовтобрюх») both are taken: it is unknown which one is the name.
pub fn initialled(text: &str, is_name: impl Fn(&str) -> bool) -> Vec<Range<usize>> {
    static INITIALS: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?:(?P<before>\p{Lu}[\p{L}’'ʼ]+(?:-\p{Lu}[\p{L}’'ʼ]+)?)[ \u{a0}]+|\b)(?P<two>[А-ЯЁІЇЄҐЎ]\.[ \u{a0}]?[А-ЯЁІЇЄҐЎ]\.|[A-Z]\.[ \u{a0}][A-Z]\.)(?:[ \u{a0}]?(?P<after>\p{Lu}[\p{L}’'ʼ]+(?:-\p{Lu}[\p{L}’'ʼ]+)?))?",
        )
    });
    INITIALS
        .captures_iter(text)
        .filter_map(|c| {
            let two = c.name("two")?.range();
            let side = |n| c.name(n).filter(|m| is_name(m.as_str())).map(|m| m.range());
            let (before, after) = (side("before"), side("after"));
            (before.is_some() || after.is_some())
                .then(|| before.map_or(two.start, |r| r.start)..after.map_or(two.end, |r| r.end))
        })
        .collect()
}

/// Places named by their kind: «г. Старая Крушня», «Костромская обл.».
pub fn places(text: &str) -> Vec<Range<usize>> {
    static TOWN: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?:г|гор|м|аг|пос|дер|смт|с)\.[ \u{a0}]*(?P<v>\p{Lu}\p{L}+(?:-\p{L}+)*(?:[ \u{a0}]\p{Lu}\p{Ll}{2,}(?:-\p{L}+)*)?)",
        )
    });
    static REGION: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?P<v>\p{Lu}\p{L}+(?:ск|цк|ськ|цьк|зьк)(?:ая|ой|ую|ий|ого|ому|ом|а|ої|ій|у|ою|ай|аю|і|ага|аму|ім))[ \u{a0}]+(?:обл\b|област|вобласц|район|раён|р-н)",
        )
    });
    // «2016 г. Иванов», «54 кв. м. Цена»: a year and metres are not towns.
    let unit = |at: usize| {
        let before = text[..at].trim_end();
        before.ends_with(|c: char| c.is_ascii_digit()) || before.ends_with("кв.") || before.ends_with("куб.")
    };
    let towns = TOWN.captures_iter(text).filter(|c| !unit(c.get(0).map_or(0, |m| m.start())));
    towns.chain(REGION.captures_iter(text)).filter_map(|c| c.name("v")).map(|m| m.range()).collect()
}

/// Names in quotation marks after an ordinary word: «у цэнтры «Зёлкавы Гай»». Defined terms («далее «Заёмщик»») and
/// titles of laws are left out.
pub fn quoted(text: &str) -> Vec<Range<usize>> {
    static QUOTED: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?P<before>\p{Ll}{3,})[ \u{a0}]+(?P<v>[«“„\x22]\p{Lu}[^«»“”„\x22\n]{2,80}[»”“\x22])"));
    static TERM: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^(?:дальн\p{L}+|далей\p{L}*|далее|далі|надалі|имену\p{L}+|назыв\p{L}+|назв\p{L}+|named|called|the|seguito|denominat\p{L}|закон\p{L}*|раздел\p{L}*|пункт\p{L}*|тэме|тему|теме|слов\p{L}*)$",
        )
    });
    QUOTED
        .captures_iter(text)
        .filter(|c| !TERM.is_match(&c["before"]))
        .filter_map(|c| c.name("v"))
        .filter(|m| {
            !["О ", "Об ", "Про ", "Аб "]
                .iter()
                .any(|t| m.as_str().trim_start_matches(['«', '“', '„', '"']).starts_with(t))
        })
        .map(|m| m.range())
        .collect()
}

/// Legal acts: their number and date are public and help the translation.
///
/// The kind of act must be clearly a state one: a «постановление» of a court or bailiff, or a company
/// «приказ» does not belong here.
/// What ministries are in charge of: en, ru, be, uk, it.
const SUBJECTS: [&str; 5] = [
    r"(?:Tax(?:es|ation)|Duties|Finance|Justice|Health|Education|Labou?r|Defen[cs]e|Interior|Economy|Foreign|Internal|Social|Affairs|Protection|Policy|Transport|Agriculture|Culture|Trade|Industry|Communications?)",
    r"(?:налогам|сборам|финансов|юстиции|здравоохранения|образования|науки|труда|социальной|защиты|обороны|внутренних|иностранных|дел|экономики|транспорта|коммуникаций|связи|информатизации|культуры|сельского|хозяйства|продовольствия|торговли|промышленности|архитектуры|строительства|энергетики|спорта|туризма|природных|ресурсов|охраны|окружающей|среды|антимонопольного|регулирования)",
    r"(?:падатках|зборах|фінансаў|юстыцыі|аховы|здароўя|адукацыі|працы|сацыяльнай|абароны|унутраных|замежных|спраў|эканомікі|транспарту|камунікацый|сувязі|інфарматызацыі|культуры|сельскай|гаспадаркі|харчавання|гандлю|прамысловасці)",
    r"(?:фінансів|юстиції|охорони|здоров['’]я|освіти|науки|праці|соціальної|політики|оборони|внутрішніх|закордонних|справ|економіки|інфраструктури|культури|аграрної|енергетики|цифрової|трансформації)",
    r"(?:Finanze|Giustizia|Salute|Istruzione|Lavoro|Difesa|Interno|Economia|Affari|Esteri)",
];

/// "Companies Act 2006". Any words may precede Act, so someone's name may be among them.
static ACT: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(?:[A-Z][\p{L}’'()-]+\s+(?:(?:of|and|the|in|for)\s+)*){1,8}Act\s+\d{4}\b"));

pub fn acts(text: &str) -> Vec<Range<usize>> {
    ACT.find_iter(text).map(|m| m.range()).collect()
}

static LAWS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let num = r"(?:(?:№|N[o°.]?\.?|n\.|nr\.?)\s*\d[\p{L}\d/-]*)";
    let date = format!(
        r"(?:\d{{1,2}}[./]\d{{1,2}}[./]\d{{2,4}}|\d{{1,2}}\s+(?i:{MONTHS})\s+\d{{4}})(?:\s*(?:года|року|г\.|р\.))?"
    );
    // Only words about the state are allowed between the kind of act and the number: otherwise any text
    // would fall under the exception.
    let country = r"(?:\s+(?:Республик[иі]|Рэспублік[іа]|Беларусь|Российской|Федерации|РФ|РБ|України|Украины|Итальянской|Президента|Прэзідэнта|о|об|аб|про|и|і|та|в|у|\(|\)|браке|семье|шлюбе|сям'і|Гражданск\p{L}{2,3}|Трудов\p{L}{2,3}|Налогов\p{L}{2,3}|\([Чч]аст\p{L}{1,3}\s+\p{L}{4,9}\)))*";
    // The title of the law in quotation marks: «Про дорожній рух».
    let title = r"(?:\s+[«“„\x22](?:О|Об|Про|Аб|On)\s[^«»“”„\x22\n\d]{3,200}[»”“\x22])?";
    let ending = format!(
        r"\s*,?\s*(?:{num}(?:\s*[-,(]?\s*(?:от|dated|of|del|від|ад|з|dd\.?)?\s*{date})?|(?:от|dated|of|del|від|ад|dd\.?)\s*{date}(?:\s*,?\s*{num})?|{date}\s*,?\s*{num})"
    );
    let tail = format!(r"\b{country}{title}{ending}");
    // Only words from the list may stand between the body and the number. Any other word ends the exception
    // and the number is hidden: otherwise a passport or contract number from the same phrase would stay visible.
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
            r"\b(?:(?:Федеральн\p{{L}}{{2,3}}\s+з|З)акон(?:ом|ам|а|у|е|і|ы|и)?|[Кк]од[еэ]кс(?:ом|ам|а|у|е|і)?|Указ(?:ом|ам|а|у|е|і)?|Декрет(?:ом|а|у|е|і)?|Дэкрэт(?:ам|а|у|е)?){tail}"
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
        re(&format!(r"{}(?:\s+\(c\.\s*\d+\))?(?:\s+(?:of|dated)\s+{date})?", ACT.as_str())),
        re(&format!(
            r"\b(?:Regulation|Directive|Regolamento|Direttiva|Регламент|Директива)\s+\((?:EU|EC|EEC|UE|CE|ЕС|ЄС)\)\s*(?:No\.?\s*|n\.\s*|№\s*)?\d{{2,4}}/\d{{1,4}}\b(?:\s+(?:del|of|от|від|ад)\s+{date})?"
        )),
    ]
});

/// Clause numbers and references to articles.
static CLAUSE_START: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^\s*(?i:(?:статья|артыкул|стаття|article|articolo|art\.|section|clause|раздел|раздзел|розділ|пункт|п\.|§)\s*)?(?P<n>\d{1,2}(?:\.\d{1,2}){0,3})(?:[.)]|\s*[.)]?\s+\p{Lu}|\s*$)",
    )
});
static CLAUSE_REF: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:^|[^\p{L}])(?:ст|статей|стать\p{L}*|статт\p{L}*|арт|артыкул\p{L}*|п|пп|пункт\p{L}*|подпункт\p{L}*|articles?|articol[oi]|artt?|sections?|clauses?|paragraphs?|commi?a?|§)\.?\s*(?P<n>\d{1,4}(?:\.\d{1,3}){0,3}(?:\s*(?:,|и|та|і|and|e|-|–)\s*\d{1,4}(?:\.\d{1,3}){0,3})*)",
    )
});

/// What may stay visible inside a reference to a law. Names, accounts and documents are hidden there too.
pub fn law_covers(kind: Kind) -> bool {
    matches!(kind, Kind::Date | Kind::Number | Kind::Amount)
}

/// Places that stay as they are: references to laws.
pub fn laws(text: &str) -> Vec<Range<usize>> {
    LAWS.iter()
        .flat_map(|r| r.find_iter(text))
        .filter(|m| !m.as_str().starts_with(['l', 'L']) || !is_not_legge(&text[..m.start()], m.as_str()))
        .map(|m| m.range())
        .collect()
}

/// «L. 241/1990» is a law, but the same letter ends «S.r.l. 1234/2024» and stands for a name in «Rossi L. 12/2024».
fn is_not_legge(before: &str, found: &str) -> bool {
    if !found[1..].starts_with('.') {
        return false;
    }
    let word = before.trim_end().rsplit(char::is_whitespace).next().unwrap_or("");
    let article = word.to_lowercase().starts_with("art");
    before.ends_with(|c: char| !c.is_whitespace() && c != '(')
        || word.trim_end_matches('.').eq_ignore_ascii_case("r")
        || !article
            && word.chars().next().is_some_and(char::is_uppercase)
            && !word.ends_with([',', ';', ':'])
            && !["Vista", "Della", "La", "Ex", "Dalla", "Alla", "Con"].contains(&word)
}

/// Only numbers and dates of laws: they do not count as a leak, but the words around them are checked as usual.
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

/// Common knowledge: countries and ministries. There is nothing to hide, and a replacement confuses the translator.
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
            |РЕСПУБЛИК[АИЕУ]\s+БЕЛАРУСЬ|РЭСПУБЛІК[АІУ]\s+БЕЛАРУСЬ|БЕЛАРУСЬ|УКРАЇН[АИІУ]|УКРАИН[АЫЕУ]|РОССИЙСК(?:АЯ|ОЙ)\s+ФЕДЕРАЦИ[ЯИ]
            |REPUBLIC\s+OF\s+BELARUS|UKRAINE|REPUBBLICA\s+ITALIANA
            |United\s+Kingdom|England\s+and\s+Wales|European\s+Union
            |Repubblica\s+(?:di\s+)?(?:Belarus|Bielorussia)|Bielorussia|Repubblica\s+Italiana|Italia|Ucraina|Federazione\s+Russa
        )\b")
    });
    // Only known agencies: "Ministry of Sound Ltd" is already a company.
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
        let n = c.name("n").expect("the group is in the rule").range();
        // A paragraph or cell with a single number is data, not a clause number.
        let rest = text[n.end..].trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ')'));
        if !rest.is_empty() {
            out.push(n);
        }
    }
    out.extend(CLAUSE_REF.captures_iter(text).filter_map(|c| c.name("n")).map(|m| articles(text, m.range())));
    out
}

/// «ст. 36, 92 Кодекса» are two articles, but in «ст. 5, 1870 рублей» the last number is an amount.
///
/// After a list only words that may follow an article are allowed; before any other word the last number is hidden.
fn articles(text: &str, list: Range<usize>) -> Range<usize> {
    static NEXT: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^\s*(?:$|[.,;:)\]»”/]|(?i:настоящ|данн|этого|указан|договор|соглашен|контракт|закон|кодекс|кодэкс|устав|положен|инструкц|правил|приложен|гражданск|трудов|налогов|семейн|уголовн|процессуальн|конституц|гэтага|дагавор|пагаднен|статут|грамадзянск|працоўн|цього|статут|цивільн|кримінальн|сімейн|господарськ|податков|трудов|конституці|of|to|in|above|hereof|del|dell|dello|della|c\.|cod|ст|ч|п|и|та|і|или|або|або|and|or|e|ed)(?:\p{L}|\b)|(?:Код[еэ]кс|Жил|Жыл|Земельн|Зямельн|Господарськ|Сімейн|Шлюбн|ГК|ТК|НК|УК|ГПК|УПК|ХПК|КоБС|КоАП|СК|КК|ЦК|ЦПК|КПК|КЗпП|ГК|КАС|АПК|ЖК|ЗК|РБ|РФ|Закон|Кодекс|Конституц|Гражданск|Трудов|Налогов|Семейн|Уголовн|Цивільн|Грамадзянск|Працоўн|Act|Law)\p{L}*)",
        )
    });
    static LAST: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\s*(?:,|и|та|і|and|e|-|–)\s*[\d.]+$"));
    match LAST.find(&text[list.clone()]) {
        Some(last) if !NEXT.is_match(&text[list.end..]) => list.start..list.start + last.start(),
        _ => list,
    }
}

pub(crate) fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Findings in one paragraph, in order and without overlaps.
pub fn find(text: &str) -> Vec<Finding> {
    let laws = laws(text);
    let mut out: Vec<Finding> = Vec::new();
    for (kind, rule) in RULES.iter() {
        for c in rule.captures_iter(text) {
            let range = c.name("v").or(c.get(0)).expect("there is a match").range();
            let in_law = law_covers(*kind) && laws.iter().any(|l| overlaps(l, &range));
            if !in_law && !out.iter().any(|f| overlaps(&f.range, &range)) {
                out.push(Finding { range, kind: *kind });
            }
        }
    }
    let structure = structure(text);
    for m in ANY_DIGIT.find_iter(text) {
        let range = m.range();
        // Only the safety net lets a clause number go, and only as a whole.
        let skip = structure.iter().any(|s| s.start <= range.start && range.end <= s.end)
            || laws.iter().any(|l| l.start <= range.start && range.end <= l.end);
        if skip {
            continue;
        }
        // What is already found is left alone, but the tails around it are covered.
        let mut pos = range.start;
        // The law is subtracted from the number instead of skipping the whole number: «Закон № 14,40817».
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
    // A raised digit next to a number may be its own digit that was read wrongly.
    let raised = |c: char| crate::ocr::plain_digit(c).is_some();
    let mut free = 0;
    for f in out.iter_mut().filter(|f| text[f.range.clone()].contains(|c: char| c.is_ascii_digit())) {
        f.range.start = text[..f.range.start].trim_end_matches(raised).len().max(free.min(f.range.start));
        f.range.end = text.len() - text[f.range.end..].trim_start_matches(raised).len();
        free = f.range.end;
    }
    out
}

/// A row of column numbers ("1 2 3 … 9"): indexes of paragraphs that need not be hidden.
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
