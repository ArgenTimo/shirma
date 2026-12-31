//! Papers made of random pieces go the whole way: search, hiding, check, restoring, and the window's own road.
//!
//! Two published versions stopped on ordinary text: an odd hyphen, an empty line before a name. Nobody writes such
//! examples down before they happen, so here they are made. The seeds are fixed. A longer run:
//! `SHIRMA_GENERATED=<seconds> SHIRMA_SEED=<first seed> cargo test --release -p shirma-core --test generated`.

use serde_json::{Value, json};
use shirma_core::desk::{Desk, Mind};
use shirma_core::detect::{self, FindError, Finder};
use shirma_core::docx::{Entry, Package, Paragraph};
use shirma_core::hide;
use shirma_core::lang::Lang;
use shirma_core::restore::{self, NoPhrases, Phrases, Source};
use shirma_core::rules::{Finding, Kind};
use shirma_core::settings::Settings;
use shirma_core::xml::escape;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// xorshift: the same papers on every computer.
#[derive(Clone)]
struct Dice(u64);
impl Dice {
    fn new(seed: u64) -> Self {
        Self((seed ^ 0x9e37_79b9_7f4a_7c15).wrapping_mul(0xbf58_476d_1ce4_e5b9) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 16
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n.max(1) as u64).unwrap_or(0)
    }
    /// One time in `n`.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    fn of<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

/// All invented.
const NAMES: &[&str] = &[
    "Мельникова Ольга Павловна",
    "Гринчук Пётр Сергеевич",
    "Зуев И. П.",
    "И.П. Зуев",
    "Липень",
    "Мороз Вера",
    "Ковалевич",
    "Байдуж Ольга",
    "Цой",
    "Рэут",
    "Анна-Мария Петрова-Водкина",
    "Дубровіна Алена Іванаўна",
    "Кісточка Д.",
    "Шаўчэнка Уладзімір",
    "Соломія Гнатюк",
    "Стецюк Ірина Олегівна",
    "Їжакевич Ґалаґан",
    "Thistlewood, B. J.",
    "Siobhan O'Hara",
    "Julian Edmund Price",
    "Grace May",
    "Mr Price",
    "Rossi Mario",
    "De Martini Anna",
    "D'Angelo L.",
    "Zambetti",
    "Ольгой Павловной",
    "Рустама Галеева",
];
const FIRMS: &[&str] = &[
    "ООО «Берёзка»",
    "ООО ромашка",
    "ОАО «Северный причал»",
    "ТОВ «Рибмаш»",
    "ЗАТ «Лютік»",
    "ИП Зуев",
    "Zambetti S.r.l.",
    "Marlow Ltd",
    "Harrowgate Marine Supplies Ltd",
    "ACME",
    "«ГВИНТ»",
    "Салон \"Уют\"",
    "Первомайский районный суд",
    "Northmere Savings Bank plc",
];
const PLACES: &[&str] = &[
    "г. Минск",
    "Минск",
    "м. Суми",
    "ул. Победная, 15",
    "ул. Ленина, д. 3, кв. 12",
    "вул. Вінцэся Каратынскага, 4-7",
    "Via Roma 14",
    "10121 Torino (TO)",
    "Suite 5, 12 High Street",
    "Bassano del Grappa",
    "BS1 6QT",
    "Гомельская обл.",
    "Івано-Франківськ",
    "220030, г. Минск",
];
const LABELS: &[&str] = &[
    "Продавец:",
    "Покупатель",
    "ФИО",
    "Фамилия:",
    "Имя",
    "Дата рождения",
    "Адрес:",
    "Паспорт",
    "Подпись:",
    "Тел.",
    "Пацыент:",
    "Прозвішча",
    "Прізвище:",
    "Одержувач",
    "Name:",
    "Surname",
    "Date of birth:",
    "Address",
    "Cognome:",
    "Nato a",
    "Codice fiscale",
    "Исп.",
    "Счёт №",
    "Договор №",
    "ПОСТАВЩИК:",
    "Итого:",
    "Всего",
    "Dear",
    "Со слов жены",
];
const ROLES: &[&str] = &[
    "директор",
    "Главный бухгалтер",
    "АДВОКАТ",
    "СУДЬЯ",
    "нотариус",
    "Секретарь судебного заседания",
    "лікар",
    "врач",
    "Judge",
    "Attorney",
    "notaio",
    "Procuratore speciale",
    "ДИРЕКТОР",
    "адвакат",
];
const NUMBERS: &[&str] = &[
    "МР 2614730",
    "0417",
    "№ 27/б",
    "1234/2024",
    "284756¹",
    "41-27-19",
    "BY20OLMP30120001084590000933",
    "3141080A001PB5",
    "RSSMRA85T10A562S",
    "7707083893",
    "1",
    "12.3.4",
    "ст. 36, 92 ГК РФ",
    "L. 241/1990",
    "п. 3.10.",
    "ББ № 0417-бис",
    "X0001",
    "192.168.0.1",
    "½",
    "x²",
    "12³4",
    "٣٤",
];
const SUMS: &[&str] = &[
    "1 250,00 руб.",
    "1870 рублей",
    "€ 3.450,00",
    "$12,500.50",
    "562,72",
    "сто двадцать",
    "100 000 грн",
    "10%",
    "2019 р. в.",
    "£5",
    "1\u{a0}250\u{202f}000 BYN",
];
const DATES: &[&str] = &[
    "12.03.2024",
    "12 марта 2024 г.",
    "03/12/1984",
    "5 мая",
    "1 сакавіка 2023 года",
    "12 March 2024",
    "31 febbraio 2024",
    "29.02.1984 г.р.",
    "0 3 1 2 1 9 8 4",
    "2024",
    "«12» ______ 20__ г.",
];
const PHONES: &[&str] = &[
    "+375 29 123-45-67",
    "203-45-67",
    "8 (017) 203 45 67",
    "17 203-45-67",
    "55 04 19",
    "+39 011 5551234",
    "020 7946 0958",
    "info@zubrovka-test.by",
    "zubrovka-test.by",
    "https://example.org/a?b=1",
    "melnikova85",
];
const WORDS: &[&str] = &[
    "и",
    "договор",
    "продаёт дом",
    "получила деньги",
    "Рекомендовано",
    "в срок до",
    "Стороны",
    "оплата",
    "вчера",
    "паспорт",
    "у выніку",
    "агледзелі",
    "покупець сплачує",
    "the goods are delivered",
    "All rights",
    "il contratto",
    "del",
    "on",
    "НАИМЕНОВАНИЕ",
    "КОЛИЧЕСТВО",
    "TOP",
    "ОПЕЧАТКИ",
    "Для винтов",
    "жена",
    "муж Май",
    "М.П.",
    "Да",
    "нет",
    "ДЛЯ ГВИНТІВ",
    "Приложение",
    "года",
    "СЧЁТ",
    "в лице",
];
const GAPS: &[&str] = &[
    " ", " ", " ", " ", " ", " ", ", ", ". ", ": ", "", "\n", "\n\n", "\t", "\n \n", "\u{c}", "\u{a0}", "  ", " - ",
    "-", " – ", "—", "\u{2010}", "\u{2011}", "/", " | ", "\u{ad}", "\u{200b}", "\u{202f}", "; ", " «", "» ", "\" ",
    " (", ") ", "_", "____", "…", "'", "’",
];
const ODD: &[&str] = &[
    "\u{ad}",
    "\u{200b}",
    "\u{301}",
    "\u{306}",
    "\u{308}",
    "😀",
    "👨‍👩‍👧",
    "𝐀",
    "\u{2010}",
    "\u{2011}",
    "\u{a0}",
    "¹",
    "«",
    "»",
    "“",
    "ß",
    "ﬁ",
    "İ",
    "ʼ",
    "\n",
    "\t",
    "\u{c}",
    "\u{feff}",
    ".",
    "-",
    "漢",
    "\u{202e}",
    "\u{2028}",
    "\u{85}",
];

/// A piece of text as somebody may have typed or scanned it.
fn piece(d: &mut Dice) -> String {
    let lists = [NAMES, NAMES, NAMES, FIRMS, PLACES, LABELS, LABELS, ROLES, NUMBERS, SUMS, DATES, PHONES, WORDS, WORDS];
    let list = lists[d.below(lists.len())];
    let mut text = d.of(list).to_string();
    if d.one_in(6) {
        text = text.to_uppercase();
    } else if d.one_in(25) {
        text = text.to_lowercase();
    }
    if d.one_in(14) {
        let gap = d.of(&[" ", " ", "\u{a0}", "  ", "\t"]);
        text = text.chars().map(String::from).collect::<Vec<_>>().join(gap);
    }
    if d.one_in(30) {
        // The end of a line or of a cell cut it off.
        let n = d.below(text.chars().count());
        text = text.chars().take(n).collect();
    }
    for _ in 0..if d.one_in(7) { 1 + d.below(3) } else { 0 } {
        let places: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
        text.insert_str(places[d.below(places.len())], d.of(ODD));
    }
    text
}

/// Pieces of one paragraph; each may be a run of its own.
type Line = Vec<String>;

#[derive(Clone, Debug)]
enum Part {
    Text(Line),
    Table(Vec<Vec<Line>>),
}

fn line(d: &mut Dice, most: usize) -> Line {
    let mut out = Vec::new();
    if d.one_in(12) {
        out.push(d.of(GAPS).to_string());
    }
    for n in 0..d.below(most + 1) {
        if n > 0 {
            out.push(d.of(GAPS).to_string());
        }
        out.push(piece(d));
    }
    if d.one_in(12) {
        out.push(d.of(GAPS).to_string());
    }
    out
}

fn paper(d: &mut Dice) -> Vec<Part> {
    let mut out = Vec::new();
    for _ in 0..1 + d.below(7) {
        if d.one_in(5) {
            let (rows, columns) = (1 + d.below(4), 1 + d.below(4));
            let row = |d: &mut Dice| (0..columns).map(|_| line(d, 2)).collect();
            out.push(Part::Table((0..rows).map(|_| row(d)).collect()));
        } else {
            out.push(Part::Text(line(d, 7)));
        }
    }
    out
}

/// `whole`: one run for a paragraph, otherwise one for each piece.
fn paragraph(line: &Line, whole: bool) -> String {
    let run = |text: &str| {
        let mut out = String::from("<w:r><w:t xml:space=\"preserve\">");
        for c in text.chars() {
            let tag = match c {
                '\n' => "<w:br/>",
                '\t' => "<w:tab/>",
                '\u{c}' => "<w:br w:type=\"page\"/>",
                '\u{2011}' if whole => "<w:noBreakHyphen/>",
                c => {
                    out.push_str(&escape(&c.to_string()));
                    continue;
                }
            };
            out.push_str(&format!("</w:t>{tag}<w:t xml:space=\"preserve\">"));
        }
        out + "</w:t></w:r>"
    };
    let runs = if whole { run(&line.concat()) } else { line.iter().map(|p| run(p)).collect() };
    format!("<w:p>{runs}</w:p>")
}

/// A box of a hard page, as the program writes it.
fn boxed(line: &Line, n: usize, whole: bool) -> String {
    let (y, id) = (300_000 + 400_000 * n, n + 1);
    format!(
        "<w:p><w:r><mc:AlternateContent><mc:Choice Requires=\"wps\"><w:drawing><wp:anchor distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{id}\" behindDoc=\"0\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"page\"><wp:posOffset>500000</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{y}</wp:posOffset></wp:positionV><wp:extent cx=\"3000000\" cy=\"200000\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/><wp:docPr id=\"{id}\" name=\"Text {id}\" descr=\"Placed text 1\"/><wp:cNvGraphicFramePr/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\"><wps:wsp><wps:cNvSpPr txBox=\"1\"/><wps:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"3000000\" cy=\"200000\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></wps:spPr><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice></mc:AlternateContent></w:r></w:p>",
        paragraph(line, whole)
    )
}

fn package(parts: &[Part], whole: bool, hard: bool) -> Package {
    let mut body = String::new();
    for (n, part) in parts.iter().enumerate() {
        match part {
            Part::Text(line) if hard => body.push_str(&boxed(line, n, whole)),
            Part::Text(line) => body.push_str(&paragraph(line, whole)),
            Part::Table(rows) => {
                let cell = |l: &Line| format!("<w:tc>{}</w:tc>", paragraph(l, whole));
                let row = |r: &Vec<Line>| format!("<w:tr>{}</w:tr>", r.iter().map(cell).collect::<String>());
                let grid = "<w:gridCol w:w=\"2000\"/>".repeat(rows.first().map_or(0, Vec::len));
                let rows: String = rows.iter().map(row).collect();
                body.push_str(&format!(
                    "<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>"
                ));
            }
        }
    }
    let mut out = Package::plain(&[""]);
    let names = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:wps=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\"";
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:document {names}><w:body>{body}<w:p/><w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr></w:body></w:document>"
    );
    let main = out.entries.iter_mut().find(|e: &&mut Entry| e.name == "word/document.xml").expect("a document");
    main.data = text.into_bytes();
    out
}

/// A model that says nothing, or marks random pieces of the page as random things.
#[derive(Clone)]
struct Guess {
    silent: bool,
    seed: u64,
}
impl Finder for Guess {
    fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
        if self.silent {
            return Ok(vec![]);
        }
        let sum = page.bytes().fold(self.seed, |s, b| s.wrapping_mul(31).wrapping_add(u64::from(b)));
        let mut d = Dice::new(sum);
        if d.one_in(12) {
            return Err(FindError::BadAnswer);
        }
        let ends: Vec<usize> = page.char_indices().map(|(i, _)| i).chain([page.len()]).collect();
        let edge = |i: usize| {
            let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            !(word(page[..i].chars().next_back()) && word(page[i..].chars().next()))
        };
        let words: Vec<usize> = ends.iter().copied().filter(|i| edge(*i)).collect();
        let mut out = Vec::new();
        for _ in 0..d.below(9) {
            let list = if d.one_in(4) || words.is_empty() { &ends } else { &words };
            let a = d.below(list.len());
            let b = (a + 1 + d.below(6)).min(list.len() - 1);
            let mut quote = page[list[a]..list[b]].to_string();
            if d.one_in(15) {
                quote.push_str(d.of(ODD));
            }
            out.push((Kind::ALL[d.below(Kind::ALL.len())], quote));
        }
        Ok(out)
    }
}
impl Phrases for Guess {
    fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
        None
    }
}
impl Mind for Guess {}

/// Everything that panicked, also in another thread or where the program goes on after it.
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn panics() -> Vec<String> {
    std::mem::take(&mut *PANICS.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// How the program answered where no fault was found.
#[derive(Default, Debug)]
struct Tally(BTreeMap<&'static str, usize>);
impl Tally {
    fn add(&mut self, what: &'static str) {
        *self.0.entry(what).or_default() += 1;
    }
}

fn texts(ps: &[Paragraph]) -> Vec<&str> {
    ps.iter().map(|p| p.text.as_str()).collect()
}

/// The functions one after another, with every question answered by "hide".
fn by_hand(parts: &[Part], seed: u64, silent: bool, tally: &mut Tally) -> Result<(), String> {
    let hard = seed % 5 == 0;
    let source = package(parts, seed % 3 == 0, hard);
    let ps = source.paragraphs().map_err(|e| format!("not read: {e}"))?;
    let d = detect::detect(&ps, &mut Guess { silent, seed }, |_, _| ());
    let letters = |i: usize, r: &std::ops::Range<usize>| {
        ps.get(i).and_then(|p| p.text.get(r.clone())).is_some_and(|t| !t.is_empty())
    };
    for (i, list) in d.findings.iter().enumerate() {
        if let Some(f) = list.iter().find(|f| !letters(i, &f.range)) {
            return Err(format!("a finding outside the text: {i} {:?} {:?}", f.range, f.kind));
        }
        if let Some(w) = list.windows(2).find(|w| w[0].range.end > w[1].range.start) {
            return Err(format!("findings over each other: {i} {:?} {:?}", w[0], w[1]));
        }
    }
    if let Some((i, r)) = d.doubts.iter().find(|(i, r)| !letters(*i, r)) {
        return Err(format!("a question outside the text: {i} {r:?}"));
    }
    let mut findings = detect::chosen(&d.findings, |k| seed % 2 == 0 || k.hidden_by_default());
    for (i, r) in &d.doubts {
        let list = &mut findings[*i];
        let touching = list.iter().filter(|f| overlaps(&f.range, r));
        let whole = touching.fold(r.clone(), |w, f| w.start.min(f.range.start)..w.end.max(f.range.end));
        list.retain(|f| !overlaps(&f.range, &whole));
        list.push(Finding::new(whole, Kind::Other));
        list.sort_by_key(|f| f.range.start);
    }
    // As the window does it: what repeats a hidden value is asked about, and hidden too.
    let mut hidden = hide::hide(&source, &ps, &findings, seed).map_err(|e| format!("not hidden: {e}"))?;
    for _ in 0..8 {
        let more = hide::exposed(&ps, &findings, &BTreeSet::new());
        if hidden.leaks.is_empty() || more.is_empty() {
            break;
        }
        for (i, r) in more {
            let list = &mut findings[i];
            let touching = list.iter().filter(|f| overlaps(&f.range, &r));
            let whole = touching.fold(r.clone(), |w, f| w.start.min(f.range.start)..w.end.max(f.range.end));
            list.retain(|f| !overlaps(&f.range, &whole));
            list.push(Finding::new(whole, Kind::Other));
            list.sort_by_key(|f| f.range.start);
        }
        hidden = hide::hide(&source, &ps, &findings, seed).map_err(|e| format!("not hidden: {e}"))?;
    }
    if hidden.unchecked {
        return Err("the check after hiding did not run".into());
    }
    if !hidden.leaks.is_empty() {
        tally.add("refused");
        return Ok(());
    }
    tally.add("hidden");
    let sent = Package::read(&hidden.file).map_err(|e| format!("the sent file: {e}"))?;
    let now = sent.paragraphs().map_err(|e| format!("the sent file: {e}"))?;
    left_open(&now, &hidden.replacements, tally)?;
    let to = hidden.lang;
    let list = restore::spellings(&hidden.replacements, to, to, &mut NoPhrases);
    let from = Source { package: &source, paragraphs: &ps, replacements: &hidden.replacements, lang: to };
    let back = restore::restore(&from, &sent, to, &list).map_err(|e| format!("not restored: {e}"))?;
    let back = Package::read(&back.file).and_then(|p| p.paragraphs()).map_err(|e| format!("the finished file: {e}"))?;
    if texts(&back) != texts(&ps) {
        if !hidden.unsure.is_empty() {
            tally.add("said to be unsure");
            return Ok(());
        }
        let other =
            (0..ps.len().max(back.len())).find(|i| ps.get(*i).map(|p| &p.text) != back.get(*i).map(|p| &p.text));
        let of = |ps: &[Paragraph]| other.and_then(|i| ps.get(i)).map(|p| p.text.clone());
        return Err(format!("not the same text: {:?} -> {:?} -> {:?}", of(&ps), of(&now), of(&back)));
    }
    // The other languages: nothing is compared, but nothing may stop.
    let other = [Lang::Ru, Lang::Be, Lang::Uk, Lang::En, Lang::It][seed as usize % 5];
    let list = restore::spellings(&hidden.replacements, to, other, &mut NoPhrases);
    restore::restore(&from, &sent, other, &list).map_err(|e| format!("not restored into another language: {e}"))?;
    Ok(())
}

/// No hidden value stands in the sent file as words of its own. The program has bounds of its own here: a word in small
/// letters is at most a question, common nouns stay («the price» gives nobody away), and so do numbers under five
/// digits.
fn left_open(sent: &[Paragraph], list: &[hide::Replacement], tally: &mut Tally) -> Result<(), String> {
    // An invisible sign joins two words into one.
    let clear = |t: &str| t.replace(['\u{ad}', '\u{200b}', '\u{feff}'], "");
    let solid = |t: &str| clear(t).split_whitespace().collect::<Vec<_>>().join(" ");
    let all: Vec<String> = sent.iter().map(|p| solid(&p.text)).collect();
    let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
    let stands = |value: &str, text: &str| {
        text.match_indices(value)
            .any(|(at, w)| edge(text[..at].chars().next_back()) && edge(text[at + w.len()..].chars().next()))
    };
    for r in list {
        let value = solid(&r.original);
        let signs = value.chars().filter(|c| c.is_alphanumeric()).count();
        if signs < 4 || !r.kind.hidden_by_default() {
            continue;
        }
        // Among the pieces these are the common nouns.
        let common = |w: &str| {
            let list = ["price", "grace", "savings", "bank", "high", "street", "marine", "supplies", "ромашка"];
            list.contains(&w.to_lowercase().as_str())
        };
        let capital = value.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_uppercase);
        let digits = value.chars().filter(char::is_ascii_digit).count();
        // The guessing model calls a name a telephone; the number of a law stays wherever it is seen to be one.
        // Letters of a web address with blanks between them («T T P S») are no value either.
        let scrap = value.starts_with("T T P S");
        let odd = scrap
            || digits == 0 && !matches!(r.kind, Kind::Person | Kind::Org | Kind::Address | Kind::City | Kind::Other);
        let strict = (capital || digits >= 5) && !odd && value != "241/1990" && !value.split(' ').all(common);
        for text in &all {
            if stands(&value, text) || stands(&value.to_uppercase(), text) {
                if strict {
                    return Err(format!("still visible: {:?} {value:?} in {text:?}", r.kind));
                }
                tally.add("small letters or a short number stay");
            } else if stands(&value.to_lowercase(), text) {
                tally.add("the same in small letters stays");
            }
        }
    }
    Ok(())
}

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The road of the window with a person who presses buttons at random when the translation has come back.
fn by_window(parts: &[Part], seed: u64, silent: bool, tally: &mut Tally) -> Result<(), String> {
    // Only every sixth paper comes here.
    let hard = seed / 6 % 3 != 0;
    let source = package(parts, seed / 6 % 2 == 0, hard);
    let own = source.paragraphs().map_err(|e| e.to_string())?;
    let dir = Folder(std::env::temp_dir().join(format!("shirma-generated-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(dir.0.join("data")).map_err(|e| e.to_string())?;
    Settings { open: Some(BTreeSet::new()), ..Settings::default() }
        .save(&dir.0.join("data"))
        .map_err(|e| format!("{e:?}"))?;
    let mind = Guess { silent, seed };
    let wake = Box::new(move |_: &_, _| Ok(Box::new(mind.clone()) as Box<dyn Mind>));
    let desk = Desk::new(&dir.0.join("data"), &[dir.0.join("out")], Path::new("missing.so"), wake)?;
    let call = |command: &str, args: Value| desk.call(command, &args).map_err(|e| format!("{command}: {e}"));
    let wait = || -> Result<Value, String> {
        for _ in 0..10_000 {
            let s = call("status", json!({}))?;
            if s["state"] != "working" {
                return Ok(s);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err("the work does not end".into())
    };
    let path = dir.0.join("in.docx");
    std::fs::write(&path, source.write().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    call("open", json!({ "path": path }))?;
    let s = wait()?;
    let Some(id) = s["id"].as_str().map(str::to_string) else {
        let empty = own.iter().all(|p| p.text.trim().is_empty());
        return if empty { Ok(()) } else { Err(format!("not opened: {s}")) };
    };
    let args = json!({ "id": id });
    let (mut sent, mut unsure) = (Value::Null, false);
    for _ in 0..12 {
        let review = call("review", args.clone())?;
        if review["unchecked"].as_u64().is_some_and(|n| n > 0) || review["unchecked"] == true {
            call("checked", args.clone())?;
        }
        if review["doubts"].as_u64().is_some_and(|n| n > 0) {
            call("hide_all", args.clone())?;
        }
        let v = call("save", args.clone())?;
        if v["step"] == "reading" {
            wait()?;
        } else if v["unsure"] == true {
            unsure = true;
            sent = call("save", json!({"id": id, "anyway": true}))?["path"].clone();
            break;
        } else if v["path"].is_string() {
            sent = v["path"].clone();
            break;
        }
    }
    if !sent.is_string() {
        tally.add("window: refused");
        return Ok(());
    }
    tally.add("window: saved");
    call("translated", json!({"id": id, "path": sent}))?;
    let s = wait()?;
    if s["state"] != "ready" {
        // A file without a single stand-in cannot be known again.
        tally.add("window: not known again");
        return Ok(());
    }
    let finish = || -> Result<Vec<String>, String> {
        let v = call("finish", json!({"id": id, "seen": true}))?;
        let path = v["path"].as_str().ok_or(format!("not finished: {v}"))?;
        let file = std::fs::read(path).map_err(|e| e.to_string())?;
        let ps = Package::read(&file).and_then(|p| p.paragraphs()).map_err(|e| e.to_string())?;
        Ok(ps.into_iter().map(|p| p.text).collect())
    };
    let table = call("returning", args.clone())?;
    let page = call("returning_page", args.clone())?;
    if hard && page["firm"] == true {
        tally.add("window: hard page");
    }
    placed(&table, &page)?;
    let done = finish()?;
    if done != texts(&own) {
        if !unsure {
            let other = done.iter().zip(texts(&own)).find(|(a, b)| a != b);
            return Err(format!("not the same text in the window: {} {} {other:?}", done.len(), own.len()));
        }
        tally.add("window: said to be unsure");
    }
    let mut d = Dice::new(seed);
    for _ in 0..4 {
        let (table, page) = (call("returning", args.clone())?, call("returning_page", args.clone())?);
        placed(&table, &page)?;
        let rows = table["rows"].as_array().cloned().unwrap_or_default();
        let lines = page["lines"].as_array().cloned().unwrap_or_default();
        if rows.is_empty() || lines.is_empty() {
            break;
        }
        let row = &rows[d.below(rows.len())];
        let i = d.below(lines.len());
        let size = lines[i]["text"].as_str().unwrap_or("").encode_utf16().count();
        let from = d.below(size + 1);
        // What the program refuses in words is an answer; a panic is seen by the hook.
        let _ = match d.below(5) {
            0 | 1 => {
                let to = (from + d.below(9)).min(size);
                desk.call("returning_put", &json!({"id": id, "row": row["id"], "paragraph": i, "from": from, "to": to}))
            }
            2 => desk.call("returning_change", &json!({"id": id, "row": row["id"], "result": piece(&mut d)})),
            3 => {
                let p = &row["places"][0];
                desk.call(
                    "returning_take",
                    &json!({"id": id, "row": row["id"], "paragraph": p["paragraph"], "from": p["from"]}),
                )
            }
            _ => {
                let l = if lines[i]["own"].is_null() { &lines[i] } else { &lines[i]["own"] };
                let text = format!("{} {}", l["text"].as_str().unwrap_or(""), piece(&mut d));
                desk.call("returned_edit", &json!({"id": id, "paragraph": l["i"], "text": text}))
            }
        };
        if d.one_in(3) {
            let _ = desk.call("returned_undo", &args);
        }
    }
    placed(&call("returning", args.clone())?, &call("returning_page", args.clone())?)?;
    finish()?;
    Ok(())
}

/// Every place of the table is on the page.
fn placed(table: &Value, page: &Value) -> Result<(), String> {
    for p in table["rows"].as_array().into_iter().flatten().flat_map(|r| r["places"].as_array().into_iter().flatten()) {
        let Some(i) = p["paragraph"].as_u64() else { continue };
        let text: Vec<u16> = page["lines"][i as usize]["text"].as_str().unwrap_or("").encode_utf16().collect();
        let (from, to) = (p["from"].as_u64().unwrap_or(0) as usize, p["to"].as_u64().unwrap_or(0) as usize);
        let found = text.get(from..to).map(String::from_utf16_lossy);
        if found.as_deref() != p["found"].as_str() {
            return Err(format!("another place on the page: {p} {:?}", page["lines"][i as usize]["text"]));
        }
    }
    Ok(())
}

fn overlaps(a: &std::ops::Range<usize>, b: &std::ops::Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

type Way = fn(&[Part], u64, bool, &mut Tally) -> Result<(), String>;

fn tried(way: Way, parts: &[Part], seed: u64, silent: bool, tally: &mut Tally) -> Result<(), String> {
    panics();
    let answer = catch_unwind(AssertUnwindSafe(|| way(parts, seed, silent, tally)));
    let fell = panics();
    match answer {
        _ if !fell.is_empty() => Err(format!("panic: {}", fell.join(" | "))),
        Ok(answer) => answer,
        Err(_) => Err("panic".into()),
    }
}

/// What a fault is about, without the words of this paper.
fn sort_of(fault: &str) -> String {
    let end = if fault.starts_with("panic") { fault.find(".rs:").map(|i| i + 9) } else { fault.find(':') };
    fault.chars().take(end.unwrap_or(40)).collect()
}

/// The smallest paper with the same fault.
fn smallest(way: Way, mut parts: Vec<Part>, seed: u64, silent: bool, sort: &str) -> Vec<Part> {
    let same = |p: &[Part]| tried(way, p, seed, silent, &mut Tally::default()).is_err_and(|e| sort_of(&e) == sort);
    let mut budget = 400;
    loop {
        let mut shorter: Vec<Vec<Part>> = Vec::new();
        for n in 0..parts.len() {
            let with = |new: Option<Part>| {
                let mut out = parts.clone();
                out.splice(n..=n, new);
                out
            };
            shorter.push(with(None));
            match &parts[n] {
                Part::Text(l) => shorter.extend((0..l.len()).map(|k| {
                    let mut l = l.clone();
                    l.remove(k);
                    with(Some(Part::Text(l)))
                })),
                Part::Table(rows) => shorter.extend((0..rows.len()).map(|k| {
                    let mut rows = rows.clone();
                    rows.remove(k);
                    with((!rows.is_empty()).then_some(Part::Table(rows)))
                })),
            }
        }
        let next = shorter.into_iter().find(|p| {
            budget -= 1;
            budget > 0 && same(p)
        });
        match next {
            Some(p) => parts = p,
            None => return parts,
        }
    }
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

#[test]
fn papers_made_of_random_pieces_go_the_whole_way() {
    std::panic::set_hook(Box::new(|info| {
        let what = info.payload_as_str().unwrap_or("?").chars().take(160).collect::<String>();
        let at = info.location().map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
        PANICS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(format!("{at} {what}"));
    }));
    let long = number("SHIRMA_GENERATED").map(Duration::from_secs);
    let first = number("SHIRMA_SEED").unwrap_or(1);
    let only = number("SHIRMA_ONLY");
    let (tell, told) = mpsc::channel::<(u64, Option<String>)>();
    let work = std::thread::spawn(move || {
        let (start, mut tally) = (Instant::now(), Tally::default());
        let mut known: BTreeMap<String, usize> = BTreeMap::new();
        for seed in first.. {
            let end = match (only, long) {
                (Some(_), _) => seed > first,
                (_, Some(time)) => start.elapsed() > time,
                _ => seed >= first + 100,
            };
            if end {
                break;
            }
            let parts = paper(&mut Dice::new(seed));
            // The window writes files and takes longer.
            let ways: &[(&str, Way)] =
                if seed % 6 == 0 { &[("hand", by_hand), ("window", by_window)] } else { &[("hand", by_hand)] };
            for (name, way) in ways {
                for silent in [true, false] {
                    let _ = tell.send((seed, None));
                    let Err(fault) = tried(*way, &parts, seed, silent, &mut tally) else { continue };
                    let sort = format!("{name} {}", sort_of(&fault));
                    let count = known.entry(sort).or_default();
                    *count += 1;
                    if *count > 3 {
                        continue;
                    }
                    let small = smallest(*way, parts.clone(), seed, silent, &sort_of(&fault));
                    let again = tried(*way, &small, seed, silent, &mut Tally::default()).err().unwrap_or(fault);
                    let _ = tell
                        .send((seed, Some(format!("seed {seed}, {name}, silent {silent}: {again}\n    {small:?}"))));
                }
            }
        }
        println!("{tally:?} {known:?} {:?}", start.elapsed());
    });
    let (mut faults, mut now) = (Vec::new(), first);
    loop {
        match told.recv_timeout(Duration::from_secs(60)) {
            Ok((seed, None)) => now = seed,
            Ok((_, Some(fault))) => {
                eprintln!("{fault}");
                faults.push(fault);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("seed {now} does not end\n{}", faults.join("\n")),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    assert!(work.join().is_ok(), "the test itself stopped at seed {now}: {:?}", panics());
    assert!(faults.is_empty(), "{} faults:\n{}", faults.len(), faults.join("\n"));
}
