//! Combines findings across the whole document: rules + model + a search for the same data elsewhere.

use crate::docx::Paragraph;
use crate::lang::distance;
use crate::rules::{self, Finding, Kind, overlaps};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::LazyLock;

const PAGE_CHARS: usize = 2500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindError {
    Unavailable,
    BadAnswer,
}

pub trait Finder {
    /// Exact quotes from the page.
    fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError>;
}

#[derive(Debug, Default)]
pub struct Detection {
    /// Findings by paragraph, in order, without overlaps.
    pub findings: Vec<Vec<Finding>>,
    /// Places a person should look at.
    pub doubts: Vec<(usize, Range<usize>)>,
    /// Paragraphs of the pages where the model gave no reliable answer.
    pub unchecked_pages: Vec<Range<usize>>,
}

/// Splits the document into pages: by Word's markup, and long ones by size as well.
pub fn pages(ps: &[Paragraph]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, p) in ps.iter().enumerate() {
        let len = p.text.chars().count();
        if i > start && (p.page_break_before || p.part != ps[start].part || size + len > PAGE_CHARS) {
            out.push(start..i);
            (start, size) = (i, 0);
        }
        size += len + 1;
    }
    if start < ps.len() {
        out.push(start..ps.len());
    }
    out
}

pub fn detect(ps: &[Paragraph], finder: &mut dyn Finder, mut progress: impl FnMut(usize, usize)) -> Detection {
    let mut d = Detection { findings: vec![Vec::new(); ps.len()], ..Default::default() };
    let mut quotes: BTreeMap<String, Kind> = BTreeMap::new();
    let mut soft: BTreeSet<String> = BTreeSet::new();
    // Names that are not on the page in this form: the model distorted them.
    let mut distorted: Vec<(Range<usize>, String)> = Vec::new();
    let pages = pages(ps);
    for (n, page) in pages.iter().enumerate() {
        progress(n, pages.len());
        // Lines of digits only are handled by rules; the model does not need repeats.
        let mut seen = BTreeSet::new();
        let text: Vec<&str> = ps[page.clone()]
            .iter()
            .map(|p| p.text.trim())
            .filter(|t| t.chars().any(char::is_alphabetic) && seen.insert(*t))
            .collect();
        let text = text.join("\n");
        if !text.chars().any(char::is_alphabetic) {
            continue;
        }
        match ask(finder, &text, 2) {
            Ok(items) => {
                let mut lost = false;
                for (kind, quote) in items {
                    for q in quote.lines().map(str::trim) {
                        if !is_data(q) {
                            // A surname may share its stem with a role («Стороно»): a name is never dropped silently.
                            if kind == Kind::Person && !q.is_empty() && !known_role(q) {
                                soft.insert(q.to_string());
                            }
                            continue;
                        }
                        if ps[page.clone()].iter().any(|p| !locate(&p.text, q).is_empty()) {
                            if is_common_phrase(kind, q) {
                                soft.insert(q.to_string());
                            } else {
                                quotes.entry(q.to_string()).or_insert(kind);
                            }
                            continue;
                        }
                        // A name was broken over two lines and the model joined it.
                        let parts = locate(&text.replace('\n', " "), q);
                        if parts.is_empty() {
                            // The model paraphrased instead of quoting: show a person its words that are on the page.
                            let open = rules::public(q);
                            let named: Vec<&str> = words(q)
                                .into_iter()
                                .filter(|w| !open.iter().any(|o| overlaps(&o.range, w)))
                                .map(|w| &q[w])
                                .filter(|w| is_capitalised(w) && is_data(w))
                                .collect();
                            lost |= named.is_empty() && open.is_empty();
                            for w in named {
                                if locate(&text, w).is_empty() {
                                    distorted.push((page.clone(), w.to_string()));
                                } else {
                                    soft.insert(w.to_string());
                                }
                            }
                        }
                        for part in parts {
                            for line in text[part].lines().map(str::trim).filter(|l| is_data(l)) {
                                if line.chars().any(char::is_uppercase) {
                                    quotes.entry(line.to_string()).or_insert(kind);
                                }
                            }
                        }
                    }
                }
                if lost {
                    d.unchecked_pages.push(page.clone());
                }
            }
            Err(_) => d.unchecked_pages.push(page.clone()),
        }
    }
    progress(pages.len(), pages.len());

    let stems = name_stems(&quotes);
    let mut in_acts = Vec::new();
    for (i, p) in ps.iter().enumerate() {
        let laws = rules::laws(&p.text);
        let mut found: Vec<Finding> = Vec::new();
        for (q, kind) in &quotes {
            found.extend(locate(&p.text, q).into_iter().map(|range| Finding { range, kind: *kind }));
        }
        for w in words(&p.text) {
            if let Some(kind) = same_name(&p.text[w.clone()], &stems) {
                found.push(Finding { range: w, kind });
            }
        }
        found.extend(
            rules::organisations(&p.text)
                .into_iter()
                .filter(|r| is_data(&p.text[r.clone()]))
                .map(|range| Finding { range, kind: Kind::Org }),
        );
        let public = rules::public(&p.text);
        found = found.into_iter().flat_map(|f| without_public(&p.text, f, &public)).collect();
        let by = |ranges: Vec<Range<usize>>, kind| ranges.into_iter().map(move |range| Finding { range, kind });
        found.extend(by(rules::addresses(&p.text), Kind::Address));
        found.extend(by(rules::written_dates(&p.text), Kind::Date));
        found.extend(by(rules::numerals(&p.text), Kind::Amount));
        let initials: Vec<Finding> = found
            .iter()
            .filter(|f| f.kind == Kind::Person)
            .flat_map(|f| initials_near(&p.text, &f.range))
            .map(|range| Finding { range, kind: Kind::Person })
            .collect();
        found.extend(initials);
        let acts = rules::acts(&p.text);
        found.retain(|f| {
            if rules::law_covers(f.kind) {
                return !laws.iter().any(|l| overlaps(l, &f.range));
            }
            // A name entirely inside a reference to a law. The wording of such references is set by a word list,
            // except for "… Act 1971": there a person decides.
            let inside = matches!(f.kind, Kind::Org | Kind::Other)
                && laws.iter().any(|l| l.start <= f.range.start && f.range.end <= l.end);
            if inside && acts.iter().any(|a| overlaps(a, &f.range)) {
                in_acts.push((i, f.range.clone()));
            }
            !inside
        });
        d.findings[i] = merge(&p.text, rules::find(&p.text), found);
    }
    let cells: Vec<(bool, &str)> = ps.iter().map(|p| (p.in_table, p.text.as_str())).collect();
    for i in rules::column_numbers(&cells) {
        d.findings[i].clear();
    }
    d.doubts = doubts(ps, &d.findings);
    d.doubts.extend(in_acts);
    for (page, name) in distorted {
        let near: Vec<(usize, Range<usize>)> = page
            .clone()
            .flat_map(|i| words(&ps[i].text).into_iter().map(move |w| (i, w)))
            .filter(|(i, w)| looks_like(&ps[*i].text[w.clone()], &name))
            .collect();
        if near.is_empty() {
            // Nothing similar: it is unknown what exactly the model meant. Let a person read the page.
            if !d.unchecked_pages.contains(&page) {
                d.unchecked_pages.push(page);
            }
            continue;
        }
        for (i, w) in near {
            let known = d.findings[i].iter().any(|f| overlaps(&f.range, &w))
                || d.doubts.iter().any(|(n, x)| *n == i && overlaps(x, &w));
            if !known {
                d.doubts.push((i, w));
            }
        }
    }
    d.unchecked_pages.sort_by_key(|p| p.start);
    for (i, p) in ps.iter().enumerate() {
        for r in soft.iter().flat_map(|q| locate(&p.text, q)) {
            let open = rules::public(&p.text).iter().any(|x| overlaps(&x.range, &r));
            let known = open
                || d.findings[i].iter().any(|f| overlaps(&f.range, &r))
                || d.doubts.iter().any(|(n, x)| *n == i && overlaps(x, &r));
            if !known {
                d.doubts.push((i, r));
            }
        }
    }
    d.doubts.sort_by_key(|(i, r)| (*i, r.start));
    // "0,00" gives nobody away, and reports have hundreds of such cells. Marked by hand, it is hidden like the rest.
    for (p, list) in ps.iter().zip(&mut d.findings) {
        list.retain(|f| p.text[f.range.clone()].chars().any(|c| c.is_alphanumeric() && c != '0'));
    }
    d
}

/// Asks the model. If the answer is unusable, splits the page in half: repeating the question would give the same.
fn ask(finder: &mut dyn Finder, text: &str, splits: u8) -> Result<Vec<(Kind, String)>, FindError> {
    let error = match finder.find(text) {
        Ok(items) => return Ok(items),
        Err(e) => e,
    };
    let middle = text.len() / 2;
    let cut = text.match_indices('\n').map(|(i, _)| i).min_by_key(|i| i.abs_diff(middle));
    match cut {
        Some(cut) if splits > 0 && error == FindError::BadAnswer => {
            let mut items = ask(finder, &text[..cut], splits - 1)?;
            items.extend(ask(finder, &text[cut + 1..], splits - 1)?);
            Ok(items)
        }
        _ => Err(error),
    }
}

const ROLES: [&str; 113] = [
    "рнокпп",
    "annex",
    "appendix",
    "penalty",
    "tax",
    "vat",
    "unp",
    "iban",
    "bic",
    "swift",
    "приложение",
    "додаток",
    "дадатак",
    "пеня",
    "унп",
    "инн",
    "кпп",
    "бик",
    "бік",
    "мфо",
    "єдрпоу",
    "огрн",
    "ндс",
    "allegato",
    "позикодавець",
    "позичальник",
    "займодавец",
    "заемщик",
    "заёмщик",
    "пазыкадавец",
    "пазычальнік",
    "продавец",
    "покупатель",
    "арендатор",
    "арендодатель",
    "заказчик",
    "исполнитель",
    "сторона",
    "стороны",
    "договор",
    "доверенность",
    "справка",
    "паспорт",
    "пакупнік",
    "прадавец",
    "замоўца",
    "выканаўца",
    "даведка",
    "пашпарт",
    "продавець",
    "покупець",
    "замовник",
    "виконавець",
    "довіреність",
    "повірений",
    "довіритель",
    "client",
    "contractor",
    "seller",
    "buyer",
    "tenant",
    "landlord",
    "agreement",
    "party",
    "parties",
    "locatore",
    "conduttore",
    "venditore",
    "acquirente",
    "contratto",
    "parti",
    "истец",
    "истица",
    "ответчик",
    "ответчица",
    "представитель",
    "заявитель",
    "должник",
    "взыскатель",
    "получатель",
    "получательница",
    "свидетель",
    "позивач",
    "позивачка",
    "відповідач",
    "відповідачка",
    "представник",
    "представниця",
    "заявник",
    "заявниця",
    "боржник",
    "стягувач",
    "отримувач",
    "отримувачка",
    "свідок",
    "пазоўнік",
    "адказчык",
    "прадстаўнік",
    "заяўнік",
    "сведка",
    "plaintiff",
    "claimant",
    "defendant",
    "respondent",
    "applicant",
    "representative",
    "witness",
    "attore",
    "convenuto",
    "ricorrente",
    "resistente",
    "rappresentante",
    "testimone",
];

// A fleeting vowel: «продавец» — «продавца».
const SELLER: [&str; 14] = [
    "истца",
    "истцу",
    "истцом",
    "истце",
    "продавца",
    "продавцу",
    "продавцом",
    "продавце",
    "прадаўца",
    "прадаўцу",
    "прадаўцом",
    "покупця",
    "покупцю",
    "продавцю",
];

/// A role or service word exactly as it is in the list.
fn known_role(quote: &str) -> bool {
    let q = quote.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    q.is_empty() || ROLES.contains(&q.as_str()) || SELLER.contains(&q.as_str())
}

/// Ordinary words that the model sometimes takes for data.
fn is_data(quote: &str) -> bool {
    // «Представник позивачки»: every word is a role.
    if quote.split_whitespace().nth(1).is_some() {
        return quote.split_whitespace().any(is_data);
    }
    let q = quote.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    // «Покупателя», «Продавцу»: the same roles in other cases.
    let role = |r: &&str| *r == q || is_cyrillic(r) && r.chars().count() >= 5 && stem(r) == stem(&q);
    !known_role(quote) && !ROLES.iter().any(role)
}

/// "Earned income tax" is a kind of tax, not a name. Do not hide it, but show it to a person.
fn is_common_phrase(kind: Kind, quote: &str) -> bool {
    const KNOWN: [&str; 44] = [
        "income",
        "tax",
        "taxes",
        "earned",
        "personal",
        "corporate",
        "property",
        "land",
        "profit",
        "value",
        "added",
        "social",
        "security",
        "contribution",
        "contributions",
        "penalty",
        "fee",
        "duty",
        "state",
        "stamp",
        "total",
        "balance",
        "payment",
        "budget",
        "подоходный",
        "налог",
        "земельный",
        "имущество",
        "прибыль",
        "добавленную",
        "стоимость",
        "государственная",
        "пошлина",
        "падаходны",
        "падатак",
        "зямельны",
        "прибутковий",
        "податок",
        "imposta",
        "reddito",
        "valore",
        "aggiunto",
        "bollo",
        "registro",
    ];
    const SMALL: [&str; 11] = ["of", "on", "the", "and", "на", "и", "с", "di", "sul", "del", "e"];
    let list = words(quote);
    let known = |w: &Range<usize>| {
        let low = quote[w.clone()].to_lowercase();
        KNOWN.contains(&low.as_str()) || SMALL.contains(&low.as_str())
    };
    // An unknown word is hidden: an extra replacement is better than a leak.
    matches!(kind, Kind::Other | Kind::Org)
        && list.len() >= 2
        && !quote.chars().any(|c| c.is_ascii_digit())
        && list.iter().all(known)
}

/// Removes countries and ministries from a finding; the rest is hidden only if it contains a name.
fn without_public(text: &str, f: Finding, public: &[rules::Public]) -> Vec<Finding> {
    const GENERIC: [&str; 26] = [
        "inspectorate",
        "inspection",
        "department",
        "office",
        "main",
        "district",
        "of",
        "the",
        "инспекция",
        "инспекции",
        "управление",
        "управления",
        "отдел",
        "отдела",
        "департамент",
        "главное",
        "главного",
        "інспекцыя",
        "інспекцыі",
        "упраўленне",
        "управління",
        "відділ",
        "головне",
        "ufficio",
        "dipartimento",
        "direzione",
    ];
    let inside: Vec<_> = public.iter().filter(|p| overlaps(&p.range, &f.range)).collect();
    if inside.is_empty()
        || matches!(f.kind, Kind::Person | Kind::Address)
        || text[f.range.clone()].contains(['«', '"', '“'])
    {
        return vec![f];
    }
    let mut pieces = Vec::new();
    let mut pos = f.range.start;
    let mut cuts: Vec<_> = inside.iter().map(|p| p.range.clone()).collect();
    cuts.sort_by_key(|r| r.start);
    for r in cuts {
        if r.start > pos {
            pieces.push(pos..r.start);
        }
        pos = pos.max(r.end);
    }
    if pos < f.range.end {
        pieces.push(pos..f.range.end);
    }
    let named = |r: &Range<usize>| {
        words(&text[r.clone()]).into_iter().any(|w| {
            let w = &text[r.clone()][w];
            is_capitalised(w) && !GENERIC.contains(&w.to_lowercase().as_str())
        })
    };
    // "Bank of Italy": the country is part of the name, hide it whole.
    let rest: Vec<_> = pieces.into_iter().filter(named).collect();
    if !rest.is_empty() && !inside.iter().any(|p| p.ministry) {
        return vec![f];
    }
    rest.into_iter()
        .map(|r| {
            let t = &text[r.clone()];
            let start = r.start + t.len() - t.trim_start().len();
            Finding { range: start..start + t.trim().len(), kind: f.kind }
        })
        .collect()
}

/// «ОВД» instead of «РОВД», «Мельничкова» instead of «Мельникова».
fn looks_like(word: &str, name: &str) -> bool {
    let (a, b) = (word.to_lowercase(), name.to_lowercase());
    let (la, lb) = (a.chars().count(), b.chars().count());
    is_capitalised(word)
        && (la.min(lb) >= 3 && la.min(lb) * 10 >= la.max(lb) * 6 && (a.contains(&b) || b.contains(&a))
            || la.min(lb) >= 5 && distance(&a, &b) <= la.min(lb) / 4
            || la >= 4 && stem(&a) == stem(&b))
}

/// Initials before and after a surname: «О.П. Мельникова», «Мельниковой О. П.».
fn initials_near(text: &str, name: &Range<usize>) -> Vec<Range<usize>> {
    static AFTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\s\u{a0}]*((?:\p{Lu}\.[\s\u{a0}]*){1,3})").expect("valid rule"));
    static BEFORE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^|[^\p{L}])((?:\p{Lu}\.[\s\u{a0}]*){1,3})$").expect("valid rule"));
    let after = AFTER.captures(&text[name.end..]).and_then(|c| c.get(1)).map(|m| {
        let end = name.end + m.start() + m.as_str().trim_end().len();
        name.end + m.start()..end
    });
    let before = BEFORE.captures(&text[..name.start]).and_then(|c| c.get(1)).map(|m| m.start()..name.start);
    after.into_iter().chain(before).collect()
}

/// All places where the quote occurs as a separate word; spaces and quotation marks may look different.
pub(crate) fn locate(text: &str, quote: &str) -> Vec<Range<usize>> {
    fn plain(c: char) -> char {
        match c {
            c if c.is_whitespace() => ' ',
            '«' | '»' | '“' | '”' | '„' => '"',
            '’' | '‘' | 'ʼ' | '`' => '\'',
            '–' | '—' | '‑' => '-',
            c => c,
        }
    }
    let hay: Vec<(usize, char)> = text.char_indices().map(|(i, c)| (i, plain(c))).collect();
    let needle: Vec<char> = quote.chars().map(plain).collect();
    let mut out = Vec::new();
    if needle.is_empty() || hay.len() < needle.len() {
        return out;
    }
    let (first, last) = (needle[0].is_alphanumeric(), needle[needle.len() - 1].is_alphanumeric());
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let end = i + needle.len();
        let same = hay[i..end].iter().zip(&needle).all(|(h, n)| h.1 == *n);
        let left_ok = !first || i == 0 || !hay[i - 1].1.is_alphanumeric();
        let right_ok = !last || end == hay.len() || !hay[end].1.is_alphanumeric();
        if same && left_ok && right_ok {
            out.push(hay[i].0..hay.get(end).map_or(text.len(), |h| h.0));
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

pub(crate) fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        let inner = c.is_alphabetic() || (start.is_some() && matches!(c, '\'' | '’' | 'ʼ'));
        match (inner, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push(s..i);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

pub(crate) fn is_capitalised(w: &str) -> bool {
    w.chars().next().is_some_and(char::is_uppercase)
}

fn is_cyrillic(w: &str) -> bool {
    w.chars().any(|c| ('\u{400}'..='\u{52f}').contains(&c))
}

/// The stem without a case ending: up to three last letters off, but no shorter than three.
pub(crate) fn stem(word: &str) -> String {
    let w: String = word.to_lowercase().replace('ё', "е");
    if !is_cyrillic(&w) {
        return w;
    }
    const ENDINGS: [&str; 45] = [
        "ого", "его", "ому", "ему", "ыми", "ими", "ьмі", "ой", "ей", "ою", "ею", "ым", "им", "ім", "ом", "ем", "ам",
        "ям", "ах", "ях", "ов", "ый", "ий", "ая", "яя", "ую", "юю", "ої", "ій", "ою", "ия", "ию", "ии", "ія", "ію",
        "а", "я", "у", "ю", "е", "и", "ы", "і", "о", "ь",
    ];
    for e in ENDINGS {
        if let Some(s) = w.strip_suffix(e)
            && s.chars().count() >= 3
        {
            // «Ковалёв» is a stem, not «Ковал» with the ending «-ов».
            if e == "ов" || e == "ом" && s.chars().count() < 4 {
                continue;
            }
            return s.to_string();
        }
    }
    w
}

fn name_stems(quotes: &BTreeMap<String, Kind>) -> BTreeMap<String, Kind> {
    let mut out = BTreeMap::new();
    for (q, kind) in quotes {
        if !matches!(kind, Kind::Person | Kind::City) {
            continue;
        }
        for w in words(q) {
            let w = &q[w];
            // Short Latin parts ("Dal Pozzo") are not declined, and there are almost no false matches.
            let shortest = if is_cyrillic(w) { 4 } else { 3 };
            if is_capitalised(w) && w.chars().count() >= shortest {
                out.entry(stem(w)).or_insert(*kind);
            }
        }
    }
    out
}

fn same_name(word: &str, stems: &BTreeMap<String, Kind>) -> Option<Kind> {
    (is_capitalised(word) && word.chars().count() >= 3).then(|| stems.get(&stem(word)).copied()).flatten()
}

/// Merges rules and model. The exact type from the rules wins, but the hidden span only grows.
fn merge(text: &str, rules: Vec<Finding>, model: Vec<Finding>) -> Vec<Finding> {
    let mut all: Vec<Finding> = rules.into_iter().chain(model).collect();
    all.sort_by_key(|f| (f.range.start, std::cmp::Reverse(f.range.end)));
    let mut out: Vec<Finding> = Vec::new();
    for f in all {
        match out.last_mut() {
            Some(last) if overlaps(&last.range, &f.range) => {
                let bigger = f.range.len() > last.range.len();
                if last.kind == Kind::Number || (bigger && f.kind != Kind::Number) {
                    last.kind = f.kind;
                }
                last.range.end = last.range.end.max(f.range.end);
            }
            // Parts of one name or address side by side: «Ковалевич» «Игорь».
            Some(last)
                if last.kind == f.kind
                    && matches!(f.kind, Kind::Person | Kind::Address)
                    && text[last.range.end..f.range.start].chars().all(|c| matches!(c, ' ' | '\u{a0}' | '.')) =>
            {
                last.range.end = f.range.end;
            }
            _ => out.push(f),
        }
    }
    out
}

/// Capitalised words in the middle of a sentence that nobody marked.
fn doubts(ps: &[Paragraph], findings: &[Vec<Finding>]) -> Vec<(usize, Range<usize>)> {
    let mut lower = BTreeSet::new();
    for p in ps {
        for w in words(&p.text) {
            let w = &p.text[w];
            if w.chars().next().is_some_and(char::is_lowercase) {
                lower.insert(stem(w));
            }
        }
    }
    let mut out = Vec::new();
    for (i, p) in ps.iter().enumerate() {
        let laws = rules::laws(&p.text);
        let public = rules::public(&p.text);
        // A heading in capitals is not a proper name.
        let shouting = !p.text.chars().any(char::is_lowercase);
        for w in words(&p.text) {
            let word = &p.text[w.clone()];
            let before =
                p.text[..w.start].trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '«' | '"' | '“' | '('));
            let sentence_start = before.is_empty() || before.ends_with(['.', '!', '?', ':', '\n']);
            if is_capitalised(word)
                && word.chars().count() >= 3
                && !sentence_start
                && !shouting
                && is_data(word)
                && !lower.contains(&stem(word))
                && !findings[i].iter().any(|f| overlaps(&f.range, &w))
                && !laws.iter().any(|l| overlaps(l, &w))
                && !public.iter().any(|x| overlaps(&x.range, &w))
            {
                out.push((i, w));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Vec<(Kind, &'static str)>);
    impl Finder for Fake {
        fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
            Ok(self.0.iter().map(|(k, s)| (*k, s.to_string())).collect())
        }
    }
    struct Broken;
    impl Finder for Broken {
        fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
            Err(FindError::BadAnswer)
        }
    }

    fn para(text: &str) -> Paragraph {
        Paragraph { part: "d".into(), text: text.into(), in_table: false, page_break_before: false, segments: vec![] }
    }

    fn masked(ps: &[Paragraph], d: &Detection) -> Vec<String> {
        ps.iter()
            .zip(&d.findings)
            .map(|(p, f)| {
                let mut t = p.text.clone();
                f.iter().rev().for_each(|f| t.replace_range(f.range.clone(), "#"));
                t
            })
            .collect()
    }

    #[test]
    fn a_distorted_name_leaves_the_page_unchecked() {
        let ps = [para("Гражданка Мельникова Ольга из Республики Беларусь, фирма Заря")];
        let unchecked = |q: &'static str| {
            let d = detect(&ps, &mut Fake(vec![(Kind::Person, q)]), |_, _| ());
            d.unchecked_pages.len()
        };
        assert_eq!(unchecked("Свиридова Ольга"), 1, "one name was found, the other was not");
        assert_eq!(unchecked("Свиридова, Республика Беларусь"), 1, "a country proves nothing");
        let d = detect(&ps, &mut Fake(vec![(Kind::Person, "Мельничкова")]), |_, _| ());
        let shown: Vec<&str> = d.doubts.iter().map(|(i, r)| &ps[*i].text[r.clone()]).collect();
        assert!(d.unchecked_pages.is_empty() && shown.contains(&"Мельникова"), "a similar place is shown: {shown:?}");
        let d = detect(&[para("Иск подал Сторонов")], &mut Fake(vec![(Kind::Person, "Сторонов")]), |_, _| ());
        assert!(!d.findings[0].is_empty() || !d.doubts.is_empty(), "a surname resembling a role is not lost");
        assert!(!is_data("Покупателя") && !is_data("Продавцу") && is_data("Покупайло"));
        assert!(!is_data("Представник позивачки") && !is_data("Відповідач") && !is_data("истца"));
        assert!(is_data("Позивачка Гнатюк") && is_data("адвокат"));
        assert_eq!(unchecked("Ольга, Заря"), 0, "all the words are on the page");
    }

    #[test]
    fn countries_ministries_and_tax_names_stay_readable() {
        let texts = [
            "UNP (Payer's Identification Number)",
            "Extract from accounting data of the Ministry of Taxes and Duties",
            "of the Republic of Belarus on the paid amounts",
            "Penalty. Earned income tax",
            "Inspectorate of the Ministry of Taxes and Duties for Fernhill",
            "Bank of Italy, Ministry of Sound Ltd",
            "Farnley Holdings",
            "Limited of Brighton",
            "Rossi legal studio",
        ];
        let mut fake = Fake(vec![
            (Kind::Other, "UNP"),
            (Kind::Org, "Ministry of Taxes and Duties of the Republic of Belarus"),
            (Kind::City, "Belarus"),
            (Kind::Other, "Earned income tax"),
            (Kind::Other, "Rossi legal studio"),
            (Kind::Org, "Inspectorate of the Ministry of Taxes and Duties for Fernhill"),
            (Kind::Org, "Bank of Italy"),
            (Kind::Org, "Ministry of Sound Ltd"),
            (Kind::Org, "Farnley Holdings Limited"),
        ]);
        let ps: Vec<Paragraph> = texts.iter().map(|t| para(t)).collect();
        let d = detect(&ps, &mut fake, |_, _| ());
        let got: Vec<Vec<&str>> =
            d.findings.iter().zip(&texts).map(|(f, t)| f.iter().map(|f| &t[f.range.clone()]).collect()).collect();
        for (i, g) in got[..4].iter().enumerate() {
            assert!(g.is_empty(), "{i}: {g:?}");
        }
        assert!(got[4].len() == 1 && got[4][0].contains("Fernhill") && !got[4][0].contains("Ministry"), "{:?}", got[4]);
        assert_eq!(got[5], ["Bank of Italy", "Ministry of Sound Ltd"]);
        assert_eq!((got[6].clone(), got[7].clone()), (vec!["Farnley Holdings"], vec!["Limited"]));
        assert_eq!(got[8], ["Rossi legal studio"]);
        assert!(d.unchecked_pages.is_empty(), "a name broken over two lines is found");
        assert!(d.doubts.iter().any(|(i, r)| &texts[*i][r.clone()] == "Earned income tax"));
    }

    #[test]
    fn a_name_found_once_is_hidden_in_every_case_form() {
        let ps =
            ["Мельникова Ольга Павловна", "ключи Мельниковой О.П.", "вручить Ольге лично", "мельник ушёл"].map(para);
        let d = detect(
            &ps,
            &mut Fake(vec![(Kind::Person, "Мельникова Ольга Павловна"), (Kind::Person, "О.П.")]),
            |_, _| {},
        );
        assert_eq!(masked(&ps, &d), ["#", "ключи #", "вручить # лично", "мельник ушёл"]);
    }

    #[test]
    fn initials_and_companies_do_not_depend_on_the_model() {
        let ps = [
            "именуемый «Продавец» в ОАО «Сож-Банк»",
            "принял Б. У. Шиманский",
            "from Rudge & Co LLP today",
            "выдан Советским РОВД г. Гомеля",
        ]
        .map(para);
        let d = detect(&ps, &mut Fake(vec![(Kind::Person, "Шиманский")]), |_, _| {});
        assert_eq!(masked(&ps, &d), ["именуемый «Продавец» в #", "принял #", "from # today", "выдан #"]);
    }

    #[test]
    fn short_part_of_a_latin_surname_is_hidden_too() {
        let ps = ["Caterina Dal Pozzo", "La signora Dal Pozzo ha"].map(para);
        let d = detect(&ps, &mut Fake(vec![(Kind::Person, "Caterina Dal Pozzo")]), |_, _| {});
        assert_eq!(masked(&ps, &d), ["#", "La signora # ha"]);
    }

    #[test]
    fn model_silence_never_unhides_numbers_and_failures_are_reported() {
        let ps = [para("счёт 40817 у Бобровой")];
        let d = detect(&ps, &mut Broken, |_, _| {});
        assert_eq!(masked(&ps, &d), ["счёт # у Бобровой"]);
        assert_eq!((d.unchecked_pages.len(), d.unchecked_pages[0].clone()), (1, 0..1));
        assert_eq!(d.doubts.len(), 1);
    }

    #[test]
    fn page_with_a_bad_answer_is_split_and_asked_again() {
        struct ShortOnly;
        impl Finder for ShortOnly {
            fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
                if page.contains('\n') {
                    return Err(FindError::BadAnswer);
                }
                Ok(vec![(Kind::Person, page.split(' ').next_back().unwrap().to_string())])
            }
        }
        let ps = ["это Орлова", "это Зуев"].map(para);
        let d = detect(&ps, &mut ShortOnly, |_, _| {});
        assert_eq!(masked(&ps, &d), ["это #", "это #"]);
        assert!(d.unchecked_pages.is_empty());
    }

    #[test]
    fn invented_quotes_and_plain_roles_are_ignored() {
        let ps = [para("Продавец передал ключи")];
        let d = detect(&ps, &mut Fake(vec![(Kind::Person, "Продавец"), (Kind::Person, "Иванов")]), |_, _| {});
        assert_eq!(masked(&ps, &d), ["Продавец передал ключи"]);
        assert_eq!(d.unchecked_pages.len(), 1);
    }

    #[test]
    fn law_is_kept_even_if_the_model_marks_its_ministry() {
        let t = "Enactment of the Ministry of Taxes and Duties No. 14 dated 26.04.2013";
        let ps = [para(t)];
        let d = detect(&ps, &mut Fake(vec![(Kind::Org, "Ministry of Taxes and Duties")]), |_, _| {});
        assert_eq!(masked(&ps, &d), [t]);
    }

    #[test]
    fn long_documents_are_split_into_pages_without_losing_paragraphs() {
        let ps: Vec<_> = (0..100).map(|_| para(&"слово ".repeat(50))).collect();
        let p = pages(&ps);
        assert!(p.len() > 5);
        assert_eq!(p.iter().map(|r| r.len()).sum::<usize>(), 100);
        assert!(p.windows(2).all(|w| w[0].end == w[1].start));
    }
}
