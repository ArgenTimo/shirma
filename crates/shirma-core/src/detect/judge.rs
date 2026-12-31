//! Decides whether a word can point at somebody. The model is small: it calls headings, subjects and rubbish from bad
//! scans names. What it says is only a hint, and these checks have the last word.

use super::{ROLES, SELLER, is_capitalised, is_cyrillic, is_role, stem, words};
use crate::mock;
use crate::rules::{self, Kind, overlaps};
use regex::Regex;
use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::LazyLock;

/// Words seen in small letters somewhere in the document are ordinary words there.
pub(super) struct Lower(BTreeSet<String>);

impl Lower {
    pub fn new<'a>(texts: impl Iterator<Item = &'a str>) -> Self {
        let mut out = BTreeSet::new();
        for text in texts {
            // «melnikova85», "r.melnikova": a part of a login or an address is not a word.
            let joint = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit() || matches!(c, '_' | '@'));
            let whole = |w: &Range<usize>| {
                !joint(text[w.end..].chars().next())
                    && !joint(text[..w.start].chars().next_back())
                    && !(text[..w.start].ends_with('.') && text[..w.start - 1].ends_with(char::is_alphanumeric))
            };
            let small =
                words(text).into_iter().filter(whole).map(|w| &text[w]).filter(|w| w.starts_with(char::is_lowercase));
            out.extend(small.map(stem));
        }
        Self(out)
    }

    pub fn has(&self, word: &str) -> bool {
        self.0.contains(&stem(word))
    }
}

/// The base for comparing with the lists: Latin words also lose the plural or the last vowel.
fn base(word: &str) -> String {
    let s = stem(word);
    if is_cyrillic(&s) || s.chars().count() < 5 {
        return s;
    }
    s.trim_end_matches('s').trim_end_matches(['a', 'e', 'i', 'o', 'à']).to_string()
}

/// Ordinary words of documents: headings, institutions, professions, subjects, months, roles.
pub(super) fn is_common(word: &str) -> bool {
    is_listed(word) || is_head(word) || abstract_shape(word) || after_article(word).is_some_and(abstract_shape)
}

/// Heads of columns, labels, courses. Compared letter by letter: by the base "Marco" would be the "marca" of a stamp.
/// Only long Cyrillic words are recognised in other cases too.
fn is_head(word: &str) -> bool {
    static HEADS: LazyLock<BTreeSet<&str>> =
        LazyLock::new(|| include_str!("../heads.txt").split_whitespace().collect());
    static STEMS: LazyLock<BTreeSet<String>> =
        LazyLock::new(|| HEADS.iter().filter(|w| is_cyrillic(w)).map(|w| stem(w)).collect());
    let low = word.to_lowercase();
    let known = |w: &str| HEADS.contains(w) || is_cyrillic(w) && w.chars().count() >= 7 && STEMS.contains(&stem(w));
    (known(&low) || after_article(&low).is_some_and(known)) && mock::known_name(word).is_none()
}

/// Abbreviations of numbers, registers and marks: «ЄКТС», "CCIAA". Only in capitals: "Rea" is a surname.
pub(super) fn is_code(word: &str) -> bool {
    static CODES: LazyLock<BTreeSet<&str>> =
        LazyLock::new(|| include_str!("../codes.txt").split_whitespace().collect());
    CODES.contains(word)
}

/// Frequent Italian surnames that have the base of an ordinary word: "conto", "corso".
pub(super) fn is_frequent_surname(word: &str) -> bool {
    ["conti", "conte", "longo", "corsi", "medici", "marchi"].contains(&word.to_lowercase().as_str())
}

/// A common noun or an adjective of a dictionary, which is not known as a surname, a first name or a town. Weaker than
/// [`is_common`]: a shop may be called by such a word, so a person is asked and nothing is dropped in silence.
pub(super) fn is_dictionary(word: &str) -> bool {
    static WORDS: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("../nouns.txt").lines().collect());
    let known = |w: &str| WORDS.binary_search(&w).is_ok();
    let low = word.to_lowercase();
    (is_frequent_surname(word) || known(&low) || after_article(&low).is_some_and(known))
        && mock::known_name(word).is_none()
}

/// «DELL'ATTO»: the article does not count.
fn after_article(word: &str) -> Option<&str> {
    word.split_once(['\'', '’']).filter(|(article, _)| article.chars().count() <= 5).map(|(_, w)| w)
}

fn is_listed(word: &str) -> bool {
    static BASES: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
        let lists = [include_str!("../common.txt"), include_str!("../generic.txt")];
        let words = lists.iter().flat_map(|l| l.split_whitespace());
        // The whole word too: «горисполком» ends like a case form, and «горисполкома» does not.
        words.chain(ROLES).chain(SELLER).flat_map(|w| [base(w), w.to_string()]).collect()
    });
    let known = |w: &str| {
        !is_frequent_surname(w) && BASES.contains(&base(w)) || is_institution(w) || is_role(w) || mock::keeps(w)
    };
    known(word) || after_article(word).is_some_and(known)
}

/// Endings of notions and qualities, which no surname has: «-ение», «-ость», «-логия», "-tion", "-zione".
pub(super) fn abstract_shape(word: &str) -> bool {
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x)^\p{L}{2,}(?:
            (?:ени|ани|яни|ити|яти|стви|ци|логи|графи|метри|скопи|томи|терапи|эктоми|патологи)(?:е|я|ю|ем|и|ей|ям|ях|ями|й)
            |(?:ость|ости|остью|остей|ство|ства|ству|ством|стве)|(?:ов|юв)ано
            |(?:ическ|тельн|ированн|ационн|иальн|ональн)(?:ый|ий|ая|яя|ое|ее|ые|ие|ого|его|ой|ей|ому|ему|ым|им|ых|их|ую|ыми|ими|ом|ем)
            |(?:енн|анн|цы|логі|графі|тэрапі)(?:е|я|ю|ем|і|ей)|(?:асць|асці|асцю|ства|ству|ствам|стве)|ічн(?:ы|ая|ае|ага|аму|ай|ую|ым)
            |(?:енн|анн|інн)(?:я|ю|ям|і)|(?:ці|логі|графі|терапі)(?:я|ї|ю|єю|й)|(?:ість|ості|істю|ство|ства|ству|ством|стві)
            |ічн(?:ий|а|е|ого|ому|ій|ої|у|им|их|і)|альн(?:ий|а|е|ого|ому|ій|ої|у|им|их|і)
            |(?:tion|sion|ship|ology|ography|ectomy|oscopy|itis|osis|emia|aemia|ical|ively)s?
            |zion[ei]|ament[oi]|iment[oi]|ologi[ae]|ità|logic[oahie]+)$",
        )
        .expect("valid rule")
    });
    // «Евгения», «Марианне», «Патриция»: names with such an ending.
    const NAMES: &str = "евген ксени арсени мелани мелані стефани стефані ефреми анани вениами патрици патриці летици венеци венеці \
        греци лукреци фелици феліці вікенці викенти марианн маріанн сюзанн иоганн йоханн роксанн жанн лоренци лаврент терент клемент инокент";
    let w = word.to_lowercase();
    w.chars().count() >= 6
        && SHAPE.is_match(&w)
        && mock::known_name(word).is_none()
        && !NAMES.split_whitespace().any(|n| w.starts_with(n))
}

/// «Белорусский», «Российской»: these adjectives belong to a country, not to a place in it.
pub(super) fn is_national(word: &str) -> bool {
    const LIST: &str = "белорусск российск русск украинск итальянск европейск польск литовск латвийск немецк американск \
        английск французск союзн республиканск беларуск расійск украінск італьянск еўрапейск українськ російськ \
        білоруськ італійськ європейськ польськ евразийск еўразійск";
    let w = word.to_lowercase();
    LIST.split_whitespace().any(|l| w.strip_prefix(l).is_some_and(|rest| rest.chars().count() <= 3))
}

/// Posts that are frequent surnames: «Майстер», «Писарь».
pub(super) fn is_listed_trade(word: &str) -> bool {
    const LIST: &str = " мастер майстер майстар маистер ";
    LIST.contains(&format!(" {} ", word.to_lowercase()))
}

/// Letters that a scanner could not read: capitals inside a word, two alphabets in one word, no vowels.
pub(super) fn is_rubbish(word: &str) -> bool {
    static MIXED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Ll}\p{Lu}").expect("valid rule"));
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:Mc|Mac|De|Di|Da|La|Le|Lo|Van|Fitz|Del|Della|O['’])\p{Lu}\p{Ll}+$").expect("valid rule")
    });
    // «ПриватБанк» is written like this on purpose.
    static BRAND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\p{Lu}\p{Ll}{2,}(?:Банк|Бизнес|Бізнес|Инвест|Інвест|Строй|Буд|Пром|Торг|Сервис|Сервіс|Сэрвіс|Телеком|Трейд|Груп|Bank|Tech|Soft|Trade|Group)\p{Ll}{0,3}$")
            .expect("valid rule")
    });
    if BRAND.is_match(word) {
        return false;
    }
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    let cyrillic = word.chars().filter(|c| crate::lang::is_cyrillic(*c)).count();
    let vowel = |c: char| "аеёиоуыэюяіїєўaeiouyàèéìíòóùúäöüı".contains(c);
    let low = word.to_lowercase();
    // "Goldschmidt": three letters for one sound.
    let sounds = low.replace("sch", "s");
    let run =
        sounds.split(vowel).map(|r| r.chars().filter(|c| c.is_alphabetic() && *c != 'ь').count()).max().unwrap_or(0);
    cyrillic > 0 && cyrillic < letters
        || MIXED.is_match(word) && !PREFIX.is_match(word) && !word.contains(['\'', '’'])
        || letters >= 4 && !low.contains(vowel)
        || run >= 6
}

/// A capitalised word that is not known as an ordinary one.
pub(super) fn is_name_like(word: &str, lower: &Lower) -> bool {
    is_capitalised(word)
        && word.chars().count() >= 2
        && !is_common(word)
        && !is_code(word)
        && !is_national(word)
        && !is_rubbish(word)
        && !lower.has(word)
}

/// The form itself says "a person": a known first name, a patronymic or a typical ending of a surname.
pub(super) fn is_person_shape(word: &str) -> bool {
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x)^\p{L}{2,}(?:
            (?:ов|ев|ёв|ин|ын|ін|їн|аў|оў|еў|ёў)(?:а|у|ым|им|ом|е|ой|ою|ої|ай|аю|ій|ім)?
            |(?:ск|цк|ськ|цьк|зьк)(?:ий|ого|ому|им|ом|ая|ой|ую|і|ага|аму|ім|ай|ій|а|ої|у|ою)
            |(?:енк|ейк|айк|очк)[оа]|(?:чук|щук|юк|ук|як|ик|ік|ич|іч|ыч|евич|ович|эвіч|авіч|евіч|ець|ец|ко|ло|ян|дзе|швили|ильд?)(?:а|у|ом|ем|е|і)?
            )$",
        )
        .expect("valid rule")
    });
    let low = word.to_lowercase();
    word.chars().count() >= 4 && is_cyrillic(word) && SHAPE.is_match(&low) || mock::known_name(word).is_some()
}

/// English first names that are ordinary words too: «Mark Hall» is not a mark.
fn is_also_a_name(word: &str) -> bool {
    const LIST: &str = "mark grace dean may june april august art bill will faith hope joy rose victor angel christian \
        frank rich pat sue guy king prince judge miles chase page price rector marina gloria vera nova maestra";
    let w = word.to_lowercase();
    LIST.split_whitespace().any(|l| l == w)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    /// These parts of the quote are data.
    Hide(Vec<(Kind, Range<usize>)>),
    /// It looks like a name, but may be an ordinary word: a person decides.
    Ask(Vec<Range<usize>>),
    /// Ordinary words.
    Drop,
}

/// What to do with a quote of the model. `alone`: the quote stands only where any word is capitalised.
pub(super) fn judge(kind: Kind, quote: &str, lower: &Lower, alone: bool) -> Verdict {
    let public = rules::public(quote);
    let open = |w: &Range<usize>| public.iter().any(|p| overlaps(&p.range, w));
    let all = words(quote);
    let named: Vec<Range<usize>> =
        all.iter().filter(|w| !open(w) && is_name_like(&quote[(*w).clone()], lower)).cloned().collect();
    let hide = |list: Vec<Range<usize>>, kind| {
        if list.is_empty() { Verdict::Drop } else { Verdict::Hide(list.into_iter().map(|r| (kind, r)).collect()) }
    };
    // «melnikova85»: a login, whatever the model calls it.
    if !quote.contains(char::is_whitespace) && rules::is_login(quote) {
        return hide(one(0..quote.len()), Kind::Other);
    }
    // "Carica", "Quota in Euro": heads of a table that the model takes for names.
    let marked = quote.contains(['«', '»', '"', '“', '”', '„'])
        || kind == Kind::Address && quote.contains(|c: char| c.is_ascii_digit())
        || rules::legal_form(quote).is_some()
        || !rules::initials(quote).is_empty()
        || all.iter().any(|w| mock::known_name(&quote[w.clone()]).is_some());
    if !marked && !named.is_empty() && named.iter().all(|w| is_dictionary(&quote[w.clone()])) {
        return Verdict::Ask(joined(quote, &named));
    }
    match kind {
        Kind::Org => {
            let mut parts = identifying(quote, lower);
            // «ООО ромашка»: the only case when a word in small letters is hidden, both the form and the model say so.
            if let (true, Some(form), [name]) = (parts.is_empty(), rules::legal_form(quote), &all[1.min(all.len())..])
                && form.start == 0
                && !is_common(&quote[name.clone()])
            {
                parts.push(name.clone());
            }
            hide(parts, Kind::Org)
        }
        Kind::Address => {
            let street = !rules::addresses(quote).is_empty();
            if street || !named.is_empty() && quote.contains(|c: char| c.is_ascii_digit()) {
                hide(one(0..quote.len()), Kind::Address)
            } else {
                hide(joined(quote, &named), Kind::City)
            }
        }
        Kind::Person if quote.trim_matches(['«', '»', '"', '“', '”', '„']).contains(['«', '»', '"', '“', '”', '„']) => {
            judge(Kind::Org, quote, lower, alone)
        }
        Kind::Person if cut_by_words(quote).len() > 1 => {
            let (mut sure, mut maybe) = (vec![], vec![]);
            for piece in cut_by_words(quote) {
                let at = |r: Range<usize>| piece.start + r.start..piece.start + r.end;
                match judge(kind, &quote[piece.clone()], lower, alone) {
                    Verdict::Hide(list) => sure.extend(list.into_iter().map(|(k, r)| (k, at(r)))),
                    Verdict::Ask(list) => maybe.extend(list.into_iter().map(at)),
                    Verdict::Drop => {}
                }
            }
            match (sure.is_empty(), maybe.is_empty()) {
                (false, _) => Verdict::Hide(sure),
                (true, false) => Verdict::Ask(maybe),
                _ => Verdict::Drop,
            }
        }
        Kind::Person => {
            // Two words with a first name or a patronymic are a person even if the words are ordinary («Мороз Вера»).
            let capital: Vec<&Range<usize>> = all.iter().filter(|w| is_capitalised(&quote[(*w).clone()])).collect();
            let given = capital.iter().any(|w| {
                let w = &quote[(*w).clone()];
                mock::known_name(w).is_some() || is_patronymic(w)
            });
            let initials = !rules::initials(quote).is_empty();
            // "De Martini": the particle is a part of the surname.
            let particle = |r: &Range<usize>| {
                let after = capital.iter().find(|w| w.start >= r.end).map(|w| &quote[(*w).clone()]);
                ["de", "di", "da", "del", "della", "dalla", "lo", "la"]
                    .contains(&quote[r.clone()].to_lowercase().as_str())
                    && after.is_some_and(|w| !is_common(w))
            };
            let leading = |w: &&&Range<usize>| {
                let own = &quote[(**w).clone()];
                is_common(own) && !is_also_a_name(own) && mock::known_name(own).is_none() && !particle(w)
            };
            let posts = capital.iter().take_while(leading).count();
            let rest = &capital[posts..];
            if named.is_empty() && !(given && rest.len() >= 2) && !(initials && !rest.is_empty()) {
                // «Роман», "Grace": a first name that is also a word. In the middle of a sentence it is a person.
                return match rest.first() {
                    Some(w) if given && alone => Verdict::Ask(one((**w).clone())),
                    Some(w) if given => hide(one((**w).clone()), Kind::Person),
                    _ => Verdict::Drop,
                };
            }
            let (Some(first), Some(last)) = (rest.first(), rest.last()) else { return Verdict::Drop };
            if rest.iter().any(|w| is_rubbish(&quote[(**w).clone()])) {
                return Verdict::Drop;
            }
            // Initials before or after the surname belong to it.
            let from = if posts == 0 { quote.len() - quote.trim_start().len() } else { first.start };
            let to = if initials { quote.trim_end().len().max(last.end) } else { last.end };
            let sure = rest.iter().filter(|w| w.len() > 2).count() >= 2
                || initials
                || !alone
                || is_person_shape(&quote[(*first).clone()]);
            if sure { hide(one(from..to), Kind::Person) } else { Verdict::Ask(one(from..to)) }
        }
        Kind::City => hide(joined(quote, &named), Kind::City),
        _ => {
            let whole = all.iter().filter(|w| is_capitalised(&quote[(*w).clone()])).count();
            if named.is_empty() || whole == 0 || named.len() * 2 < all.len() {
                Verdict::Drop
            } else {
                hide(joined(quote, &named), kind)
            }
        }
    }
}

/// «Иванов при участии Петрова» is two names: an ordinary word in small letters is never a part of one.
fn cut_by_words(quote: &str) -> Vec<Range<usize>> {
    let parts = without_labels(quote);
    if parts.len() > 1 {
        let moved = |p: Range<usize>| {
            cut_by_words(&quote[p.clone()])
                .into_iter()
                .map(move |r| r.start + p.start..r.end + p.start)
                .collect::<Vec<_>>()
        };
        return parts.into_iter().flat_map(moved).collect();
    }
    const PARTS: [&str; 12] = ["де", "ван", "фон", "дер", "ла", "эль", "аль", "бен", "ибн", "оглы", "кызы", "заде"];
    let mut out = Vec::new();
    let mut from = 0;
    for w in words(quote) {
        let word = &quote[w.clone()];
        let short = word.chars().count() <= 3 && is_cyrillic(word);
        if word.chars().all(char::is_lowercase) && (short || is_common(word)) && !PARTS.contains(&word) {
            out.push(from..w.start);
            from = w.end;
        }
    }
    out.push(from..quote.len());
    // Unknown words in small letters before the name are left out too.
    out.into_iter().filter_map(|r| Some(r.start + quote[r.clone()].find(char::is_uppercase)?..r.end)).collect()
}

/// «КОВАЛЬ Ім'я ОРИНА»: the labels of a form in one line stay; the names between them are returned.
pub(super) fn without_labels(quote: &str) -> Vec<Range<usize>> {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)[\s:]*\b(?:фамилия|имя|отчество|прізвище|ім['’ʼ]я|по батькові|прозвішча|імя(?: па бацьку)?|surname|forename|cognome|nome)\b[\s:]*")
            .expect("valid rule")
    });
    let mut out = Vec::new();
    let mut from = 0;
    for label in LABEL.find_iter(quote) {
        out.push(from..label.start());
        from = label.end();
    }
    out.push(from..quote.len());
    out
}

pub(super) fn is_patronymic(word: &str) -> bool {
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\p{L}{2,}(?:[оеёая]в[иі]ч|[ії]ч|ьич|[оеё]вн|ичн|інічн|[аоеёя]ўн|[ії]вн)(?:|а|у|і|и|е|о|ы|ой|ою|ай|аю|ом|ем|ам|еві|ові|ю)$")
            .expect("valid rule")
    });
    SHAPE.is_match(&word.to_lowercase())
}

/// Neighbouring words as one place: «Старая Крушня», "Bassano del Grappa", «Івано-Франківськ».
fn joined(text: &str, list: &[Range<usize>]) -> Vec<Range<usize>> {
    static GAP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[\s\u{a0}]*[-–&+.][\s\u{a0}]*|[\s\u{a0}]+|['’]|[\s\u{a0}]+(?i:and|e|al|alla|del|della|dei|degli|delle|dell['’]|di|de|on|upon|на|и|і|та)[\s\u{a0}]+)$")
            .expect("valid rule")
    });
    let mut out: Vec<Range<usize>> = Vec::new();
    for w in list {
        match out.last_mut() {
            Some(last) if GAP.is_match(&text[last.end..w.start]) => last.end = w.end,
            _ => out.push(w.clone()),
        }
    }
    out
}

/// Kinds of institutions. A name with such a word inside consists of generic words and, maybe, one of a place.
pub(super) fn is_institution(word: &str) -> bool {
    const LIST: &str = "университет институт академия колледж техникум училище школа гимназия лицей сад суд больница \
        поликлиника црб ркб гкб клиника госпиталь диспансер амбулатория санаторий роддом отдел отделение управление инспекция таможня \
        прокуратура комитет комиссия администрация исполком горисполком райисполком облисполком сельсовет контора загс ровд \
        рувд гровд увд умвд мвд область район край округ центр департамент завод комбинат фабрика музей театр библиотека \
        універсітэт інстытут акадэмія каледж вучылішча гімназія ліцэй бальніца паліклініка клініка упраўленне аддзел аддзяленне \
        інспекцыя мытня пракуратура адміністрацыя райвыканкам гарвыканкам аблвыканкам сельсавет раус вобласць раён цэнтр \
        університет інститут академія коледж гімназія ліцей лікарня поліклініка клініка відділ відділення управління інспекція \
        митниця прокуратура адміністрація рада область район центр міськрада облрада \
        university institute academy college school hospital clinic surgery infirmary court council authority library museum \
        università istituto accademia scuola liceo ospedale clinica tribunale comune provincia regione prefettura questura procura";
    static STEMS: LazyLock<BTreeSet<String>> =
        LazyLock::new(|| LIST.split_whitespace().flat_map(|w| [stem(w), w.to_string()]).collect());
    STEMS.contains(&stem(word))
}

/// The words that tell one organisation from another: «Полесский» of «Полесский государственный колледж»,
/// the whole title of ООО «Ромашка». Generic words stay, so that the text is translated naturally.
pub(super) fn identifying(org: &str, lower: &Lower) -> Vec<Range<usize>> {
    static QUOTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[«“„\x22](?P<in>[^»”\x22]{2,120})[»”“\x22]").expect("valid rule"));
    let legal = rules::legal_form(org);
    let public = rules::public(org);
    let shut = |r: &Range<usize>| public.iter().any(|p| overlaps(&p.range, r));
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut titles: Vec<Range<usize>> = Vec::new();
    for c in QUOTED.captures_iter(org) {
        let (Some(whole), Some(inner)) = (c.get(0), c.name("in")) else { continue };
        titles.push(whole.range());
        let list = words(inner.as_str());
        let word = |w: &Range<usize>| &inner.as_str()[w.clone()];
        let capital = list.first().is_some_and(|w| is_capitalised(word(w)));
        let ordinary =
            list.iter().all(|w| is_common(word(w)) || word(w).starts_with(char::is_lowercase) && lower.has(word(w)));
        let role = list.iter().all(|w| is_role(word(w)));
        if list.iter().any(|w| is_institution(word(w))) {
            out.extend(
                plain(inner.as_str(), lower).into_iter().map(|r| inner.start() + r.start..inner.start() + r.end),
            );
        } else if !role && (legal.is_some() || capital && !ordinary) {
            // "Vetreria Montalbano S.r.l.": the legal form inside the quotation marks stays.
            match rules::legal_form(inner.as_str()) {
                Some(form) if form.start > 0 => out.push(inner.start()..inner.start() + form.start),
                _ => out.push(whole.range()),
            }
        }
    }
    let free = |r: &Range<usize>| !titles.iter().any(|t| overlaps(t, r)) && !shut(r);
    match legal {
        // "Harrowgate Marine Supplies Ltd": with a legal form even ordinary words are a name.
        Some(form) if titles.is_empty() => {
            let side = if form.start > 0 { 0..form.start } else { form.end..org.len() };
            let list: Vec<Range<usize>> = words(&org[side.clone()])
                .into_iter()
                .map(|w| side.start + w.start..side.start + w.end)
                .skip_while(|w| !is_capitalised(&org[w.clone()]) || ["The", "Company"].contains(&&org[w.clone()]))
                .collect();
            // "Salary Pennine Orthotics Limited": an ordinary word before a real name is not a part of it.
            let real = list.iter().position(|w| is_name_like(&org[w.clone()], lower)).unwrap_or(0);
            let list = &list[real..];
            if let (Some(a), Some(b)) = (list.first(), list.iter().rfind(|w| is_capitalised(&org[(*w).clone()])))
                && !(a.start..b.end).is_empty()
                && !list.iter().any(|w| is_rubbish(&org[w.clone()]))
            {
                let bank = list.iter().any(|w| is_generic_firm(&org[w.clone()]));
                let named = plain(org, lower);
                if bank && !named.is_empty() { out.extend(named) } else { out.push(a.start..b.end) }
            }
        }
        _ => out.extend(plain(org, lower).into_iter().filter(free)),
    }
    out.sort_by_key(|r| r.start);
    out
}

/// «Northmere Savings Bank plc»: the kind of business is said in the open.
fn is_generic_firm(word: &str) -> bool {
    const LIST: [&str; 9] =
        ["bank", "банк", "банка", "banca", "hospital", "university", "insurance", "assurance", "college"];
    LIST.contains(&word.to_lowercase().as_str())
}

fn plain(text: &str, lower: &Lower) -> Vec<Range<usize>> {
    let public = rules::public(text);
    let named: Vec<Range<usize>> = words(text)
        .into_iter()
        .filter(|w| !public.iter().any(|p| overlaps(&p.range, w)) && is_name_like(&text[w.clone()], lower))
        .collect();
    joined(text, &named)
}

/// Institutions named after a place, found without the model: «Лидская центральная районная больница»,
/// «Советским РОВД», «Слонімскага райвыканкама», "Oakhampton General Hospital", "Tribunale di Rovigo".
pub(super) fn institutions(text: &str, lower: &Lower) -> Vec<Range<usize>> {
    static PLACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^\p{L}{2,}(?:(?:ск|цк|ськ|цьк|зьк)(?:ий|и|і|ого|ому|им|ім|ом|ая|а|ой|ую|у|ою|ої|ій|ага|аму|ым|ай|аю|ое|ае|е)|н(?:ий|ый|ого|ому|им|ым|ом|ая|ой|ую|ої|ій|ага|аму|ай))$")
            .expect("valid rule")
    });
    static OF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i:\b(?:University|College|City|Borough|County|Municipality|Diocese|Tribunale|Comune|Provincia|Procura|Questura|Prefettura|Corte d['’]Appello|Studi|Università|Ospedale|Filiale|Agenzia))\s+(?i:of|di|de)\s+(?P<v>\p{Lu}[\p{L}'’-]+(?:\s+(?:(?i:del|della|dei|di|al|alla|on|upon)\s+)?\p{Lu}[\p{L}'’-]+){0,3})")
            .expect("valid rule")
    });
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?i:имени|им\.|імя|імені|ім\.|intitolat[oa] a)\s*(?P<v>(?:\p{Lu}\.\s?){0,2}\p{Lu}[\p{L}'’-]+(?:\s+\p{Lu}[\p{L}'’-]+){0,2})")
            .expect("valid rule")
    });
    // «фирма Ромашка», "la ditta Ceccon".
    static FIRM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?i:фирм\p{L}|компани\p{L}|предприяти\p{L}|фірм\p{L}|кампані\p{L}|компані\p{L}|прадпрыемств\p{L}|підприємств\p{L}|ditta|società|impresa)[ \u{a0}]+(?P<v>\p{Lu}[\p{L}'’-]+(?:[ \u{a0}]\p{Lu}[\p{L}'’-]+){0,2})")
            .expect("valid rule")
    });
    let mut out = Vec::new();
    let all = words(text);
    for (i, w) in all.iter().enumerate() {
        let word = &text[w.clone()];
        let latin = !is_cyrillic(word);
        // «Зарічний районний суд»: looks like an ordinary adjective, but a district has a name.
        let district = all.get(i + 1).is_some_and(|n| {
            let next = text[n.clone()].to_lowercase();
            ["район", "раён", "міськ", "городск", "гарадск"].iter().any(|k| next.starts_with(k))
        });
        if !is_capitalised(word)
            || is_listed(word)
            || !district && is_common(word)
            || is_national(word)
            || is_rubbish(word)
        {
            continue;
        }
        if !latin && !PLACE.is_match(word) || latin && lower.has(word) {
            continue;
        }
        // Only generic words may stand between the name and the kind of the institution.
        let mut end = w.end;
        for next in all.iter().skip(i + 1).take(7) {
            let kind = &text[next.clone()];
            let near = text[end..next.start].chars().all(|c| matches!(c, ' ' | '\u{a0}' | '-' | '«' | '"' | '“'));
            if !near || !latin && !is_common(kind) && !is_institution(kind) && !kind.starts_with(char::is_lowercase) {
                break;
            }
            if is_institution(kind) && (!latin || is_capitalised(kind)) {
                out.push(w.clone());
                break;
            }
            if latin && !is_common(kind) {
                break;
            }
            end = next.end;
        }
    }
    for c in OF.captures_iter(text).chain(NAMED.captures_iter(text)).chain(FIRM.captures_iter(text)) {
        if let Some(v) = c.name("v") {
            out.extend(plain(v.as_str(), lower).into_iter().map(|r| v.start() + r.start..v.start() + r.end));
        }
    }
    out
}

/// «Лечебное дело», «Продавец», «Об образовании»: a title in quotation marks made of ordinary words of documents.
pub(super) fn is_generic_title(quoted: &str) -> bool {
    let list = words(quoted);
    list.iter().any(|w| is_institution(&quoted[w.clone()])) || list.iter().all(|w| is_common(&quoted[w.clone()]))
}

/// «Сергеевич», «Іванавічам»: surnames end like this too.
pub(super) fn is_patronymic_of_a_man(word: &str) -> bool {
    let low = word.to_lowercase();
    is_patronymic(word) && ["вич", "віч", "іч", "ич"].iter().any(|e| low.contains(e))
}

/// «Крымінальнага», «Складская»: an adjective, and not one that surnames are made of.
pub(super) fn is_quality(word: &str) -> bool {
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\p{L}{3,}[нлтвр](?:ый|ий|ы|ая|ое|ае|ые|ыя|ого|ага|ому|аму|ым|им|ых|их|ую|ої|ої|ій|ною|ою|ай|ой)$")
            .expect("valid rule")
    });
    SHAPE.is_match(&word.to_lowercase()) && !is_person_shape(word) && !is_patronymic(word)
}

pub(super) fn one(range: Range<usize>) -> Vec<Range<usize>> {
    std::iter::once(range).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words of drawings and certificates. "Top" and "View" are not among them: 578 and 297 people in the US Census.
    #[test]
    fn words_of_drawings_are_ordinary_and_nobody_is_called_so() {
        let lower = Lower::new(std::iter::empty());
        for w in ["Виробник", "Одержувача", "СВОДНЫЙ", "Сертификата", "Диаграмма", "НАЧАЛО", "УТЕРЯН", "PTFE"]
        {
            assert!(!is_name_like(w, &lower), "{w}");
            assert!(mock::known_name(w).is_none() && !super::super::labels::is_surname(w), "{w} is a name");
        }
        // Surnames with the same beginning.
        for w in ["Начальский", "Утёсов", "Сводников", "Ptfe"] {
            assert!(is_name_like(w, &lower), "{w}");
        }
    }

    #[test]
    fn names_with_endings_of_notions_are_names() {
        let lower = Lower::new(std::iter::empty());
        for w in [
            "Евгения",
            "Арсений",
            "Ксения",
            "Мелания",
            "Патриция",
            "Марианне",
            "Котельников",
            "Метельский",
            "Whitstable",
            "Inverness",
            "Clement",
            "Галеева",
            "ПриватБанк",
            "Мельниковой",
            "Rowan",
            "Зубрицкая",
            "O'Hara",
        ] {
            assert!(is_name_like(w, &lower), "{w}");
        }
        for w in [
            "Университет",
            "Метеорология",
            "Образования",
            "Медицинский",
            "Hospital",
            "Regulation",
            "Ректору",
            "Договор",
            "Беларускай",
            "Спецыяльнасць",
            "Освіти",
            "Dipartimento",
            "вЫевдооммолсен",
            "Сентября",
            "Практики",
        ] {
            assert!(!is_name_like(w, &lower), "{w}");
        }
    }
}
