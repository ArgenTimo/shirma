//! Finds data by rules. Every digit gets a kind: what identifies somebody is told from ordinary numbers and dates by
//! its shape and by the words around it.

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
    /// The date of somebody's birth or death.
    Birth,
}

impl Kind {
    /// In the order a person sees them.
    pub const ALL: [Kind; 15] = [
        Kind::Person,
        Kind::Birth,
        Kind::Address,
        Kind::City,
        Kind::Org,
        Kind::DocNumber,
        Kind::Account,
        Kind::Phone,
        Kind::Email,
        Kind::Url,
        Kind::Amount,
        Kind::Other,
        Kind::Position,
        Kind::Date,
        Kind::Number,
    ];

    /// What tells a stranger who the document is about. The rest stays readable: it names nobody, and without it the
    /// translation loses its meaning.
    pub fn hidden_by_default(self) -> bool {
        !matches!(self, Kind::Position | Kind::Date | Kind::Number)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub range: Range<usize>,
    pub kind: Kind,
    /// Other kinds found in the same place before the findings were merged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Kind>,
}

impl Finding {
    pub fn new(range: Range<usize>, kind: Kind) -> Finding {
        Finding { range, kind, also: Vec::new() }
    }

    /// A place found as two kinds opens only when both are switched off.
    pub fn is_on(&self, on: impl Fn(Kind) -> bool) -> bool {
        on(self.kind) || self.also.iter().any(|k| on(*k))
    }

    /// Remembers the kinds of a finding that this one swallows.
    pub fn takes(&mut self, other: &Finding) {
        for kind in std::iter::once(other.kind).chain(other.also.iter().copied()) {
            if kind != self.kind && !self.also.contains(&kind) {
                self.also.push(kind);
            }
        }
    }

    /// The place gets another kind; the old one still protects it.
    pub fn becomes(&mut self, kind: Kind) {
        let old = std::mem::replace(&mut self.kind, kind);
        self.also.retain(|k| *k != kind);
        self.takes(&Finding::new(self.range.clone(), old));
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the rule is written incorrectly")
}

/// Roots of month names in five languages. Longer ones before shorter ones.
const MONTHS: &str = r"(?:январ|феврал|март|апрел|ма[йяе]|июн|июл|август|сентябр|октябр|ноябр|декабр|студзен|лют|сакавік|красавік|траўн|чэрвен|чэрвен|ліпен|жнів|верас|кастрычнік|лістапад|снежн|снежан|січ|берез|квіт|трав|черв|лип|серп|верес|жовт|листопад|груд|january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sept?|oct|nov|dec|gennaio|febbraio|marzo|aprile|maggio|giugno|luglio|agosto|settembre|ottobre|novembre|dicembre)\p{L}*\.?";

/// The first rule for numbers known only by their label. Sums of money go before it.
const SUMS_BEFORE: &str = "(?:№№";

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
        // Addresses of computers.
        (Kind::DocNumber, re(r"\b(?:\d{1,3}\.){3}\d{1,3}\b")),
        (Kind::DocNumber, re(r"\b[0-9A-Fa-f]{2}(?:[:-][0-9A-Fa-f]{2}){5}\b")),
        (Kind::DocNumber, re(r"\b[0-9a-f]{1,4}(?::[0-9a-f]{0,4}){2,7}::?[0-9a-f]{1,4}\b")),
        (Kind::Account, re(r"\b[A-Z]{2}\d{2}(?:[ \u{a0}]?[A-Z0-9]{4}){2,7}(?:[ \u{a0}]?[A-Z0-9]{1,3})?\b")),
        // The groups of an IBAN on paper are often uneven: "IT 00 K 01234 …".
        (
            Kind::Account,
            re(
                r"\bIBAN[ \u{a0}:№.]*(?P<v>[A-Z][A-Z1l][ \u{a0}]?\d{2}(?:[ \u{a0}]?[A-Z]{1,4})?(?:[ \u{a0}]?\d{2,24}){1,8})\b",
            ),
        ),
        (Kind::Account, re(r"\bIT[ \u{a0}]?\d{2}[ \u{a0}]?[A-Z][ \u{a0}]?\d{5}[ \u{a0}]?\d{5}[ \u{a0}]?[A-Z\d]{12}\b")),
        // A National Insurance number.
        (Kind::DocNumber, re(r"\b[A-Z]{2}[ \u{a0}]?\d{2}[ \u{a0}]?\d{2}[ \u{a0}]?\d{2}[ \u{a0}]?[A-D]\b")),
        // Cards, before phones and sums.
        (Kind::Account, re(r"\b\d{4}(?:[ \u{a0}-]\d{4}){3}\b")),
        (Kind::Account, re(r"(?i)\bsort\s+code\W{0,3}(?P<v>\d{2}-\d{2}-\d{2})\b")),
        (Kind::DocNumber, re(r"\b\d{3}-\d{2}-\d{4}\b")),
        (Kind::DocNumber, re(r"\b\d{3}-\d{3}-\d{3}[ \u{a0}-]\d{2}\b")),
        // The label decides: nine digits of a passport look like a phone.
        (
            Kind::DocNumber,
            re(
                r"(?i)\b(?:passport|паспорт|пашпарт|passaporto)\p{L}{0,3}(?:\s+(?:number|серия|серыя|серія|номер|нумар|numero))?[\s:]*(?:№|no\.?|n\.)?[\s:]*(?P<v>(?:\p{L}{2}[ \u{a0}]?)?\d{6,9})\b",
            ),
        ),
        (
            Kind::Phone,
            re(
                r"(?:\+\d{1,3}(?:(?:[ \u{a0}./-]|[ \u{a0}]?\(|\)[ \u{a0}-]?|[ \u{a0}]-[ \u{a0}])?\d){6,13}|\b00\d{1,3}(?:(?:[ \u{a0}./-]|[ \u{a0}]?\(|\)[ \u{a0}-]?|[ \u{a0}]-[ \u{a0}])?\d){8,13})\b",
            ),
        ),
        // Ukrainian numbers without the country code: «067 000 88 03», «(0352) 00-04-17» (before dates, which look alike).
        (Kind::Phone, re(r"(?:(?:\+?\b38|\b8)[ \u{a0}-]?)?\b0\d{2}[ \u{a0}-]?\d{3}[ \u{a0}-]?\d{2}[ \u{a0}-]?\d{2}\b")),
        (
            Kind::Phone,
            re(r"(?:(?:\+?\b38|\b8)[ \u{a0}-]?)?\(0\d{2,4}\)[ \u{a0}]?\d{1,3}[ \u{a0}-]?\d{2}[ \u{a0}-]?\d{2}\b"),
        ),
        // BIC: eight or eleven characters next to a label; otherwise it is an ordinary word in capitals.
        (Kind::Account, re(r"(?i)\b(?:BIC|SWIFT|БИК|БІК)(?:/SWIFT|/BIC)?[ :№-]*(?P<v>[A-Z0-9]{8,11})\b")),
        (
            Kind::Phone,
            re(
                r"(?i)\b(?:тел|факс|моб|phone|tel|fax|mobile|cell|cellulare|fisso)\p{L}*[^\d\n+(]{0,20}(?P<v>\+?\(?\d(?:(?:[ \u{a0}./-]|[ \u{a0}]?\(|\)[ \u{a0}-]?|[ \u{a0}]-[ \u{a0}])?\d){4,13})",
            ),
        ),
        (Kind::Phone, re(r"(?:\+?1[ -])?(?:\(\d{3}\) ?|\b\d{3}-)\d{3}-\d{4}\b")),
        (Kind::Phone, re(r"\b0\d{2,4}[ \u{a0}]\d{3,4}[ \u{a0}]\d{3,4}\b")),
        (Kind::Phone, re(r"\b0\d{4}[ \u{a0}]\d{6}\b")),
        // «доб. 4417», "ext. 204".
        (Kind::Phone, re(r"(?i)\b(?:доб|вн|внутр|ext)\.?[ \u{a0}]*(?P<v>\d{2,5})\b")),
        // The date on a card and the end of its number.
        (
            Kind::Account,
            re(
                r"(?i)\b(?:expir\p{L}*|exp\.?|valid\p{L}*(?:[ ](?:thru|until|to))?|срок(?:[ ]действия)?|строк(?:[ ]дії)?|тэрмін(?:[ ]дзеяння)?|действ\p{L}+[ ]до|scadenza)[ \u{a0}:]*(?P<v>(?:0[1-9]|1[0-2])/\d{2})\b",
            ),
        ),
        (
            Kind::Account,
            re(
                r"(?i)(?:last[ ]four[ ]digits|последни\p{L}+[ ](?:четыр\p{L}+|4)[ ]цифр\p{L}*|останн\p{L}+[ ](?:чотир\p{L}+|4)[ ]цифр\p{L}*|\bending[ ](?:in|with)|[*•xх]{2,})[^\d\n]{0,40}(?P<v>\d{4})\b",
            ),
        ),
        (
            Kind::Date,
            re(&format!(
                r"(?i)\b\d{{1,2}}(?:-?(?:го|st|nd|rd|th)|º|°)?[»”\x22]?\s+(?:of\s+)?{MONTHS}(?:,?\s+\d{{4}}(?:\s*(?:года|году|год|года|року|рік|г\.|р\.))?)?"
            )),
        ),
        (Kind::Date, re(&format!(r"(?i)\b{MONTHS}\s+\d{{1,2}}(?:st|nd|rd|th)?,?\s+\d{{4}}\b"))),
        (Kind::Date, re(&format!(r"(?i)\b{MONTHS}\s+\d{{4}}(?:\s*(?:года|году|год|року|г\.|р\.))?"))),
        (Kind::Date, re(r"\b(?:\d{1,2}[./-]\d{1,2}[./-](?:\d{4}|\d{2})|\d{4}-\d{2}-\d{2})\b")),
        // «Мороз 55 04 19»: who prepared a letter and how to call them.
        (Kind::Phone, re(r"\p{Lu}\p{Ll}{2,}[ \u{a0}]+(?P<v>[1-9]\d{1,2}[ \u{a0}]\d{2}[ \u{a0}]\d{2})\b")),
        // The leading 8 needs eleven digits or separators: nine digits in a row are not a phone.
        (
            Kind::Phone,
            re(
                r"\b8(?:\d{10}|(?:[ \u{a0}-]?\(\d{2,5}\)|[ \u{a0}-]\d{2,5})(?:[ \u{a0}-]?\d){5,8}|\d{2,4}[ \u{a0}-](?:\d{2,3}[ \u{a0}-]\d{2}[ \u{a0}-]\d{2}|\d{6,7}))\b",
            ),
        ),
        // After the long forms: the end of «8-912-000-14-06» is not a phone of its own.
        (Kind::Phone, re(r"\b[1-9]\d{1,2}-\d{2}-\d{2}\b")),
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
        // «M22 № 047193», «I-ГС № 0418826», «А № 2280417».
        (Kind::DocNumber, re(r"\b(?:[IVXІХ]{1,4}-)?\p{Lu}{1,2}\d{0,3}[ \u{a0}]?№[ \u{a0}]?\d{5,9}\b")),
        (Kind::DocNumber, re(r"\b\d{2}[ \u{a0}]\p{Lu}{2}[ \u{a0}]\d{6,7}\b")),
        (Kind::DocNumber, re(r"\b[A-ZА-ЯІ]{2}[ \u{a0}№]{0,3}\d{6,7}\b")),
        (Kind::DocNumber, re(r"\b[А-ЯІЇЄҐ]{3}[ \u{a0}]\d{6}\b")),
        // A German trade register, a passport with letters inside, a booking.
        (Kind::DocNumber, re(r"\bHR[AB][ \u{a0}]\d{3,7}\b")),
        (
            Kind::DocNumber,
            re(
                r"(?i:\b(?:reisepass|passport|passaporto|personalausweis))(?i:[ ](?:no\.?|number|n\.))?[ \u{a0}:]*(?P<v>[A-Z]{1,2}\d[A-Z\d]{6,7})\b",
            ),
        ),
        (
            Kind::DocNumber,
            re(
                r"(?i:\b(?:booking|reservation|PNR|бронирован\p{L}*|броня))(?i:[ ](?:reference|number|no\.?|code|номер))*[ \u{a0}:№]*(?P<v>[A-Z\d]{2,}\d[A-Z\d]*|[A-Z]{1,3}\d[A-Z\d]{3,})\b",
            ),
        ),
        // An entry in a register: «номер в книге выдачи 1406».
        (
            Kind::DocNumber,
            re(
                r"(?i:\b(?:номер|нумар)[ \u{a0}]+(?:в|у|по|за)[ \u{a0}]+(?:книг|кніг|реестр|рээстр|реєстр|журнал)\p{L}{0,3}(?:[ \u{a0}]\p{L}+){0,2})[ \u{a0}:№]*(?P<v>\d[\d/-]*)",
            ),
        ),
        // «Книга выдачи, строка 1173».
        (
            Kind::DocNumber,
            re(
                r"(?i:\b(?:книг|кніг|реестр|рээстр|реєстр|журнал)\p{L}{0,3}(?:[ \u{a0}]\p{L}+){0,2},?[ \u{a0}]+(?:строка|запись|радок|запіс|рядок|запис))[ \u{a0}:№]*(?P<v>\d[\d/-]*)",
            ),
        ),
        // Number plates: «ВІ 6042 КЕ», «М 318 ОР 44».
        (Kind::DocNumber, re(r"\b[A-ZА-ЯІЇЄ]{2}[ \u{a0}]?\d{4}[ \u{a0}]?[A-ZА-ЯІЇЄ]{2}\b")),
        (Kind::DocNumber, re(r"\b[A-ZА-Я][ \u{a0}]\d{3}[ \u{a0}][A-ZА-Я]{2}[ \u{a0}]\d{2,3}\b")),
        (Kind::DocNumber, re(r"\b[A-Z]{2}\d{2}[ \u{a0}][A-Z]{3}\b")),
        (Kind::DocNumber, re(r"\b\d{4}[ \u{a0}]?[A-ZА-ЯІ]{2}[ \u{a0}]?-[ \u{a0}]?[1-8]\b")),
        (Kind::DocNumber, re(r"\b\d{2} ?\d{2} ?\d{6}\b")),
        // Postcodes: British ones by their shape, the others next to a town.
        (Kind::Address, re(r"\b[A-Z]{1,2}\d[A-Z\d]? \d[A-Z]{2}\b")),
        (Kind::Address, re(r"\b\d{5,6}\b(?:,?[ \u{a0}]*(?:г|м|гор|п|пос|д|дер|с|в|аг)\.|,[ \u{a0}]*\p{Lu}\p{Ll}+)")),
        (Kind::Address, re(r"\b[A-Z]{2} \d{5}(?:-\d{4})?\b")),
        (Kind::Address, re(r"\b(?P<v>\d{5})[ \u{a0}]+\p{Lu}[\p{L}’']+(?:[ \u{a0}]\p{L}+){0,3}[ \u{a0}]\([A-Z]{2}\)")),
        (
            Kind::Address,
            re(
                r"\b(?:CAP|(?i:(?:почтовый |паштовы |поштовий )?[иі]нд[еэ]кс|postcode|zip(?: code)?))[ \u{a0}:.]*(?P<v>\d{5,6})\b",
            ),
        ),
        // A number after its label: «акт № 417», «матрикул 874120», "Student ID: 20214478".
        (
            Kind::DocNumber,
            re(&format!(
                r"(?:№№?|\bN[o°º]\.?|\bno\.|\b[Nn]r\.|\b[Nn]\.|\b[Nn]um\.|#)[ \u{{a0}}]*(?:[:«][ \u{{a0}}]*)?(?P<v>{CODE})"
            )),
        ),
        (
            Kind::DocNumber,
            re(&format!(
                r"(?i:\b(?:номер\p{{L}}{{0,3}}|нумар\p{{L}}{{0,3}}|number|numero|matricola|repertorio|код\p{{L}}{{0,3}}(?:[ \u{{a0}}](?:подр\p{{L}}*\.?|падр\p{{L}}*\.?|ЄДРПОУ|ОКПО))?|к/п|code|codice|ID|VIN|IMEI|MRN|УНП|УНН|ИНН|КПП|ОГРНИП|ОГРН|ОКПО|СНИЛС|РНОКПП|ЄДРПОУ|ІПН|P\.?[ ]?IVA|partita[ ]iva|VAT|UTR|ref(?:erence|\.)?|шифр|полис\p{{L}}?|поліс\p{{L}}?|policy|claim|case|инв|лиценз\p{{L}}+))(?:[ \u{{a0}}]*\([^()]{{1,20}}\))?[ \u{{a0}}:№]*(?P<v>{CODE})"
            )),
        ),
        (
            Kind::Account,
            re(
                r"(?i)\b(?:сч[её]т\p{L}{0,2}|р/сч?|к/с|рахун\p{L}+|account|acct|conto|routing)(?:[ \u{a0}](?:number|no))?[ \u{a0}.:№]*(?P<v>\d(?:[ \u{a0}-]?\d){4,24})\b",
            ),
        ),
    ]
});

/// A code after its label: at least one digit, groups joined by dashes, slashes or, in digits, by spaces.
const CODE: &str = r"(?:\p{Lu}{1,5}[ \u{a0}.])?[\p{L}\d]*\d[\p{L}\d]*(?:[./\\:_–-][\p{L}\d]+)*(?:(?:[ \u{a0}]\d{3,7}\b(?:[/.-][\p{L}\d]+)*){1,3}(?:[ \u{a0}]\d{2}\b)?)?";

/// Any word with a digit: it gets a kind even if it stays visible.
static ANY_DIGIT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?:\b\p{Lu}[\p{Lu}\d]{0,7}[-/])*[\p{L}\d]*\d(?:[\p{L}\d]|[./\\:_-][\p{L}\d]|,\d)*"));

const FORMS: &str = r"(?:ОАО|ООО|ЗАО|ПАО|АО|ОДО|ЧУП|ЧТУП|УП|РУП|КУП|ЧП|ТАА|ААТ|ЗАТ|ТДА|ПУП|АТ|ТОВ|ПАТ|ПрАТ|ПП|ДП|КП|ИП|ФОП|СООО|ИООО|ИЧУП|КФХ|СПК)";

/// Whether the text ends with a legal form as a word of its own.
pub(crate) fn ends_with_form(text: &str) -> bool {
    static LAST: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?:^|[^\p{{L}}]){FORMS}\s*$")));
    LAST.is_match(text)
}

/// The text after the legal form that it begins with.
pub(crate) fn after_form(text: &str) -> &str {
    static FIRST: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"^\s*(?i:{FORMS})\b")));
    static LAST: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?i),?\s(?:ltd|limited|llp|llc|plc|inc|corp|gmbh|s\.?r\.?l|s\.?p\.?a|s\.?n\.?c|s\.?a\.?s)\.?\s*$")
    });
    let text = FIRST.find(text).map_or(text, |m| &text[m.end()..]);
    LAST.find(text).map_or(text, |m| &text[..m.start()])
}

/// Organisations with a legal form or with a title in quotation marks after a word like «предприятие». In a
/// letterhead the title may take up to three lines.
static ORGS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        re(&format!(
            r"\b{FORMS}\s*[«“„\x22](?P<cap>[\p{{L}}\d][^»”\x22\n]{{1,80}}(?:\n[^»”\x22\n]{{1,80}}){{0,2}})[»”“\x22]"
        )),
        re(&format!(r"\b{FORMS}[ \u{{a0}}]\p{{Lu}}[\p{{L}}\d’'-]+(?:[ \u{{a0}}]\p{{Lu}}[\p{{L}}\d’'-]+){{0,2}}")),
        re(
            r"(?i:ответственностью|адказнасцю|відповідальністю|обществ\p{L}|таварыств\p{L}|товариств\p{L}|предприяти\p{L}|прадпрыемств\p{L}|підприємств\p{L}|компани\p{L}|кампані\p{L}|компані\p{L}|фирм\p{L}|фірм\p{L}|кооператив\p{L}?|магазин\p{L}{0,2}|магазін\p{L}{0,2}|крам[аыеуі]|кафе|кав['’ʼ]ярн\p{L}|кавярн\p{L}|пекарн\p{L}|столов\p{L}{2}|їдальн\p{L}|аптек\p{L}|аптэк\p{L}|аптэц\p{L}|ферм\p{L}|ресторан\p{L}?|отел\p{L}|гостиниц\p{L}|санатори\p{L}|центр\p{L}?|цэнтр\p{L}*|клиник\p{L}|клінік\p{L}|клініц\p{L}|ліцей|лице\p{L}|завод\p{L}?|фабрик\p{L}|мануфактур\p{L}|агентств\p{L}|бюро|банк\p{L}{0,2}|холдинг\p{L}?|концерн\p{L}?|фонд\p{L}?|товариществ\p{L})[ \u{a0}\n]+(?P<q>[«“„\x22][\p{Lu}\d][^»”\x22\n]{1,80}(?:\n[^»”\x22\n]{1,80}){0,2}[»”“\x22])",
        ),
        re(
            r"\b\p{Lu}[\p{L}\d&.'’-]*(?:\s+(?:&|and|e|di|of|\p{Lu}[\p{L}\d&.'’-]*)){0,6},?\s+(?:Ltd|Limited|LLP|LLC|PLC|plc|Inc|Corp|GmbH|AG|AS|BV|S\.?\s?r\.?\s?l|S\.?\s?p\.?\s?A|S\.?n\.?c|S\.?a\.?s)\b\.?",
        ),
    ]
});

/// Where the legal form stands at the beginning or at the end of a name.
pub fn legal_form(org: &str) -> Option<Range<usize>> {
    static FIRST: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"^\s*{FORMS}(?:\s+|[«“„\x22])")));
    static LAST: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i),?\s+(?:ltd|limited|llp|llc|plc|inc|corp|gmbh|ag|as|bv|s\.?\s?r\.?\s?l|s\.?\s?p\.?\s?a|s\.?\s?n\.?\s?c|s\.?\s?a\.?\s?s)\.?\s*$",
        )
    });
    let trim = |m: regex::Match| m.start()..m.start() + m.as_str().trim_end_matches(|c: char| !c.is_alphabetic()).len();
    FIRST.find(org).map(trim).or_else(|| LAST.find(org).map(|m| m.range()))
}

/// «ООО ромашка»: a legal form before a word in small letters. Only the model can tell a name from a verb there.
pub fn small_firm(text: &str) -> Option<&str> {
    static SMALL: LazyLock<Regex> =
        LazyLock::new(|| re(&format!(r"\b{FORMS}[ \u{{a0}}](?P<v>\p{{Ll}}[\p{{L}}-]{{3,}})")));
    SMALL.captures(text).and_then(|c| c.name("v")).map(|m| m.as_str())
}

/// «melnikova85», "@kpustovoit_test": letters and digits of a login, not a size («75kg») or a code.
pub fn is_login(word: &str) -> bool {
    static LOGIN: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^(?:@[A-Za-z][\w.]{3,}|[a-z]{4,}[a-z._-]*\d{2,}[\w.-]*|[A-Za-z]{2,}(?:[._][A-Za-z]{2,})*_[A-Za-z]{2,}\w*)$",
        )
    });
    LOGIN.is_match(word)
}

/// Logins by their shape, logins and passwords by the label before them.
pub fn logins(text: &str) -> Vec<Range<usize>> {
    static LABELLED: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b(?:парол\p{L}{0,2}|password|пин-?код\p{L}?|пін-?код\p{L}?|pin|логин\p{L}?|логін\p{L}?|login|username|user name|token|токен\p{L}?|кодов\p{L}+ слов\p{L}+|nickname)(?:[ \u{a0}]+(?:на|для|for|к|до)[ \u{a0}]+[^\s:]+)?[ \u{a0}]*(?P<sep>[:=–—-]?)[ \u{a0}]*[«“\x22]?(?P<v>[^\s,;«»“”\x22()]{4,})",
        )
    });
    static WORD: LazyLock<Regex> = LazyLock::new(|| re(r"[@A-Za-z][\w.@-]*\w"));
    // «код домофона: 57К2580», "the gate code is 4471#".
    static DOOR: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b(?:(?:gate|door|alarm|entry|access|security|safe)[ ]code|(?:пин|пін|pin)(?:-?код\p{L}{0,2})?|код\p{L}{0,2}[ ](?:домофон|сигнал|охран|охорон|доступ|двер|дзвяр|ворот|подъезд|сейф|безоп)\p{L}*)(?:[ ]\p{L}+){0,3}?(?:[ ]is|[ ]?[:=–-])?[ ]*(?P<v>[\p{L}\d]*\d[\p{L}\d*#-]*)",
        )
    });
    // «Kontur$Zima-37», "Prodazhi2026!!": letters, digits and a sign that no word has.
    static PASSWORD: LazyLock<Regex> = LazyLock::new(|| re(r"[\p{L}\d][\p{L}\d._-]*[#$!*&%][\p{L}\d#$!*&%._-]*"));
    let strong = |v: &str| {
        let has = |f: fn(char) -> bool| v.contains(f);
        v.chars().count() >= 6
            && has(|c| c.is_ascii_digit())
            && has(char::is_alphabetic)
            && has(|c| matches!(c, '#' | '$' | '!' | '*' | '&' | '%'))
            && !v.trim_end_matches(['*', '!', '%']).chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-'))
    };
    let coded = |v: &str| v.contains(|c: char| c.is_ascii_digit() || matches!(c, '_' | '@' | '#' | '!'));
    let labelled = LABELLED.captures_iter(text).filter_map(|c| {
        let v = c.name("v")?;
        let word = v.as_str().trim_end_matches('.');
        let latin = !c["sep"].is_empty() && word.is_ascii() && !text.is_ascii();
        (coded(word) || latin).then(|| v.start()..v.start() + word.len())
    });
    // «tariffs_1112.xlsx» is a file.
    let file = |v: &str| [".xls", ".doc", ".pdf", ".jpg", ".png", ".csv", ".zip", ".txt"].iter().any(|e| v.contains(e));
    let shaped = WORD.find_iter(text).filter(|m| is_login(m.as_str()) && !file(m.as_str())).map(|m| m.range());
    let doors = DOOR.captures_iter(text).filter_map(|c| c.name("v")).map(|m| m.range());
    let passwords = PASSWORD.find_iter(text).filter(|m| strong(m.as_str())).map(|m| m.range());
    labelled.chain(doors).chain(passwords).chain(shaped).collect()
}

/// «, scala B, int. 3»: what follows the house in an Italian address.
const ITALIAN_TAIL: &str = r"(?:,?\s*(?i:interno|int\.|scala|sc\.|piano|palazzina|pal\.)\s*(?:\d+\p{L}?|\p{Lu})\b)*";

/// Whether the text names a street or a building itself: such a place is one whole with its number.
pub fn is_place_with_number(text: &str) -> bool {
    static PLACE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?:^(?i:via|viale|piazza|piazzale|corso|largo|vicolo|strada|lungomare)\b|\b(?:Street|St|Road|Rd|Avenue|Ave|Lane|Ln|Drive|Dr|Close|Court|Square|Way|Place|Terrace|Quay|Boulevard|Blvd|Grove|Rise|Crescent|Gardens|Mews|Row|Hill|Walk|Green|Park|Parade|House|Buildings?|Mansions|Lodge|Heights|Mill|Wharf|Yard|Works|Centre|Tower|Estate)\b\.?$)",
        )
    });
    PLACE.is_match(text.trim())
}

/// The numbers around a street, a building or a place that was found without them: "Unit 6, ", "29 ", ", int. 3".
pub fn with_house(text: &str, r: &Range<usize>) -> Range<usize> {
    static UNIT: LazyLock<Regex> = LazyLock::new(|| {
        re(r"\b(?i:flat|apt\.?|apartment|unit|suite)[ \u{a0}]+\d+\w?,?[ \u{a0}]+(?:\d+\w?[ \u{a0}]+)?$")
    });
    static HOUSE: LazyLock<Regex> = LazyLock::new(|| re(r"\b\d+(?:[-–]\d+)?\w?,?[ \u{a0}]+$"));
    static STREET: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?:Street|St|Road|Rd|Avenue|Ave|Lane|Ln|Drive|Dr|Close|Court|Square|Way|Place|Terrace|Quay|Boulevard|Blvd|Grove|Rise|Crescent|Gardens|Mews|Row|Hill|Walk|Green|Park|Parade)\b\.?$",
        )
    });
    static VIA: LazyLock<Regex> =
        LazyLock::new(|| re(r"^(?i:via|viale|piazza|piazzale|corso|largo|vicolo|strada|lungomare)\b"));
    static AFTER: LazyLock<Regex> =
        LazyLock::new(|| re(&format!(r"^(?:,?\s*(?:n\.\s*)?\d+\p{{L}}?(?:/[\p{{L}}\d]+)?\b)?{ITALIAN_TAIL}")));
    let (own, before) = (&text[r.clone()], &text[..r.start]);
    let mut out = r.clone();
    let house = || HOUSE.find(before).filter(|_| STREET.is_match(own));
    if let Some(m) = UNIT.find(before).or_else(house) {
        out.start = m.start();
    }
    // With the number of the house in place the rule for streets has taken the rest too.
    if VIA.is_match(own)
        && !own.ends_with(|c: char| c.is_ascii_digit())
        && let Some(m) = AFTER.find(&text[r.end..])
    {
        out.end += m.end();
    }
    out
}

static ADDRESSES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let name = r"(?:\d+-?[\p{L}]{0,3}\s+)?\p{Lu}[\p{L}’'.-]*(?:\s+\p{Lu}[\p{L}’'.-]*){0,3}";
    // «, д. 21-Б, лит. Б, пом. 4-Н».
    let slavic_tail = r"(?:,?\s*(?i:д|дом|буд|будинок|корп|корпус|к|кв|квартира|кватэра|оф|офис|каб|пом|комн?|лит|літ|стр|эт|под|ворота)\.?\s*(?:\d+(?:-?\p{L}\b)?(?:/\d+)?|\p{Lu}\b)|,\s*\d+(?:-?\p{L}\b)?(?:[-/]\d+)?)*";
    vec![
        // «ул. победная, 15»: with a house number small letters are an address too.
        re(&format!(
            r"\b(?i:ул|вул|пер|просп|пр-т|бул|наб)\.\s*\p{{Ll}}[\p{{L}}-]{{2,}}(?:\s\p{{Ll}}{{3,}})?,?\s*(?:(?:д|буд)\.?\s*)?\d+\p{{L}}?\b{slavic_tail}"
        )),
        re(&format!(
            r"\b(?i:ул|улица|улице|вул|вуліца|вуліцы|вулиця|вулиці|пр-т|просп|проспект|проспекте|праспект|пер|переулок|завулак|провулок|пл|площадь|плошча|площа|бул|бульвар|шоссе|шаша|наб|набережная|мкр|микрорайон)(?:\.\s*|\s+){name}(?:\s+\p{{Ll}}{{4,}},\s*(?i:д|дом|буд)\.?\s*\d+)?{slavic_tail}"
        )),
        // «Портовый пер., 2», «Садовая ул., д. 5»: the kind of street after its name. Not «площадь»: «Общая площадь 45».
        re(&format!(
            r"\b\p{{Lu}}\p{{Ll}}[\p{{L}}-]+\s+(?:ул|вул|пер|просп|бул|наб)\.,?\s*(?:(?:д|буд)\.?\s*)?\d+\p{{L}}?\b{slavic_tail}"
        )),
        re(&format!(
            r"\b(?i:via|viale|piazza|piazzale|corso|largo|vicolo|strada|lungomare)\s+(?:(?:dei|degli|delle|della|dell['’]|del|di|da)\s*)?{name}(?:,?\s*(?:n\.\s*)?\d+[\p{{L}}]?(?:/[\p{{L}}\d]+)?)?{ITALIAN_TAIL}"
        )),
        re(
            r"\b(?:(?i:flat|apt\.?|apartment|unit|suite)\s+\d+\w?,\s*)?(?:(?:\p{Lu}[\p{L}’'-]*\s+){1,3}(?:Court|House|Buildings?|Mansions|Lodge|Heights|Mill|Wharf|Yard|Works|Centre|Tower),\s*)?\d+\w?\s+(?:\p{Lu}[\p{L}’'-]*\s+){1,4}(?:Street|St|Road|Rd|Avenue|Ave|Lane|Ln|Drive|Dr|Close|Court|Square|Way|Place|Terrace|Quay|Boulevard|Blvd|Grove|Rise|Crescent|Gardens|Mews|Row|Hill|Walk|Green|Park|Parade)\b\.?(?:,\s+(?:Suite|Apt\.?|Unit|Flat|Floor)\s+\d+\w?)?",
        ),
        // "Unit 6, Fernbank Trading Estate".
        re(
            r"\b(?i:flat|apt\.?|apartment|unit|suite)\s+\d+\w?,\s*(?:\p{Lu}[\p{L}’'-]*\s+){1,4}(?:Estate|Park|Court|House|Buildings?|Mansions|Lodge|Heights|Mill|Wharf|Yard|Works|Centre|Tower)\b",
        ),
        // "The Old Mill, Ferry Lane, Oakby ZZ1 1ZZ": no number at all, but the postcode shows an address.
        re(
            r"\b(?:\p{Lu}[\p{L}’'-]*(?:[ \u{a0}]\p{Lu}[\p{L}’'-]*){0,3},\s*)?(?:\p{Lu}[\p{L}’'-]*[ \u{a0}]){1,3}(?:Street|Road|Avenue|Lane|Drive|Close|Court|Square|Way|Place|Terrace|Grove|Crescent|Gardens|Mews|Row|Hill|Green)(?:,\s*\p{Lu}[\p{L}’'-]*(?:[ \u{a0}]\p{Lu}[\p{L}’'-]*){0,2}){0,2},?\s+[A-Z]{1,2}\d[A-Z\d]?[ \u{a0}]\d[A-Z]{2}\b",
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

const CURRENCY: &str = r"(?:руб(?:\.|л\p{L}*|\b)|рублёў|р\.|коп(?:\.|е\p{L}+)|кап(?:\.|е\p{L}+)|копій\p{L}*|грн|грив\p{L}*|грыў\p{L}*|евро|еўра|євро|долл\p{L}*|дол(?:\.|ар\p{L}*)|даляр\p{L}*|тенге|злот\p{L}*|BYN|BYR|RUB|RUR|UAH|USD|EUR|GBP|CHF|PLN|euro|pounds?|dollars?|dollari|pence|[$€£₽₴])";

/// Sums of money. A number is money next to a currency; `money`: the words around (a column of a statement, «цена»)
/// say that numbers with two decimals are sums.
fn sums(text: &str, money: bool) -> Vec<Range<usize>> {
    const VALUE: &str = r"(?:\d{1,3}(?:[ \u{a0}\u{202f}.,'’]\d{3})+(?:[.,]\d{1,2})?|\d+(?:[.,]\d{1,2})?)";
    static NEXT: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"(?i)\b(?P<v>{VALUE})(?:[ \u{{a0}}]*\([^()\d]{{3,120}}\))?[ \u{{a0}}]*(?:тыс\p{{L}}*\.?|млн\.?|млрд\.?|million|thousand|mila)?[ \u{{a0}}]*(?:белорусск\p{{L}}+|беларуск\p{{L}}+|российск\p{{L}}+|бел\.|рос\.)?[ \u{{a0}}]*{CURRENCY}"
        ))
    });
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"(?i)(?:[$€£₽₴]|\b(?:BYN|RUB|UAH|USD|EUR|GBP|CHF|PLN|euro))[ \u{{a0}}]?(?P<v>{VALUE}(?:[ \u{{a0}}](?:million|млн))?)"
        ))
    });
    static GROUPED: LazyLock<Regex> =
        LazyLock::new(|| re(r"\b\d{1,3}(?:[ \u{a0}\u{202f}.,'’]\d{3})+(?P<cents>[.,]\d{2})?\b"));
    static CENTS: LazyLock<Regex> = LazyLock::new(|| re(r"\b\d+[.,]\d{2}\b"));
    static UNIT: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^(?:\.?\d|[/:]|[ \u{a0}]*(?:%|°|(?i:процент|працэнт|відсот|кв|куб|м\b|м²|см|мм|км|кг|г\b|мг|мл|л\b|га\b|шт|час|гадз|годин|дн|дзён|дней|ммоль|kg|km|m\b|mm|cm|mg|ml|hours?|days?|sq|units?|per\b|ore\b|giorni|mq)))",
        )
    });
    // «Итого: 562,72.», "Total paid in: 2,836.21": no currency is needed.
    static TOTAL: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"(?i)\b(?:итого|всего|усяго|разам|всього|разом|totale|total)\b(?:[ \u{{a0}}]\p{{L}}+){{0,3}}[ \u{{a0}}]*[:–-]?[ \u{{a0}}]*(?P<v>{VALUE})"
        ))
    });
    static COUNTED: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i)час|гадз|годин|кредит|крэдыт|балл|бал|hours|credit|points|ore\b|crediti|ECTS"));
    let mut out: Vec<Range<usize>> = Vec::new();
    for c in TOTAL.captures_iter(text).filter(|c| !COUNTED.is_match(&c[0])) {
        let cents = |v: &str| v.len() > 3 && matches!(v.as_bytes()[v.len() - 3], b'.' | b',');
        out.extend(c.name("v").filter(|m| cents(m.as_str()) && !UNIT.is_match(&text[m.end()..])).map(|m| m.range()));
    }
    for r in [&NEXT, &BEFORE] {
        // «2019 р. в.» is a year, not roubles.
        let year = |r: &Range<usize>| is_year(&text[r.clone()]) && text[r.end..].trim_start().starts_with("р.");
        out.extend(r.captures_iter(text).filter_map(|c| c.name("v")).map(|m| m.range()).filter(|r| !year(r)));
    }
    let clear = |m: &regex::Match| {
        // «Пункт 3.10.» is a clause: a point behind a short number with a point.
        let clause = text[m.end()..].starts_with('.') && m.len() < 6 && !m.as_str().contains(',');
        !UNIT.is_match(&text[m.end()..]) && !text[..m.start()].ends_with(['.', '/', ',', '-', ':']) && !clause
    };
    let grouped = GROUPED.captures_iter(text).filter(|c| money || c.name("cents").is_some());
    out.extend(grouped.filter_map(|c| c.get(0)).filter(clear).map(|m| m.range()));
    if money || !out.is_empty() {
        // «27.10 … 1 412,66»: next to sums with a comma, a day and a month with a point are a date.
        // Only when the comma surely stands before the cents: in «10,000.00» it does not.
        let cents = |sign: char| {
            let ends = |s: &str| s.rsplit_once(sign).is_some_and(|(_, c)| c.len() == 2 && c.parse::<u8>().is_ok());
            out.iter().any(|r| ends(&text[r.clone()]))
        };
        let plain = CENTS.find_iter(text).any(|m| m.as_str().contains(','));
        let commas = (plain || cents(',')) && !cents('.');
        let day = |m: &regex::Match| {
            let (d, month) = m.as_str().split_once('.').unwrap_or_default();
            commas && matches!(d.parse(), Ok(1..=31)) && matches!(month.parse(), Ok(1..=12))
        };
        out.extend(CENTS.find_iter(text).filter(clear).filter(|m| !day(m)).map(|m| m.range()));
    }
    out
}

/// Words that say that numbers near them are sums of money.
pub fn speaks_of_money(text: &str) -> bool {
    static MONEY: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b(?:сумм|цен[аыуео]\b|стоимост|оплат|уплат|оклад|зарплат|заработ|выплат|пошлин|аванс|сальдо|остат|дебет|кредит\b|кошт|плаціц|плат[аыуеі]\b|сум[аиуі]\b|цін[аиуі]\b|вартіст|сплат|борг|amount|price|\p{L}*payment|paid\b|balance|salary|transfer|fee\b|importo|prezzo|saldo|canone|dare\b|avere\b|addebit|accredit|bonifico|pagamento|affitto|stipendio|пенси|перевод[ ]от|(?:GBP|EUR|USD|CHF|PLN|BYN|RUB|UAH|руб|грн)\b)|[€£$₽₴]",
        )
    });
    MONEY.is_match(text)
}

/// Sums in words: only next to a currency. «Сто двадцать восемь рублей», «(двести сорок тысяч) гривень».
pub fn sums_in_words(text: &str) -> Vec<Range<usize>> {
    static AFTER: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"(?i)^[ \u{{a0}}]*\)?[ \u{{a0}}]*(?:di[ ]|00[ ]|тысяч[ ])?(?:белорусск\p{{L}}+|беларуск\p{{L}}+|российск\p{{L}}+)?[ \u{{a0}}]*(?:{CURRENCY}|rubl|frank|franc|lir|франк|фунт|юан|sterlin)"
        ))
    });
    numerals(text).into_iter().filter(|r| AFTER.is_match(&text[r.end..])).collect()
}

/// The dates of birth and death among `dates` of the text: the words before or after say so.
pub fn births(text: &str, dates: &[Range<usize>]) -> Vec<Range<usize>> {
    static AFTER: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)^[ \u{a0},]*(?:(?:года|году|год|року|г\.)[ \u{a0}]*)?(?:г\.?[ \u{a0}]?р\b|г/р|р\.[ \u{a0}]?н|рожд|народж|нарадж|(?:è[ \u{a0}]+)?nat[oa]\b)",
        )
    });
    dates
        .iter()
        .filter(|d| {
            let from = dates.iter().map(|x| x.end).filter(|e| *e <= d.start).max().unwrap_or(0);
            AFTER.is_match(&text[d.end..]) || says_birth(&text[from..d.start])
        })
        .cloned()
        .collect()
}

/// «Дата рождения: », «родилась », "born on ", "nato a Treviso il ": a date must follow at once or after a place.
pub fn says_birth(before: &str) -> bool {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)(?:\bдат\p{L}{1,2}[ \u{a0}](?:(?:и|і|й|та|ды)[ \u{a0}](?:мест?|міст?|месц)\p{L}*[ \u{a0}])?(?:рожд|смерт|кончин|народж|нарадж|смерц)\p{L}*|\bрожд[её]н(?:а|ы|о)?\b|\b(?:у)?родил(?:ся|ась)|\bнарадзі(?:ўся|лася)|\bнароди(?:вся|лася)|\bнароджен[аи]?\b|\bумер(?:ла|ший|шая)?\b|\bпомер(?:ла)?\b|\bпам[её]р(?:ла)?\b|\bскончал(?:ся|ась)|\bborn\b|\bbirth[ \u{a0}]?date|\bdate[ \u{a0}](?:and[ \u{a0}]place[ \u{a0}])?of[ \u{a0}](?:birth|death)|\bD\.?O\.?B\b|\bdied\b|\bdeceased\b|\bnat[oa]\b|\bdata[ \u{a0}](?:e[ \u{a0}]luogo[ \u{a0}])?di[ \u{a0}](?:nascita|morte)|\bdecedut[oa]\b)[^\n;]{0,60}$",
        )
    });
    LABEL.is_match(before)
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
            r"\b(?:(?P<en>(?:Mr|Mrs|Ms|Miss|Dr)\b\.?)|(?:[Ss]ig\.(?:\s?ra|na)?|[Ss]ignor[ae]?|[Dd]ott\.(?:\s?ssa)?|[Dd]ottor(?:e|essa)|[Aa]vv\.|[Ii]ng\.|[Gg]eom\.|[Rr]ag\.))[ \u{a0}]+(?P<name>(?:\p{Lu}\.[ \u{a0}]?){0,3}\p{Lu}[\p{L}'’-]*\p{Ll}(?:[ \u{a0}]\p{Lu}[\p{L}'’-]*\p{L}){0,3})",
        )
    });
    let place = |c: regex::Captures| {
        let name = c.name("name").expect("the group is in the rule").range();
        (c.name("en").map_or(name.start, |t| t.start())..name.end, name)
    };
    TITLED.captures_iter(text).map(place).collect()
}

/// Numbers of a town, five to seven digits: "218 74 36", "61 04 19", «(017) 218-74-36».
const TOWN_PHONE: &str = r"(?:\(\d{2,5}\)[ \u{a0}]?)?[1-9]\d{0,2}[ \u{a0}–-]\d{2}[ \u{a0}–-]\d{2}";
/// Who prepared a letter: «Исп. Лось О.В.».
const PREPARED: &str = r"(?i:\b(?:исп|исполнитель|исполнил|исполнила|вык|выканаўца|выканавец|выканаў|вик|виконавець|виконавиця|виконав|виконала)\b)[.: \u{a0}]*";
const SIGNED: &str =
    r"(?:\p{Lu}[\p{L}'’ʼ-]+[ \u{a0}]?(?:\p{Lu}\.[ \u{a0}]?){1,2}|(?:\p{Lu}\.[ \u{a0}]?){1,2}\p{Lu}[\p{L}'’ʼ-]+)";

/// A number is not a phone when a sum, a unit or more digits follow.
fn ends_like_phone(text: &str, end: usize) -> bool {
    static TAIL: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^(?:[ \u{a0}]?\d|[.,/–-]\d|[ \u{a0}]*[%°$€£₽₴]|[ \u{a0}]*(?:руб|бел|рос|р\.|коп|кап|грн|грив|евро|еўра|євро|долл|дал|дол|тыс|тис|млн|шт|кв|куб|м\b|м²|кг|км|г\b|л\b|экз|лист|аркуш|BYN|RUB|UAH|USD|EUR))",
        )
    });
    !TAIL.is_match(&text[end..])
}

/// The postcode and the town that follow an address after a comma.
pub fn town_after(text: &str, end: usize) -> Option<Range<usize>> {
    static TOWN: LazyLock<Regex> =
        LazyLock::new(|| re(r"^(?P<gap>,[ \u{a0}]*|[ \u{a0}]*\n)\d{5,6}[ \u{a0},]+\p{Lu}[\p{L}'’ʼ-]{2,}"));
    let c = TOWN.captures(&text[end..])?;
    Some(end + c["gap"].len()..end + c[0].len())
}

/// Whether a unit, a currency or more digits follow a number.
pub fn has_unit(after: &str) -> bool {
    !ends_like_phone(after, 0)
}

/// The phone of the person who prepared a letter: after a label or right after a name with initials, on the same line
/// or on the next one.
pub fn town_phones(text: &str) -> Vec<Range<usize>> {
    const GAP: &str = r"[ \u{a0}\t]*[,;]?[ \u{a0}\t]*\n?[ \u{a0}\t]*(?:(?:т|тел)\.?:?[ \u{a0}]*)?";
    static LABELLED: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"{PREPARED}(?:(?:{SIGNED}|\p{{Lu}}[\p{{L}}'’ʼ-]+(?:[ \u{{a0}}]\p{{Lu}}[\p{{L}}'’ʼ-]+){{0,2}}){GAP})?(?P<v>{TOWN_PHONE}|[1-9]\d{{4,6}})\b"
        ))
    });
    static AFTER_NAME: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(r"(?:^|[^\p{{L}}]){SIGNED}{GAP}(?P<v>{TOWN_PHONE}|[1-9]\d{{4,6}}(?:[ \t]*(?:\n|$)))"))
    });
    let found = LABELLED.captures_iter(text).chain(AFTER_NAME.captures_iter(text)).filter_map(|c| c.name("v"));
    let trimmed = found.map(|m| m.start()..m.start() + m.as_str().trim_end().len());
    let laws = laws(text);
    trimmed.filter(|r| ends_like_phone(text, r.end) && !laws.iter().any(|l| overlaps(l, r))).collect()
}

/// The whole text is such a number: the name may stand in the paragraph or cell beside it.
pub fn is_town_phone(text: &str) -> bool {
    static WHOLE: LazyLock<Regex> =
        LazyLock::new(|| re(&format!(r"^\s*(?:(?:т|тел)\.?:?\s*)?(?:{TOWN_PHONE}|[1-9]\d{{4,6}})\s*$")));
    WHOLE.is_match(text)
}

/// Where the name of who prepared a letter begins: after «Исп.», «Выканаўца», «Виконавець».
pub fn after_prepared(text: &str) -> Vec<usize> {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"{PREPARED}(?:\p{{Lu}})")));
    let start = |m: regex::Match| m.end() - m.as_str().chars().next_back().map_or(0, char::len_utf8);
    LABEL.find_iter(text).map(start).collect()
}

/// Whether a paragraph names who prepared the letter or ends with a name and initials.
pub fn says_who_prepared(text: &str) -> bool {
    static WHO: LazyLock<Regex> =
        LazyLock::new(|| re(&format!(r"^\s*{PREPARED}(?:{SIGNED}|\p{{Lu}}|$)|(?:^|[^\p{{L}}]){SIGNED}\s*$")));
    text.chars().count() < 90 && WHO.is_match(text)
}

/// Digits in groups of a town phone without any name near: a person decides.
pub fn like_phones(text: &str) -> Vec<Range<usize>> {
    static ALONE: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?:^|[^\d\p{L}.,/–-][ \u{a0}]?|\p{L}[.:]?[ \u{a0}])(?P<v>[1-9]\d{1,2}[ \u{a0}–-]\d{2}[ \u{a0}–-]\d{2})\b")
    });
    static CLAUSE: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i)(?:\d|\b(?:ст|п|пп|арт|art|пункт\p{L}*|стат\p{L}+|артыкул\p{L}*)\.?)\s*$"));
    let digit_before = |at: usize| CLAUSE.is_match(&text[..at]);
    let found = ALONE.captures_iter(text).filter_map(|c| c.name("v")).map(|m| m.range());
    let laws = laws(text);
    found
        .filter(|r| ends_like_phone(text, r.end) && !digit_before(r.start) && !laws.iter().any(|l| overlaps(l, r)))
        .collect()
}

/// The series and the number of a paper: «свидетельство о регистрации MAA 716402», "patente di guida U1 4820917".
pub fn papers(text: &str) -> Vec<Range<usize>> {
    static PAPER: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i:\b(?:свидетельств|удостоверен|паспорт|аттестат|диплом|лиценз|сертификат|разрешени|полис|справк|пропуск|пасведчан|пасведчанн|пашпарт|атэстат|дыплом|ліцэнз|сертыфікат|дазвол|поліс|даведк|посвідчен|свідоцтв|атестат|ліценз|сертифікат|дозвіл|дозвол|довідк|certificat|passport|licen[cs]e|diploma|permit|policy|patente|passaporto|permesso|polizza|licenza|attestat|carta[ ]d))\p{L}*(?P<gap>[^\d\n.;]{0,60}?)[ \u{a0}:(№]+(?P<v>\p{Lu}{1,4}\d{0,2}[ \u{a0}№-]{0,3}\d{5,9})\b",
        )
    });
    // The names of standards look the same: «сертификат СТБ 100230».
    static STANDARD: LazyLock<Regex> =
        LazyLock::new(|| re(r"^(?:ISO|ИСО|ІСО|IEC|МЭК|EN|DIN|СТБ|ГОСТ|ДСТУ|ТУ|ТР|ОСТ|СП|UNI|BS|CEI|ТКП|СНиП)[^\p{L}]"));
    let laws = laws(text);
    let found = PAPER.captures_iter(text).filter_map(|c| c.name("v")).map(|m| m.range());
    found.filter(|r| !STANDARD.is_match(&text[r.clone()]) && !laws.iter().any(|l| overlaps(l, r))).collect()
}

/// The head of a column or the name of a field that holds another date than one of birth.
pub fn says_other_date(label: &str) -> bool {
    static OTHER: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b(?:дат|data\b|date\b|назнач|назначан|призначен|принят|прийнят|прынят|nominat|выда|видан|issued|appointed|costitu|основан|заснав|засноўв|регистрац|рэгістрац|реєстрац|registra|действ|scadenza|rilasciat|expir|valid)",
        )
    });
    OTHER.is_match(label) && !says_birth(label)
}

/// Heads of columns under which every longer number is private: papers, phones, accounts.
pub fn labels_number(head: &str) -> bool {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b(?:пас?порт|пашпарт|passport|passaporto|(?:личн|персональн|идентификационн|асабіст|ідэнтыфікацыйн|особист|ідентифікаційн)\p{L}*[ \u{a0}](?:номер|нумар|код|№)|personal[ ](?:no|number|code)|телефон|тэлефон|тел\b|phone|mobile|telefono|cellulare|сч[её]т\b|рахунок|рахунак|account|iban|снилс|инн\b|рнокпп|codice[ ]fiscale|national[ ]insurance)",
        )
    });
    LABEL.is_match(head)
}

/// Candidates for organisations; the caller filters out roles in quotes («Продавец»).
pub fn organisations(text: &str) -> Vec<Range<usize>> {
    let place = |c: regex::Captures| c.name("q").or(c.get(0)).map(|m| m.range());
    ORGS.iter().flat_map(|r| r.captures_iter(text).filter_map(place)).collect()
}

/// A surname with two initials: «Жабриков Н.С.», «О. М. Жовтобрюх». `is_name` rejects roles and ordinary words.
///
/// With possible names on both sides («Директор О. М. Жовтобрюх») both are taken: it is unknown which one is the name.
pub fn initialled(text: &str, is_name: impl Fn(&str) -> bool) -> Vec<Range<usize>> {
    static INITIALS: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?:(?P<before>\p{Lu}[\p{L}’'ʼ]+(?:-\p{Lu}[\p{L}’'ʼ]+)?)[ \u{a0}]|\b)(?P<two>[А-ЯЁІЇЄҐЎ]\.[ \u{a0}]?[А-ЯЁІЇЄҐЎ]\.|[A-Z]\.[ \u{a0}][A-Z]\.)(?:[ \u{a0}]?(?P<after>\p{Lu}[\p{L}’'ʼ]+(?:-\p{Lu}[\p{L}’'ʼ]+)?))?",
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

/// Initials: «О.П.», "J. R.", also next to a surname.
pub fn initials(text: &str) -> Vec<Range<usize>> {
    static INITIAL: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|[^\p{L}.])(?P<v>\p{Lu}\.(?:[ \u{a0}]?\p{Lu}\.)?)"));
    INITIAL.captures_iter(text).filter_map(|c| c.name("v")).map(|m| m.range()).collect()
}

/// Names after the label of a form: «Прізвище: Дорошкевич», "Cognome: Tessarolo", «Пациент: …».
pub fn labelled_names(text: &str) -> Vec<Range<usize>> {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i:\b(?:фамилия|имя|отчество|ф\.?\s?и\.?\s?о\.?|пациент(?:ка)?|прізвище|ім['’ʼ]я|по батькові|прозвішча|імя|імя па бацьку|name|surname|forename|patient|account holder|holder|witness|cognome|nome|intestatario|paziente|al nome di)\s*:)[\s\u{a0}_]*(?:(?:Mrs?|Ms|Miss|Dr|Prof|Sig|Sig\.ra|Dott|Dott\.ssa)\.?\s+)?(?P<v>\p{Lu}[\p{L}'’ʼ-]+(?:[ \u{a0}](?:\p{Lu}\.[ \u{a0}]?|\p{Lu}[\p{L}'’ʼ-]+)){0,3})",
        )
    });
    // «Мороз 55 04 19»: who prepared a letter.
    static CALLED: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?:^|[\s\u{a0}\d])(?P<v>\p{Lu}\p{Ll}{2,}(?:[ \u{a0}]\p{Lu}\p{Ll}{2,}){0,2})[ \u{a0}]+(?:[1-9]\d{1,2}[ \u{a0}-]\d{2}[ \u{a0}-]\d{2}|\(?\+?\d{3}\)?[ \u{a0}]\d)",
        )
    });
    // «Прізвище КОВАЛЬ Ім'я …»: a form that lost its lines and colons.
    static BARE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?i:фамилия|имя|отчество|прізвище|ім['’ʼ]я|по батькові|прозвішча|імя|імя па бацьку|surname|forename|cognome|nome)[ \u{a0}]+(?P<v>\p{Lu}[\p{L}'’ʼ-]+)",
        )
    });
    let found = LABEL.captures_iter(text).chain(CALLED.captures_iter(text)).chain(BARE.captures_iter(text));
    found.filter_map(|c| c.name("v")).map(|m| m.range()).collect()
}

/// Names that the words around give away: «со слов жены Тамары», «его зовут Захар», «Рустам, добрый день», "Dear Una",
/// «О. Мельничук». The caller drops ordinary words.
pub fn introduced(text: &str) -> Vec<Range<usize>> {
    // One initial and a surname.
    static INITIAL: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?:^|[^\p{L}\d.])(?P<v>\p{Lu}\.[ \u{a0}]?\p{Lu}[\p{L}'’ʼ-]{3,})"));
    let initial = INITIAL.captures_iter(text).filter_map(|c| c.name("v"));
    let initial = initial.filter(|m| !ends_with_lettered(&text[..m.start()]));
    by_kin(text).into_iter().map(|(r, _)| r).chain(initial.map(|m| m.range())).collect()
}

/// «Витамин С. Препарат …», "Section B. Payments …": a letter of a list and the next sentence.
pub fn ends_with_lettered(before: &str) -> bool {
    static LETTERED: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b(?:витамин|вітамін|vitamin|групп|груп|приложени|додат|дадат|раздел|розділ|част|частин|част|класс|клас|блок|корпус|литер|літер|категори|катэгор|тип|вариант|варіант|пункт|section|part|appendix|annex|schedule|exhibit|figure|table|group|type|class|block|allegato|lettera|gruppo|parte|classe|tipo|sezione|punto)\p{L}{0,3}[ \u{a0}]*$",
        )
    });
    LETTERED.is_match(before)
}

/// Names after a relative and in a greeting (`true`): «со слов жены Тамары», "Dear Una".
pub fn by_kin(text: &str) -> Vec<(Range<usize>, bool)> {
    const NAME: &str = r"(?P<v>\p{Lu}[\p{L}'’ʼ-]+(?:[ \u{a0}]\p{Lu}[\p{L}'’ʼ-]+){0,2})";
    static KIN: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"\b(?i:муж(?:а|у|ем|ам)?|жен(?:а|ы|е|у|ой)|супруг\p{{L}}{{0,2}}|мат(?:ь|ери|ерью)|отец|отц(?:а|у|ом)|сын(?:а|у|ом|ам)?|доч(?:ь|ери|ерью|ка|ки|ке|ку|кой)|брат(?:а|у|ом|ам)?|сестр(?:а|ы|е|у|ой)|бабушк\p{{L}}{{1,2}}|дедушк\p{{L}}{{1,2}}|внук(?:а|у|ом)?|внучк\p{{L}}{{1,2}}|т[её]т\p{{L}}{{1,2}}|дяд\p{{L}}{{1,2}}|жонк\p{{L}}{{1,2}}|жонцы|маці|бацьк\p{{L}}{{1,2}}|дачк\p{{L}}{{1,2}}|дачцэ|сястр\p{{L}}{{1,2}}|бабул\p{{L}}{{1,2}}|дзядул\p{{L}}{{1,2}}|чоловік(?:а|у|ом)?|дружин(?:а|и|і|у|ою)|мати|матері|батьк(?:о|а|у|ом)|син(?:а|у|ом)?|доньк\p{{L}}{{1,2}}|доньці|дочк\p{{L}}{{1,2}}|бабус\p{{L}}{{1,2}}|дідус\p{{L}}{{1,2}}|зовут|звали|завуць|звати|звуть|wife|husband|son|daughter|mother|father|brother|sister|grandmother|grandfather|aunt|uncle|named|name is|moglie|marito|figli[oa]|madre|padre|fratello|sorella|nonn[oa]|zi[oa]|si chiama),?[ \u{{a0}}]+{NAME}"
        ))
    });
    static GREETED: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"(?m)(?:^[ \t]*{NAME}(?:,[ \u{{a0}}]*(?i:добр|здрав|привет|вітаю|прив[іи]т|дзень|good (?:morning|afternoon|evening)|buon))|\b(?:Dear|Hi|Hello|Ciao|Car[oa]|Gentile|(?i:уважаем\p{{L}}{{2}}|дорог(?:ой|ая)|шаноўн\p{{L}}{{1,2}}|паважан\p{{L}}{{1,2}}|шановн\p{{L}}{{1,2}}|здравствуйте|привет|привіт|вітаю|прывітанне)),?[ \u{{a0}}]+(?P<w>\p{{Lu}}[\p{{L}}'’ʼ-]+(?:[ \u{{a0}}]\p{{Lu}}[\p{{L}}'’ʼ-]+){{0,2}}))"
        ))
    });
    let by_kin = KIN.captures_iter(text).map(|c| (c, false));
    let all = by_kin.chain(GREETED.captures_iter(text).map(|c| (c, true)));
    all.filter_map(|(c, greeted)| Some((c.name("v").or(c.name("w"))?.range(), greeted))).collect()
}

/// Places named by their kind: «г. Старая Крушня», «Костромская обл.».
pub fn places(text: &str) -> Vec<Range<usize>> {
    static TOWN: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?:(?:г|гор|м|аг|пос|дер|смт|с|р-н|Респ)\.|(?i:город|горад|горада|города|городе|місто|міста|місті|дерев\p{L}+|вёск\p{L}+|вёсц\p{L}+|пос[её]л\p{L}{2,3}|агрогородок|аграгарадок|хутор|село|селі|селище)\b)[ \u{a0}]*(?P<v>\p{Lu}\p{L}+(?:-\p{L}+)*(?:[ \u{a0}]\p{Lu}\p{Ll}{2,}(?:-\p{L}+)*)?)",
        )
    });
    static REGION: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?P<v>\p{Lu}\p{L}+(?:ск|цк|ськ|цьк|зьк)(?:ая|ой|ую|ий|ого|ому|ом|а|ої|ій|у|ою|ай|аю|і|ага|аму|ім))[ \u{a0}]+(?:обл\b|област|вобласц|район|раён|р-н)",
        )
    });
    // «Смоленск, ул. Нормандия-Неман», "Whitby YO21 8QX": a town next to the rest of an address.
    static BESIDE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?P<v>\p{Lu}\p{Ll}+(?:-\p{Lu}\p{Ll}+)*(?:[ \u{a0}]\p{Lu}\p{Ll}+)?)(?:,[ \u{a0}]*(?:ул|пр-т|просп|пр-кт|пер|пл|вул|праспект|проспект|бул|б-р|наб|мкр|via|viale|piazza|corso)\b|,?[ \u{a0}][A-Z]{1,2}\d[A-Z\d]?[ \u{a0}]\d[A-Z]{2}\b|,[ \u{a0}][A-Z]{2}[ \u{a0}]\d{5}\b)",
        )
    });
    // "Sant'Ambrogio al Colle (BG)": the province in brackets shows a town.
    static PROVINCE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"\b(?P<v>\p{Lu}[\p{L}'’]+(?:[ \u{a0}-](?:(?:al|alla|allo|ai|di|del|della|dei|in|sul|sulla|d['’])[ \u{a0}])?\p{Lu}[\p{L}'’]+){0,3})[ \u{a0}]\([A-Z]{2}\)",
        )
    });
    // «2016 г. Иванов», «54 кв. м. Цена»: a year and metres are not towns.
    let unit = |at: usize| {
        let before = text[..at].trim_end();
        before.ends_with(|c: char| c.is_ascii_digit()) || before.ends_with("кв.") || before.ends_with("куб.")
    };
    let towns = TOWN.captures_iter(text).filter(|c| !unit(c.get(0).map_or(0, |m| m.start())));
    towns
        .chain(REGION.captures_iter(text))
        .chain(BESIDE.captures_iter(text))
        .chain(PROVINCE.captures_iter(text))
        .filter_map(|c| c.name("v"))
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
    r"(?:налогам|сборам|финансов|юстиции|здравоохранения|образования|науки|труда|социальной|защиты|обороны|внутренних|иностранных|дел|экономики|транспорта|коммуникаций|связи|информатизации|культуры|сельского|хозяйства|продовольствия|торговли|промышленности|архитектуры|строительства|энергетики|спорта|туризма|природных|ресурсов|охраны|окружающей|среды|антимонопольного|регулирования|чрезвычайным|ситуациям)",
    r"(?:падатках|зборах|фінансаў|юстыцыі|аховы|здароўя|адукацыі|працы|сацыяльнай|абароны|унутраных|замежных|спраў|эканомікі|транспарту|камунікацый|сувязі|інфарматызацыі|культуры|сельскай|гаспадаркі|харчавання|гандлю|прамысловасці|надзвычайных|сітуацыях)",
    r"(?:фінансів|юстиції|охорони|здоров['’]я|освіти|науки|праці|соціальної|політики|оборони|внутрішніх|закордонних|справ|економіки|інфраструктури|культури|аграрної|енергетики|цифрової|трансформації|надзвичайних|ситуацій)",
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
        // Any words may name the ministry when a date and a short number close the reference: a passport has a longer one.
        re(&format!(
            r"\b(?i:постановлени(?:е|я|ю|ем|и)|приказ(?:ом|а|у|е)?|пастанов(?:а|ы|е|ай|у)|загад(?:ам|а|у|зе)?|постанов(?:а|и|і|ою|у)|наказ(?:ом|у|і)?)\s+{state}(?:\s+[\p{{Ll}}'’-]+){{0,12}}\s+(?:от|ад|від)\s+{date}\s*№\s*\d{{1,4}}\b"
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
// «к/п 440-012» is the code of an office, not a clause.
static CLAUSE_REF: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:^|[^\p{L}/])(?:ст|статей|стать\p{L}*|статт\p{L}*|арт|артыкул\p{L}*|п|пп|пункт\p{L}*|подпункт\p{L}*|articles?|articol[oi]|artt?|sections?|clauses?|paragraphs?|commi?a?|§)\.?\s*(?P<n>\d{1,4}(?:\.\d{1,3}){0,3}(?:\s*(?:,|и|та|і|and|e|-|–)\s*\d{1,4}(?:\.\d{1,3}){0,3})*)",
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

/// Whether a number after «№» or «номер» is a number of a document. A school, a table and a clause are only counted.
fn is_reference(before: &str, label: &str, value: &str) -> bool {
    static COUNTED: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)(?:приложени|дадат|додат|таблиц|табліц|рис|мал|рисун|схем|пункт|раздел|форм|бланк|част|том|лист|страниц|экземпляр|экз|школ|больниц|бальніц|лікарн|поликлиник|паліклінік|поліклінік|гимнази|гімназі|лице|ліцэ|ліце|сад|садок|клиник|общежити|палат|кабинет|кабінет|аудитори|участ|отделени|аддзялен|відділен|отдел|цех|групп|груп|курс|этап|пример|вопрос|вариант|образ|schedule|annex|appendix|exhibit|table|figure|page|form|school|clause|item|question|ward|unit|room|part|allegat|tabella|pagina|scuola|sezione|art|articol|comma)\p{L}{0,4}\.?[ \u{a0}«\x22]*$",
        )
    });
    // The nineteenth meeting of a commission says nothing about anybody.
    static MEETING: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i)(?:протокол|пратакол|verbale|minutes)\p{L}{0,4}[ \u{a0}]*$"));
    let digits = value.chars().filter(char::is_ascii_digit).count();
    if digits < 3 && MEETING.is_match(before) {
        return false;
    }
    let sign = label.contains(['№', '#']) || label.len() <= 5 && label.to_lowercase().starts_with('n');
    if COUNTED.is_match(before) && digits < 5 {
        return false;
    }
    // A booking has few digits: "KQ7ZLM".
    if value.len() >= 5
        && value.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && value.contains(|c: char| c.is_ascii_uppercase())
    {
        return true;
    }
    // A row number at the start of a line: «№ 5».
    sign && !(before.trim().is_empty() && digits < 3 && value.chars().all(|c| c.is_ascii_digit()))
        || digits >= 3 && !is_year(value)
}

fn is_year(value: &str) -> bool {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:19|20)\d{2}(?:[-–/](?:(?:19|20)\d{2}|\d{2}))?$"));
    YEAR.is_match(value)
}

/// Whether a number without a label looks like an identifier: capital letters with digits, or seven digits and more.
fn is_code(before: &str, value: &str) -> bool {
    static STANDARD: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?i)^(?:ISO|IEC|EN|DIN|ICD|МКБ|МКХ|ГОСТ|СТБ|ТУ|ДСТУ|СНиП|ТКП|ОКРБ|COVID|SARS|HBA|UTC|GMT|CO|H)[-– ]?\d")
    });
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?i)\b(?:ISO|IEC|EN|DIN|ICD(?:-10)?|МКБ(?:-10)?|МКХ(?:-10)?|ГОСТ|СТБ|ТУ|ДСТУ|СНиП|ТКП|ОКРБ)[ \u{a0}]*$")
    });
    // «19.09-06.10», "12:30:15", «I21.4», «2-40 03 17».
    static PLAIN: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^(?:\d{1,2}[./]\d{2,4}(?:[-–]\d{1,2}[./]\d{2,4})?|\d{1,2}[./]\d{1,2}(?:[./]\d{2,4})?[-–]\d{1,2}[./]\d{1,2}(?:[./]\d{2,4})?|\d{1,2}(?::\d{2}){1,2}|[A-ZА-Я]\d{2}(?:\.\d{1,2})?|\d+[.,]\d+)$",
        )
    });
    let digits = value.chars().filter(char::is_ascii_digit).count();
    let capitals = value.chars().filter(|c| c.is_uppercase()).count();
    if value.contains(char::is_lowercase)
        || value.contains(',')
        || is_year(value)
        || PLAIN.is_match(value)
        || STANDARD.is_match(value)
        || LABEL.is_match(before)
    {
        return false;
    }
    if capitals == 0 {
        return digits >= 7;
    }
    // A scanner mixes letters and digits at random; a real short code has them in one or two groups.
    let kinds: Vec<bool> = value.chars().filter(|c| c.is_alphanumeric()).map(|c| c.is_ascii_digit()).collect();
    let turns = kinds.windows(2).filter(|w| w[0] != w[1]).count();
    digits >= 3 && digits + capitals >= 5 && (turns <= 2 || digits + capitals >= 10 && turns <= 8)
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
    find_near(text, speaks_of_money(text))
}

/// The same when the surroundings are known: `money` for a cell of a table with sums.
pub fn find_near(text: &str, money: bool) -> Vec<Finding> {
    let laws = laws(text);
    let mut out: Vec<Finding> = Vec::new();
    let add = |out: &mut Vec<Finding>, range: Range<usize>, kind: Kind| {
        if !range.is_empty() && !out.iter().any(|f| overlaps(&f.range, &range)) {
            out.push(Finding::new(range, kind));
        }
    };
    let mut sums = Some(sums(text, money));
    for (kind, rule) in RULES.iter() {
        // Sums come before bare numbers with a label, but after phones, dates and accounts.
        if rule.as_str().starts_with(SUMS_BEFORE) {
            for r in sums.take().into_iter().flatten() {
                if !laws.iter().any(|l| overlaps(l, &r)) {
                    add(&mut out, r, Kind::Amount);
                }
            }
        }
        for c in rule.captures_iter(text) {
            let range = c.name("v").or(c.get(0)).expect("there is a match").range();
            let labelled = c.name("v").is_some();
            let in_law =
                (law_covers(*kind) || labelled && *kind == Kind::DocNumber) && laws.iter().any(|l| overlaps(l, &range));
            let whole = c.get(0).map_or(0, |m| m.start());
            let ordinary = *kind == Kind::DocNumber
                && labelled
                && (!is_reference(&text[..whole], &c[0][..range.start - whole], &text[range.clone()])
                    || structure(text).iter().any(|s| s.start <= range.start && range.end <= s.end));
            // A postcode is found together with the town after it.
            let range =
                if *kind == Kind::Address && !labelled && text[range.clone()].starts_with(|c: char| c.is_ascii_digit())
                {
                    let digits = text[range.clone()].chars().take_while(char::is_ascii_digit).count();
                    range.start..range.start + digits
                } else {
                    range
                };
            // «41-27-19» and «05-01/1184» are written like dates, but there are no such days.
            let shown = &text[range.clone()];
            let numeric = *kind == Kind::Date && !shown.contains(char::is_alphabetic);
            // Nor is «05-11/2816»: its marks differ.
            let marks: Vec<char> = shown.chars().filter(|c| !c.is_ascii_digit()).collect();
            if numeric && (crate::lang::dates(shown).is_empty() || marks.windows(2).any(|m| m[0] != m[1])) {
                continue;
            }
            if !in_law && !ordinary {
                add(&mut out, range, *kind);
            }
        }
    }
    for range in logins(text) {
        add(&mut out, range, Kind::Other);
    }
    let structure = structure(text);
    for m in ANY_DIGIT.find_iter(text) {
        let range = m.range();
        // Clause numbers and references are not even ordinary numbers.
        let skip = structure.iter().any(|s| s.start <= range.start && range.end <= s.end)
            || laws.iter().any(|l| l.start <= range.start && range.end <= l.end);
        if skip {
            continue;
        }
        // What is already found is left alone, but the tails around it get their own kind.
        let mut pos = range.start;
        let known = out.iter().map(|f| f.range.clone()).chain(laws.iter().cloned());
        let mut inside: Vec<_> = known.filter(|r| overlaps(r, &range)).collect();
        inside.sort_by_key(|r| r.start);
        for r in inside.into_iter().chain(std::iter::once(range.end..range.end)) {
            if r.start > pos && text[pos..r.start].chars().any(char::is_alphanumeric) {
                let kind = if is_code(&text[..pos], &text[pos..r.start]) { Kind::DocNumber } else { Kind::Number };
                out.push(Finding::new(pos..r.start, kind));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_with_a_point_is_no_sum_only_when_cents_follow_a_comma() {
        let found = |text: &str| sums(text, true).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>();
        assert!(!found("27.10 card 1 412,66").contains(&"27.10".to_string()));
        for text in ["Total 10,000.00 fee 12.10", "Paid 1,250.00 USD, tax 12.10", "Fee 12.10 of 10,000"] {
            assert!(found(text).contains(&"12.10".to_string()), "{text}: {:?}", found(text));
        }
    }
}
