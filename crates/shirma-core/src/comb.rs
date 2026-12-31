//! Words written one letter at a time: a letter in every cell of a form, or with blanks between the letters.
//!
//! A row of such cells is read as one word that stands in its first cell ([`join`]); every letter keeps its own place
//! in the XML, so the new text goes back letter by letter ([`deal`]). Letters with blanks inside one paragraph
//! («И В А Н О В») keep their text, because a heading may be written so on purpose: only the search reads them as a
//! word ([`View`]).

use crate::docx::{Paragraph, Place, Segment};
use crate::rules::{Finding, overlaps};
use crate::xml;
use std::collections::BTreeMap;
use std::ops::Range;

/// Fewer letters than this may stand alone by chance.
const LEAST: usize = 4;
/// Numbers in a sentence with blanks between them are usually marks: «5 4 5 4».
const LEAST_DIGITS: usize = 6;
/// Empty boxes between two words.
const BLANK_CELLS: usize = 2;

fn is_blank(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}' | '\u{200b}')
}

fn is_mark(c: char) -> bool {
    matches!(c, '.' | '/' | '-')
}

/// Not «1 2 3 4 5» or «А Б В Г», the heads of columns, and not «X X X X».
fn says_something(letters: &[char]) -> bool {
    let solid: Vec<char> = letters.iter().copied().filter(|c| c.is_alphanumeric()).collect();
    let marks = letters.iter().filter(|c| is_mark(**c)).count();
    let next = solid.windows(2).all(|w| w[1] as u32 == w[0] as u32 + 1);
    let same = solid.windows(2).all(|w| w[1] == w[0]);
    solid.len() >= LEAST && !next && !same && marks * 3 <= solid.len()
}

/// One box of a row: the paragraph with the letter, the letter, its segment.
struct Letter {
    paragraph: usize,
    column: usize,
    letter: char,
    segment: Segment,
}

enum Box {
    Letter(Letter),
    Blank,
    Text,
}

/// Joins the rows of single letters of one part. The number of paragraphs stays the same: the other boxes are empty.
pub(crate) fn join(src: &str, list: &mut [(Paragraph, Place)]) {
    let mut rows: BTreeMap<(usize, usize), BTreeMap<usize, Vec<usize>>> = BTreeMap::new();
    for (i, (_, place)) in list.iter().enumerate() {
        if let Some(c) = place.cell {
            rows.entry((c.table, c.row)).or_default().entry(c.column).or_default().push(i);
        }
    }
    let mut found: Vec<(usize, Vec<Letter>)> = Vec::new();
    for ((table, _), cells) in rows {
        let mut run: Vec<Letter> = Vec::new();
        for (column, inside) in cells {
            match look(src, list, column, &inside) {
                Box::Letter(l) => {
                    if run.last().is_some_and(|last| l.column - last.column > BLANK_CELLS + 1) {
                        found.push((table, std::mem::take(&mut run)));
                    }
                    run.push(l);
                }
                Box::Blank => {}
                Box::Text => found.push((table, std::mem::take(&mut run))),
            }
        }
        found.push((table, run));
    }
    found.retain(|(_, run)| is_comb(run));
    // Three rows of digits of one width are a table of marks, not numbers of a form.
    let digits = |run: &[Letter]| run.iter().all(|l| !l.letter.is_alphabetic());
    let span = |run: &[Letter]| (run[0].column, run[run.len() - 1].column);
    let grid: Vec<bool> = found
        .iter()
        .map(|(table, run)| {
            let twin = |(t, r): &&(usize, Vec<Letter>)| t == table && digits(r) && span(r) == span(run);
            digits(run) && found.iter().filter(twin).count() >= 3
        })
        .collect();
    for ((_, run), _) in found.into_iter().zip(grid).filter(|(_, grid)| !grid) {
        write_word(list, run);
    }
}

fn look(src: &str, list: &[(Paragraph, Place)], column: usize, inside: &[usize]) -> Box {
    let mut full = inside.iter().filter(|i| {
        let p = &list[**i].0;
        !p.text.chars().all(is_blank) || !p.pictures.is_empty()
    });
    let (Some(&i), None) = (full.next(), full.next()) else {
        return if inside.iter().all(|i| list[*i].0.text.chars().all(is_blank)) { Box::Blank } else { Box::Text };
    };
    let p = &list[i].0;
    let mut letters = p.text.char_indices().filter(|(_, c)| !is_blank(*c));
    let (Some((at, letter)), None) = (letters.next(), letters.next()) else { return Box::Text };
    if !letter.is_alphanumeric() && !is_mark(letter) || !p.pictures.is_empty() {
        return Box::Text;
    }
    match p.segments.iter().find(|s| s.text.contains(&at)).and_then(|s| s.narrowed(src, letter)) {
        Some(segment) => Box::Letter(Letter { paragraph: i, column, letter, segment }),
        None => Box::Text,
    }
}

fn is_comb(run: &[Letter]) -> bool {
    let letters: Vec<char> = run.iter().map(|l| l.letter).collect();
    if !says_something(&letters) {
        return false;
    }
    // Marks scattered over a row are not a word: somewhere four boxes stand side by side, or it is a long number.
    let parts = run.chunk_by(|a, b| b.column == a.column + 1).map(<[Letter]>::len).max().unwrap_or(0);
    parts >= LEAST || letters.iter().filter(|c| c.is_ascii_digit()).count() >= LEAST_DIGITS
}

fn write_word(list: &mut [(Paragraph, Place)], run: Vec<Letter>) {
    let mut text = String::new();
    let mut segments: Vec<Segment> = Vec::new();
    let first = run[0].paragraph;
    let mut column = run[0].column;
    for l in &run {
        let p = &mut list[l.paragraph].0;
        p.text.clear();
        p.segments.clear();
    }
    for l in run {
        if l.column > column + 1 {
            segments.push(l.segment.blank(text.len()));
            text.push(' ');
        }
        column = l.column;
        let start = text.len();
        text.push(l.letter);
        segments.push(l.segment.moved(start..text.len()));
    }
    let p = &mut list[first].0;
    (p.text, p.segments, p.comb) = (text, segments, true);
}

/// XML edits that write a word into its boxes. Another number of letters loses nothing: the last box takes the rest,
/// or the last boxes stay empty.
pub(crate) fn deal(p: &Paragraph, new: &str) -> Vec<(Range<usize>, String)> {
    let mut groups: Vec<Vec<&Segment>> = vec![Vec::new()];
    for s in &p.segments {
        match groups.last_mut() {
            Some(last) if !s.is_fixed() => last.push(s),
            _ => groups.push(Vec::new()),
        }
    }
    let words: Vec<&str> = new.split(is_blank).filter(|w| !w.is_empty()).collect();
    let pairs: Vec<(Vec<&Segment>, String)> = if words.len() == groups.len() {
        groups.into_iter().zip(words.into_iter().map(str::to_string)).collect()
    } else {
        vec![(groups.concat(), words.join(" "))]
    };
    let mut out = Vec::new();
    for (boxes, word) in pairs {
        let mut rest = word.as_str();
        for (i, s) in boxes.iter().enumerate() {
            let one = rest.chars().next().map_or(0, char::len_utf8);
            let end = if i + 1 == boxes.len() { rest.len() } else { one };
            if rest[..end] != p.text[s.text.clone()] {
                out.extend(s.place().map(|r| (r, xml::escape(&rest[..end]))));
            }
            rest = &rest[end..];
        }
    }
    out
}

/// Letters with blanks between them: the place in the text and, for each character of the word, its own place. A wider
/// gap divides words.
struct Loose {
    range: Range<usize>,
    letters: Vec<(char, Range<usize>)>,
}

fn loose(text: &str) -> Vec<Loose> {
    let chars: Vec<(usize, char)> = text.char_indices().filter(|(_, c)| *c != '\u{200b}').collect();
    let single = |i: usize| {
        let c = chars[i].1;
        (c.is_alphanumeric() || is_mark(c))
            && (i == 0 || is_blank(chars[i - 1].1) || !chars[i - 1].1.is_alphanumeric() && !is_mark(chars[i - 1].1))
            && chars.get(i + 1).is_none_or(|(_, c)| is_blank(*c) || !c.is_alphanumeric() && !is_mark(*c))
    };
    let mut runs: Vec<Vec<usize>> = vec![Vec::new()];
    for i in 0..chars.len() {
        if is_blank(chars[i].1) && chars[i].1 != '\n' {
            continue;
        }
        let near = |last: &usize| i - last <= 8 && chars[last + 1..i].iter().all(|(_, c)| is_blank(*c));
        let run = runs.last_mut().expect("there is always one");
        if !single(i) {
            runs.push(Vec::new());
        } else if run.last().is_none_or(near) {
            run.push(i);
        } else {
            runs.push(vec![i]);
        }
    }
    let mut out = Vec::new();
    for mut run in runs {
        // «… - И В А Н О В»: a dash before the word is not its letter.
        while run.first().is_some_and(|i| is_mark(chars[*i].1)) {
            run.remove(0);
        }
        while run.last().is_some_and(|i| is_mark(chars[*i].1)) {
            run.pop();
        }
        let letters: Vec<char> = run.iter().map(|i| chars[*i].1).collect();
        if !says_something(&letters)
            || !letters.iter().any(|c| c.is_alphabetic())
                && letters.iter().filter(|c| c.is_alphanumeric()).count() < LEAST_DIGITS
        {
            continue;
        }
        // «в 5 а и 7 б», «A 4 и B 5» are words of a sentence: few signs of both sorts, or a capital after a small letter.
        let mixed = letters.iter().any(|c| c.is_ascii_digit()) && letters.iter().any(|c| c.is_alphabetic());
        let least = run.windows(2).map(|w| w[1] - w[0]).min().unwrap_or(1);
        let turns = run
            .windows(2)
            .any(|w| w[1] - w[0] < least + 2 && chars[w[0]].1.is_lowercase() && chars[w[1]].1.is_uppercase());
        if mixed && letters.len() < LEAST_DIGITS || turns {
            continue;
        }
        let place = |i: usize| chars[i].0..chars[i].0 + chars[i].1.len_utf8();
        let mut word = vec![(chars[run[0]].1, place(run[0]))];
        for w in run.windows(2) {
            if w[1] - w[0] >= least + 2 {
                word.push((' ', place(w[0]).end..place(w[1]).start));
            }
            word.push((chars[w[1]].1, place(w[1])));
        }
        out.push(Loose { range: place(run[0]).start..place(run[run.len() - 1]).end, letters: word });
    }
    out
}

/// «И В А Н О В» → «ИВАНОВ» for a text that is nothing else; the other texts as they are.
pub(crate) fn solid(text: &str) -> String {
    if !is_loose(text) {
        return text.to_string();
    }
    match &loose(text)[..] {
        [one] => one.letters.iter().map(|(c, _)| *c).collect(),
        _ => text.chars().filter(|c| !is_blank(*c)).collect(),
    }
}

/// Every word of it is one character long, and there are several.
pub(crate) fn is_loose(text: &str) -> bool {
    let mut words = text.split(is_blank).filter(|w| !w.is_empty()).peekable();
    let mut count = 0;
    words.all(|w| {
        count += 1;
        w.chars().count() == 1
    }) && count >= 2
}

/// A mock in the shape of the original: a letter for a letter and a digit for a digit, blanks where they were. `n`
/// gives other letters when these are taken.
pub(crate) fn shaped(mock: &str, original: &str, n: usize) -> String {
    let upper = original.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase);
    let turn = |c: char| if upper { c.to_uppercase().next().unwrap_or(c) } else { c };
    let mut letters: Vec<char> = mock.chars().filter(|c| c.is_alphabetic()).map(turn).collect();
    let digits: Vec<char> = mock.chars().filter(char::is_ascii_digit).collect();
    if letters.is_empty() {
        letters = original.chars().filter(|c| c.is_alphabetic()).collect();
        letters.reverse();
    }
    let size = original.chars().filter(|c| c.is_alphanumeric()).count();
    let (mut l, mut d) = (0, 0);
    original
        .chars()
        .map(|c| {
            if c.is_ascii_digit() {
                let own = c.to_digit(10).unwrap_or(0) as usize;
                // Too few digits in the mock: every digit moves by its place.
                let new = digits.get(d).filter(|_| digits.len() >= size && n == 0).copied();
                let new = new.unwrap_or_else(|| char::from(b'0' + ((own + 3 + (d * 7 + n) % 6) % 10) as u8));
                d += 1;
                new
            } else if c.is_alphabetic() {
                let new = letters[(l + n * l) % letters.len()];
                l += 1;
                new
            } else {
                c
            }
        })
        .collect()
}

/// Whether the mock will be read as one word again.
pub(crate) fn holds(mock: &str) -> bool {
    let letters: Vec<char> = mock.chars().filter(|c| !is_blank(*c)).collect();
    letters.iter().filter(|c| c.is_alphanumeric()).count() < LEAST || says_something(&letters)
}

/// Finds these letters in the text, with blanks between them or without: the place and whether it has blanks.
pub(crate) fn find(text: &str, word: &str) -> Vec<(Range<usize>, bool)> {
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let want: Vec<char> = word.chars().filter(|c| !is_blank(*c)).map(low).collect();
    let have: Vec<(usize, char)> = text.char_indices().filter(|(_, c)| !is_blank(*c)).collect();
    if want.is_empty() {
        return Vec::new();
    }
    let hit = |w: &&[(usize, char)]| w.iter().zip(&want).all(|((_, c), k)| low(*c) == *k);
    have.windows(want.len())
        .filter(hit)
        .map(|w| w[0].0..w[w.len() - 1].0 + w[w.len() - 1].1.len_utf8())
        .filter(|r| {
            let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
            edge(text[..r.start].chars().next_back()) && edge(text[r.end..].chars().next())
        })
        .map(|r| (r.clone(), text[r].contains(is_blank)))
        .collect()
}

/// The original written the way its mock stood in the translation.
pub(crate) fn written(original: &str, hit: &str) -> String {
    let gaps: Vec<&str> = hit.split(|c| !is_blank(c)).collect();
    let letters: Vec<char> = original.chars().filter(|c| !is_blank(*c)).collect();
    // As many letters: the same blanks between them.
    if gaps.len() == letters.len() + 1 {
        let pairs = letters.iter().zip(&gaps[1..]);
        return pairs.map(|(c, gap)| format!("{c}{gap}")).collect::<String>().trim_end_matches(is_blank).to_string();
    }
    solid(original)
        .split(' ')
        .map(|w| w.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("   ")
}

/// The document as the search reads it: «И В А Н О В» is one word there.
pub(crate) struct View {
    pub ps: Vec<Paragraph>,
    /// For the paragraphs that differ: where every byte of the new text stood, and the end.
    maps: BTreeMap<usize, Vec<usize>>,
    /// Words that were written letter by letter, in cells too.
    pub words: Vec<(usize, Range<usize>)>,
}

impl View {
    pub fn new(ps: &[Paragraph]) -> View {
        let mut view = View { ps: ps.to_vec(), maps: BTreeMap::new(), words: Vec::new() };
        for (i, p) in ps.iter().enumerate() {
            if p.comb {
                view.words.push((i, 0..p.text.len()));
                continue;
            }
            let (text, map, words) = squeezed(&p.text);
            if !words.is_empty() {
                view.words.extend(words.into_iter().map(|w| (i, w)));
                view.maps.insert(i, map);
                view.ps[i].text = text;
            }
        }
        view
    }

    /// From a place in this text to the place in the document.
    pub fn back(&self, i: usize, r: &Range<usize>) -> Range<usize> {
        match self.maps.get(&i) {
            // One blank between words may stand for several there, and for wide ones.
            Some(map) if r.start < r.end && self.ps[i].text[..r.end].ends_with(' ') => map[r.start]..map[r.end],
            Some(map) if r.start < r.end => map[r.start]..map[r.end - 1] + 1,
            _ => r.clone(),
        }
    }

    /// From a place in the document to the place here.
    pub fn there(&self, i: usize, r: &Range<usize>) -> Range<usize> {
        let Some(map) = self.maps.get(&i) else { return r.clone() };
        let text = &self.ps[i].text;
        let mut start = map.partition_point(|at| *at < r.start).min(text.len());
        let mut end = map[..text.len()].partition_point(|at| *at < r.end);
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        while !text.is_char_boundary(end) {
            end += 1;
        }
        start..end.max(start)
    }

    pub fn findings_there(&self, findings: &[Vec<Finding>]) -> Vec<Vec<Finding>> {
        let turn = |i: usize, f: &Finding| Finding { range: self.there(i, &f.range), ..f.clone() };
        findings.iter().enumerate().map(|(i, l)| l.iter().map(|f| turn(i, f)).collect()).collect()
    }

    /// The words written letter by letter that nothing covers.
    pub fn bare(&self, findings: &[Vec<Finding>], doubts: &[(usize, Range<usize>)]) -> Vec<(usize, Range<usize>)> {
        let covered = |(i, r): &(usize, Range<usize>)| {
            findings[*i].iter().any(|f| f.kind.hidden_by_default() && overlaps(&f.range, r))
                || doubts.iter().any(|(n, d)| n == i && overlaps(d, r))
        };
        self.words.iter().filter(|w| !covered(w)).cloned().collect()
    }
}

/// The text without the blanks between the letters of such words, where each byte stood, and the words.
fn squeezed(text: &str) -> (String, Vec<usize>, Vec<Range<usize>>) {
    let (mut out, mut map, mut words) = (String::new(), Vec::new(), Vec::new());
    let mut pos = 0;
    let copy = |out: &mut String, map: &mut Vec<usize>, r: Range<usize>| {
        map.extend(r.clone());
        out.push_str(&text[r]);
    };
    for w in loose(text) {
        copy(&mut out, &mut map, pos..w.range.start);
        let start = out.len();
        for (c, r) in &w.letters {
            if *c == ' ' {
                map.push(r.start);
                out.push(' ');
            } else {
                copy(&mut out, &mut map, r.clone());
            }
        }
        words.push(start..out.len());
        pos = w.range.end;
    }
    copy(&mut out, &mut map, pos..text.len());
    map.push(text.len());
    (out, map, words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::{self, FindError, Finder};
    use crate::docx::Package;
    use crate::hide::{self, Hidden};
    use crate::lang::to_latin;
    use crate::restore::{NoPhrases, Restored, Source, restore, spellings};
    use crate::rules::Kind;
    use std::collections::BTreeSet;

    struct Fake(Vec<(Kind, &'static str)>);

    impl Finder for Fake {
        fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
            let seen = self.0.iter().filter(|(_, q)| page.contains(q));
            Ok(seen.map(|(k, q)| (*k, q.to_string())).collect())
        }
    }

    /// Lines; a line with `|` is a row of a table, and an empty cell is an empty box.
    fn document(lines: &[&str]) -> Package {
        let run = |t: &str| {
            let look = "<w:rPr><w:b/></w:rPr>";
            format!(
                "<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r>{look}<w:t xml:space=\"preserve\">{t}</w:t></w:r></w:p>"
            )
        };
        let line = |l: &&str| {
            if !l.contains('|') {
                return run(l);
            }
            let cells: String = l.split('|').map(|c| format!("<w:tc>{}</w:tc>", run(c))).collect();
            format!("<w:tbl><w:tr>{cells}</w:tr></w:tbl>")
        };
        let mut p = Package::plain(&["x"]);
        let src = p.part_str("word/document.xml").unwrap().to_string();
        let (from, to) = (src.find("<w:p>").unwrap(), src.rfind("</w:p>").unwrap() + "</w:p>".len());
        let body: String = lines.iter().map(line).collect();
        p.set("word/document.xml", [&src[..from], &body, &src[to..]].concat().into_bytes());
        p
    }

    fn boxes(p: &Package) -> Vec<String> {
        let apart = Package { apart: true, ..p.clone() };
        apart.paragraphs().unwrap().into_iter().map(|p| p.text).collect()
    }

    fn joined(cells: &[String]) -> String {
        cells.concat()
    }

    fn hidden(p: &Package, model: Vec<(Kind, &'static str)>) -> (Hidden, Vec<String>) {
        let ps = p.paragraphs().unwrap();
        let d = detect::detect(&ps, &mut Fake(model), |_, _| {});
        let on = detect::chosen(&d.findings, Kind::hidden_by_default);
        let h = hide::hide(p, &ps, &on, 3).unwrap();
        assert!(h.leaks.is_empty(), "{:?}", h.leaks);
        let asked = d.doubts.iter().map(|(i, r)| ps[*i].text[r.clone()].to_string()).collect();
        (h, asked)
    }

    fn back(p: &Package, h: &Hidden, sent: &Package, to: crate::lang::Lang) -> Restored {
        let ps = p.paragraphs().unwrap();
        let source = Source { package: p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
        let list = spellings(&h.replacements, h.lang, to, &mut NoPhrases);
        restore(&source, sent, to, &list).unwrap()
    }

    #[test]
    fn a_name_in_boxes_is_hidden_letter_by_letter_and_comes_back() {
        let p = document(&[
            "Анкета заявителя для получения справки",
            "Фамилия|Д|У|Б|Р|О|В|С|К|И|Й| | |",
            "Дубровский работает на заводе",
        ]);
        assert_eq!(p.paragraphs().unwrap()[2].text, "ДУБРОВСКИЙ");
        let (h, _) = hidden(&p, vec![(Kind::Person, "Дубровский")]);
        let sent = Package::read(&h.file).unwrap();
        let (was, now) = (boxes(&p), boxes(&sent));
        assert_eq!(was.len(), now.len());
        assert!(now[2..12].iter().all(|c| c.chars().count() == 1), "{now:?}");
        assert!(!joined(&now).to_lowercase().contains("дубровск"), "{now:?}");
        let r = back(&p, &h, &sent, h.lang);
        let again = Package::read(&r.file).unwrap();
        assert_eq!(boxes(&again), was);
        let look = |p: &Package| p.part_str("word/document.xml").unwrap().matches("<w:b/>").count();
        assert_eq!(look(&again), look(&p));
    }

    #[test]
    fn boxes_that_the_translator_joined_or_lost_come_back_too() {
        let p =
            document(&["Анкета заявителя для получения справки", "Фамилия|К|О|В|А|Л|Ь", "Подпись заявителя и дата"]);
        let (h, _) = hidden(&p, vec![(Kind::Person, "КОВАЛЬ")]);
        let mock = h.replacements[0].mock.clone();
        for row in [format!("Фамилия|{mock}"), format!("Фамилия|{mock}| | | | |"), format!("Фамилия: {mock}")]
        {
            let sent = document(&["Анкета заявителя для получения справки", &row, "Подпись заявителя и дата"]);
            let r = back(&p, &h, &sent, h.lang);
            assert!(r.missing.is_empty(), "{row}: {r:?}");
            let text = joined(&boxes(&Package::read(&r.file).unwrap()));
            assert!(text.contains("КОВАЛЬ") && !text.contains(&mock), "{row}: {text}");
        }
        // Another alphabet has another number of letters: nothing is lost.
        let row: Vec<String> = to_latin(&mock, h.lang).chars().map(String::from).collect();
        let row = format!("Surname|{}", row.join("|"));
        let sent = document(&["Form of the applicant for a certificate", &row, "Signature of the applicant and date"]);
        let r = back(&p, &h, &sent, crate::lang::Lang::En);
        let text = joined(&boxes(&Package::read(&r.file).unwrap()));
        assert!(text.to_uppercase().contains("KOVAL"), "{text}");
    }

    #[test]
    fn letters_with_blanks_are_a_word_for_the_search() {
        for name in ["К О В А Л Ь", "К\u{a0}О\u{a0}В\u{a0}А\u{a0}Л\u{a0}Ь", "К\tО\tВ\tА\tЛ\tЬ", "К  О  В  А  Л  Ь"]
        {
            let line = format!("Фамилия: {name}, город");
            let p = document(&["З А Я В Л Е Н И Е", &line, "Пришёл Коваль"]);
            let (h, asked) = hidden(&p, vec![(Kind::Person, "Коваль")]);
            assert_eq!(asked, Vec::<String>::new());
            let sent = Package::read(&h.file).unwrap();
            let now = boxes(&sent);
            assert_eq!(now[0], "З А Я В Л Е Н И Е", "a heading stays as it is");
            assert_eq!(now[1].chars().count(), line.chars().count(), "{now:?}");
            assert!(!now[1].contains(name), "{now:?}");
            assert_eq!(boxes(&Package::read(&back(&p, &h, &sent, h.lang).file).unwrap()), boxes(&p));
            // The translator closed the letters up.
            let mock = h.replacements[0].mock.clone();
            let closed = now[1].replace(&mock, &solid(&mock));
            let sent = document(&[&now[0], &closed, &now[2]]);
            let r = back(&p, &h, &sent, h.lang);
            assert!(boxes(&Package::read(&r.file).unwrap())[1].contains("КОВАЛЬ"), "{r:?}");
        }
    }

    #[test]
    fn a_place_that_ends_with_a_wide_blank_ends_between_letters() {
        let line = "1 2   М А Р Т А   2 0 2 4".replace(' ', "\u{a0}");
        let p = Package::plain(&["Прізвище:", &line]);
        let ps = p.paragraphs().unwrap();
        let view = View::new(&ps);
        let text = &view.ps[1].text;
        assert_eq!(text, "12 МАРТА 2024");
        let letters = |t: &str| t.chars().filter(|c| !is_blank(*c)).collect::<String>();
        let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
        for (n, a) in ends.iter().enumerate() {
            for b in &ends[n + 1..] {
                let own = ps[1].text.get(view.back(1, &(*a..*b))).map(letters);
                assert_eq!(own, Some(letters(&text[*a..*b])), "{a} {b}");
            }
        }
    }

    #[test]
    fn numbers_and_dates_in_boxes() {
        let p = document(&[
            "Номер паспорта|4|0|7|1|8|2|6|3|5",
            "Дата рождения|0|3|1|2|1|9|8|4",
            "Идентификационный номер|3|1|2|0|4|8|5|K|0|1|4|P|B|7",
        ]);
        let (h, _) = hidden(&p, vec![]);
        let now = joined(&boxes(&Package::read(&h.file).unwrap()));
        for secret in ["407182635", "03121984", "3120485K014PB7"] {
            assert!(!now.contains(secret), "{now}");
        }
        let r = back(&p, &h, &Package::read(&h.file).unwrap(), h.lang);
        assert_eq!(boxes(&Package::read(&r.file).unwrap()), boxes(&p));
    }

    #[test]
    fn what_is_not_certain_is_asked_and_never_silent() {
        for line in ["Ш|Е|М|Я|К|А", "Ш Е М Я К А", "7|0|4|4|1|9", "Код: 7 0 4 4 1 9 8", "В|О|Р|О|Н| |Я|Н"]
        {
            let (h, asked) = hidden(&document(&["Лист", line]), vec![]);
            assert!(!asked.is_empty() || !h.replacements.is_empty(), "{line}");
        }
        let quiet = [
            "Д О Г О В О Р",
            "I N V O I C E",
            "С П Р А В К А",
            "А К Т",
            "Д|О|Г|О|В|О|Р",
            "1|2|3|4|5|6",
            "А|Б|В|Г|Д",
            "X|X|X|X",
            "5 4 5 4",
            "A 4 и B 5",
            "ученики 5 а и 7 б",
            "5| |4| |5| |3",
            "5-4-3-4",
        ];
        for line in quiet {
            let p = document(&["Лист", line]);
            let (h, asked) = hidden(&p, vec![]);
            assert!(asked.is_empty() && h.replacements.is_empty(), "{line}: {asked:?}");
            assert_eq!(boxes(&Package::read(&h.file).unwrap()), boxes(&p));
        }
        // A table of marks: three rows of digits of one width.
        let marks = "<w:tr>".to_string();
        let mut p = document(&["Иван|7|8|6|9", "Пётр|9|7|7|8", "Олег|8|8|9|6"]);
        let src = p
            .part_str("word/document.xml")
            .unwrap()
            .replace("</w:tr></w:tbl><w:tbl><w:tr>", &format!("</w:tr>{marks}"));
        p.set("word/document.xml", src.into_bytes());
        assert!(p.paragraphs().unwrap().iter().all(|p| !p.comb));
    }

    #[test]
    fn a_hidden_name_left_in_letters_is_a_leak() {
        let p = document(&["Пришёл Коваль", "К|О|В|А|Л|Ь", "и ещё К О В А Л Ь здесь"]);
        let ps = p.paragraphs().unwrap();
        let mut findings = vec![vec![]; ps.len()];
        findings[0].push(Finding::new("Пришёл ".len()..ps[0].text.len(), Kind::Person));
        let left = hide::exposed(&ps, &findings, &BTreeSet::new());
        let left: Vec<&str> = left.iter().map(|(i, r)| &ps[*i].text[r.clone()]).collect();
        assert_eq!(left, ["КОВАЛЬ", "К О В А Л Ь"]);
        assert!(!hide::hide(&p, &ps, &findings, 1).unwrap().leaks.is_empty());
    }
}
