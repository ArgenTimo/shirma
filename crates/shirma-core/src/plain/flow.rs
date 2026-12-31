//! The last step of the text form: what a form keeps apart becomes running text. Lines to write on, captions and tabs
//! go, a value stands behind its label, and a sentence that was broken only by the end of a row is one again.

use super::{FOREIGN, LABEL, NAME, POST, SIGNED, across, in_latin, level, text_of, together, whole_words};
use crate::blocks::{Align, Block, Leader, Para, Run, Style};
use regex::Regex;
use std::sync::LazyLock;

static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^()]*\)").expect("a fixed pattern"));
static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\[\]]*\]").expect("a fixed pattern"));
/// «дата рождения: …»: the next field, not the rest of a sentence.
static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{L}[\p{L} ]{2,30}:").expect("a fixed pattern"));
/// «27 июня 2014 г.» does not end a sentence when small letters follow.
static SHORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[\s\d])(?:г|гг|ул|вул|им|імя|ім|д|буд|кв|стр|ст|п|пп|р|руб|грн|коп|обл|вобл|пр|пл|тыс|т)\.$")
        .expect("a fixed pattern")
});
static UNFILLED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"№[\s_]+(\p{Lu}\p{Ll}{2,}\s+\p{Ll}{3})|<<\s+([\w<]{20,})").expect("a fixed pattern"));
static ALONE_SIGN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\p{Ll}{2}) ([ьъ])( |$)").expect("a fixed pattern"));
static HOUSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s,])(?:д|буд|кв|корп|№)\.?$").expect("a fixed pattern"));
static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Ll}{1,2}[).]").expect("a fixed pattern"));

/// A row of the sheet without its lines.
struct Line {
    p: Para,
    /// It had a line to write on.
    field: bool,
    /// Letters that stood on the line, and beside it.
    on: usize,
    off: usize,
    signed: bool,
}

impl Line {
    fn text(&self) -> String {
        text_of(&self.p)
    }

    fn at(&self) -> [i16; 4] {
        self.p.origin.at.unwrap_or_default()
    }

    fn size(&self) -> f32 {
        self.p.runs.iter().map(|r| r.style.size).fold(8.0, f32::max)
    }

    fn is_empty(&self) -> bool {
        self.p.runs.iter().all(|r| r.text.trim().is_empty())
    }

    /// Does `next` stand right below, in the same column?
    fn above(&self, next: &Self, rows: f32) -> bool {
        let (Some(a), Some(b)) = (self.p.origin.at, next.p.origin.at) else { return false };
        let gap = f32::from(b[1] - a[3]);
        a[0] < b[2] && b[0] < a[2] && gap > -0.6 * self.size() && gap < rows * self.size()
    }

    /// Is `next` a last row that ends before the indent of this one, which reaches the edge of the text?
    fn wraps(&self, next: &Self, edge: i16) -> bool {
        let (Some(a), Some(b)) = (self.p.origin.at, next.p.origin.at) else { return false };
        let gap = f32::from(b[1] - a[3]);
        let below = gap > -0.6 * self.size() && gap < 1.2 * self.size();
        below && a[2] > edge - 30 && b[2] <= a[0] && a[0] - b[0] < 50
    }

    /// Words that wait for a value or for the rest of the sentence.
    fn is_open(&self) -> bool {
        let text = self.text();
        let text = text.trim_end();
        let ends = text.ends_with(|c: char| c.is_alphanumeric() || ",:№-–—]»".contains(c)) || SHORT.is_match(text);
        !self.signed && self.p.align != Align::Center && ends
    }

    fn add(&mut self, mut next: Self, between: &str) {
        if self.is_empty() {
            next.field |= self.field;
            *self = next;
            return;
        }
        if let Some(r) = self.p.runs.last_mut() {
            r.text.truncate(r.text.trim_end().len());
            r.text.push_str(between);
        }
        self.p.runs.append(&mut next.p.runs);
        let at = self.p.origin.at.zip(next.p.origin.at).map(|(a, b)| together(a, b));
        self.p.origin.join(next.p.origin);
        self.p.origin.at = at.or(self.p.origin.at);
        self.field |= next.field;
        self.signed |= next.signed;
        (self.on, self.off) = (self.on + next.on, self.off + next.off);
    }
}

/// `seen`: read from a picture, where slanted letters and thin rules come from a pen and a form. `labels`: the page is
/// a form of labels with a value under each. The places of what was left out are added to `gone`.
pub(super) fn run(blocks: Vec<Block>, seen: bool, labels: bool, gone: &mut Vec<[i16; 4]>) -> Vec<Block> {
    let mut out = Vec::new();
    let mut lines = Vec::new();
    for b in blocks {
        match b {
            // A list of contents.
            Block::Para(p) if p.tabs.iter().any(|t| t.leader == Leader::Dots) => {
                out.extend(joined(std::mem::take(&mut lines), labels, gone));
                out.push(Block::Para(p));
            }
            Block::Para(p) => lines.extend(after_empty(p).into_iter().flat_map(who_signs).map(|p| line(p, seen))),
            Block::Table(mut t) => {
                out.extend(joined(std::mem::take(&mut lines), labels, gone));
                for c in t.rows.iter_mut().flatten() {
                    c.blocks = run(std::mem::take(&mut c.blocks), seen, false, gone);
                }
                out.push(Block::Table(t));
            }
            Block::Picture(_) => {}
            Block::Frame(f) => {
                out.extend(joined(std::mem::take(&mut lines), labels, gone));
                out.extend(run(f.blocks, seen, false, gone));
            }
        }
    }
    out.extend(joined(lines, labels, gone));
    out
}

/// «запись в журнале № Справка действительна»: a number that was never written in ends its row. So does the first of the
/// rows for a machine in a passport.
fn after_empty(p: Para) -> Vec<Para> {
    let cut = p
        .runs
        .iter()
        .enumerate()
        .find_map(|(n, r)| Some((n, UNFILLED.captures(&r.text)?.iter().flatten().last()?.start())));
    let Some((n, at)) = cut else { return vec![p] };
    let (first, rest) = in_two(p, n, at);
    vec![first, rest]
}

fn in_two(mut p: Para, run: usize, at: usize) -> (Para, Para) {
    let mut rest = p.runs.split_off(run);
    let mut first = rest[0].clone();
    rest[0].text = first.text.split_off(at);
    let next = Para { runs: rest, ..p.clone() };
    p.runs.push(first);
    (p, next)
}

/// «Завуч [подпись] Т. К. Бурак   Секретарь [подпись] О. Л. Жданович»: each who signs has a row, and what follows too.
fn who_signs(mut p: Para) -> Vec<Para> {
    let mut out = Vec::new();
    'more: loop {
        let whole = text_of(&p);
        let mut from = 0;
        for n in 0..p.runs.len() {
            let text = p.runs[n].text.clone();
            for (at, _) in text.match_indices('\t') {
                let (before, after) = (whole[..from + at].trim_end(), whole[from + at..].trim());
                let named = NAME.find_iter(before).last().is_some_and(|m| m.end() == before.len());
                let signed = |t: &str| MARK.find_iter(t).any(|m| SIGNED.is_match(m.as_str()));
                if named && signed(before) && after.contains(char::is_alphanumeric) {
                    let (first, rest) = in_two(p, n, at);
                    out.push(first);
                    p = rest;
                    continue 'more;
                }
            }
            from += text.len();
        }
        out.push(p);
        return out;
    }
}

/// The words of a row with one space where a line or a gap was.
fn line(mut p: Para, seen: bool) -> Line {
    whole_words(&mut p.runs);
    let fields = across(&p).1;
    let has = |r: &Run| r.text.contains('\t') || r.text.contains("___");
    let field = p.runs.iter().any(|r| r.text.contains("___") || r.style.underline && has(r));
    // A row that begins with its line is a value and nothing else, also when only the line is underlined.
    let value = field && p.runs.first().is_some_and(|r| r.style.underline && r.text.starts_with('\t'));
    let (mut on, mut off, mut byte, mut signed) = (0, 0, 0, false);
    let mut gap = false;
    let mut runs: Vec<Run> = Vec::new();
    for r in std::mem::take(&mut p.runs) {
        let written = r.style.underline && (field || seen);
        let mark = SIGNED.is_match(r.text.trim());
        signed |= mark;
        gap |= mark;
        let style = Style {
            underline: r.style.underline && !written,
            italic: r.style.italic && !seen && !written,
            bold: r.style.bold && !(seen && written),
            ..r.style.clone()
        };
        let mut text = String::new();
        for c in r.text.chars() {
            let line = c == '_' && fields.iter().any(|f| f.bytes.contains(&byte) && f.bytes.len() > 2);
            byte += c.len_utf8();
            if c.is_whitespace() || line {
                gap = true;
                continue;
            }
            if std::mem::take(&mut gap) && !",.;:)»".contains(c) {
                let open = |t: &str| t.is_empty() || t.ends_with(['«', '(']);
                // The space belongs to the words before it: a new style begins with a letter.
                if !text.is_empty() {
                    if !open(&text) {
                        text.push(' ');
                    }
                } else if let Some(last) = runs.last_mut()
                    && !open(&last.text)
                {
                    last.text.push(' ');
                }
            }
            if c.is_alphanumeric() && !mark {
                *(if written || value { &mut on } else { &mut off }) += 1;
            }
            text.push(c);
        }
        gap |= mark;
        if text.is_empty() {
            continue;
        }
        match runs.last_mut().filter(|l| l.style == style) {
            Some(l) => l.text.push_str(&text),
            None => runs.push(Run { text, style }),
        }
    }
    // «поставит ь»: no word is a soft sign.
    for r in &mut runs {
        if ALONE_SIGN.is_match(&r.text) {
            r.text = ALONE_SIGN.replace_all(&r.text, "$1$2$3").into_owned();
        }
    }
    if seen {
        one_weight(&mut runs);
    }
    p.runs = runs;
    p.tabs.clear();
    (p.left, p.right, p.first) = (0.0, 0.0, 0.0);
    (p.rule_above, p.rule_below) = (None, None);
    if p.align != Align::Center {
        p.align = Align::Left;
    }
    Line { p, field, on, off, signed }
}

/// In a picture the weight of a few letters is guessed wrongly: nearly all bold is bold, hardly any is not.
/// «Секретарь — [подпись] - О. Л. Жданович»: the ends of the line under a signature look like dashes.
fn no_dash(runs: &mut [Run]) {
    let dash = |c: char| c.is_whitespace() || "—–-_".contains(c);
    for i in 0..runs.len() {
        let text = runs[i].text.clone();
        let Some(mark) = MARK.find_iter(&text).find(|m| SIGNED.is_match(m.as_str())) else { continue };
        let (before, after) =
            (text[..mark.start()].trim_end_matches(dash), text[mark.end()..].trim_start_matches(dash));
        let space = |s: &str| if s.is_empty() { "" } else { " " };
        runs[i].text = format!("{before}{}{}{}{after}", space(before), mark.as_str(), space(after));
        if before.is_empty() && i > 0 {
            let long = runs[i - 1].text.trim_end_matches(dash).len();
            runs[i - 1].text.truncate(long);
            runs[i - 1].text.push(' ');
        }
        if after.is_empty()
            && let Some(next) = runs.get_mut(i + 1)
        {
            next.text = format!(" {}", next.text.trim_start_matches(dash));
        }
    }
}

fn one_weight(runs: &mut [Run]) {
    let count = |r: &Run| r.text.chars().filter(|c| c.is_alphanumeric()).count();
    let all: usize = runs.iter().map(count).sum();
    let bold: usize = runs.iter().filter(|r| r.style.bold).map(count).sum();
    if bold * 4 > all * 3 || bold * 4 < all {
        runs.iter_mut().for_each(|r| r.style.bold = bold * 4 > all * 3);
    }
}

fn joined(lines: Vec<Line>, labels: bool, gone: &mut Vec<[i16; 4]>) -> Vec<Block> {
    let mut out: Vec<Line> = Vec::new();
    let edge = lines.iter().map(|l| l.at()[2]).max().unwrap_or(0);
    for l in one_row(signing(lines, gone)) {
        if is_caption(&l, out.last()) {
            gone.push(l.at());
            continue;
        }
        let Some(last) = out.last_mut() else {
            out.push(l);
            continue;
        };
        let (text, before) = (l.text(), last.text());
        let label = labels && is_label(&before) && !is_label(&text) && !before.contains(':');
        // «Место регистрации: г. Сосновец» is whole; only a comma or a full row lets it go on.
        let whole = FIELD.is_match(&before) && !before.ends_with(',') && last.at()[2] < edge - 30;
        // «кв. | 6.» and «часов | / баллов» are torn; the rows for a machine in a passport are not.
        let small = (text.starts_with(char::is_lowercase)
            || text.starts_with("/ ")
            || text.starts_with(|c: char| c.is_ascii_digit()) && HOUSE.is_match(&before))
            && !text.contains("<<")
            && !FIELD.is_match(&text)
            && !ITEM.is_match(&text)
            && !(whole && last.on == 0);
        let free = l.p.align != Align::Center
            && !l.is_empty()
            && !before.contains("<<")
            && last.is_open()
            && (last.above(&l, 2.4) || last.wraps(&l, edge));
        // «ул. Лопатина, | 5.»: a comma at the end of a full row.
        let small = small || before.ends_with(',') && last.at()[2] > edge - 30 && !FIELD.is_match(&text);
        let value = l.on > 0 && l.off == 0 && !l.signed;
        if label && last.above(&l, 1.2) && !last.signed && !l.is_empty() {
            last.add(l, ": ");
            // All values of such a page look alike.
            last.p.runs.iter_mut().for_each(|r| r.style.bold = false);
        } else if free && last.p.runs.last().is_some_and(|r| broken(&r.text)) && small {
            if let Some(r) = last.p.runs.last_mut() {
                r.text.pop();
            }
            last.add(l, "");
        } else if free && (value || small && !before.ends_with(':')) {
            last.add(l, " ");
        } else {
            out.push(l);
        }
    }
    out.retain(|l| !l.is_empty());
    out.iter_mut().for_each(|l| no_dash(&mut l.p.runs));
    out.into_iter().map(|l| Block::Para(l.p)).collect()
}

fn is_label(text: &str) -> bool {
    LABEL.is_match(text) || FOREIGN.is_match(&in_latin(text))
}

/// «догово-»: a word that goes on in the next row.
fn broken(text: &str) -> bool {
    let mut back = text.chars().rev();
    back.next() == Some('-') && back.next().is_some_and(char::is_lowercase)
}

/// Under a line to sign on: the row says itself what stands there.
static SIGNING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\(\s*(подпис|підпис|подпіс|signature|firma|инициал|ініціал|ініцыял|initial|фамили|прозвішч|прізвищ|расшифров|ф\.\s?и\.\s?о|name|surname|nome|cognome)",
    )
    .expect("a fixed pattern")
});

/// Post, signature and name often stand in three columns, each with a caption below: they are brought to the post, and
/// the captions go.
fn signing(mut lines: Vec<Line>, gone: &mut Vec<[i16; 4]>) -> Vec<Line> {
    let posts: Vec<[i16; 4]> = lines.iter().filter(|l| l.signed || l.field || is_post(l)).map(Line::at).collect();
    lines.retain_mut(|l| {
        let text = l.text();
        let own: Vec<&str> = BRACKETS.find_iter(&text).map(|m| m.as_str()).collect();
        let at = l.at();
        let below = |p: &[i16; 4]| (-8..20).contains(&(at[1] - p[3]));
        if own.is_empty() || !own.iter().all(|c| SIGNING.is_match(c)) || !posts.iter().any(below) {
            return true;
        }
        let rest = MARK.replace_all(&BRACKETS.replace_all(&text, " "), " ").trim().to_string();
        if rest.split_whitespace().count() > 3 {
            return true;
        }
        gone.extend(own.iter().map(|_| at));
        let style = l.p.runs.first().map(|r| Style { bold: false, ..r.style.clone() }).unwrap_or_default();
        l.p.runs = vec![Run { text: rest, style }];
        !l.is_empty()
    });
    let mut i = 0;
    while i < lines.len() {
        // The last row of a post in several rows.
        if !is_post(&lines[i]) && !lines[i].p.origin.at.is_some_and(|_| i > 0 && is_post(&lines[i - 1])) {
            i += 1;
            continue;
        }
        let whole = |l: &Line| (l.signed, NAME.is_match(&l.text()));
        // A post in two rows is signed beside the last one.
        let own = lines[i].at();
        let own = [own[0], own[1].max(own[3] - 14), own[2], own[3]];
        let mut has = whole(&lines[i]);
        let mut found: Vec<usize> = (0..lines.len())
            .filter(|&n| {
                let l = &lines[n];
                let alone =
                    l.signed || NAME.find(&l.text()).is_some_and(|m| m.start() == 0 && m.end() == l.text().len());
                n != i && alone && !is_post(l) && l.at()[0] > own[2] - 4 && level(&own, &l.at())
            })
            .collect();
        found.sort_by_key(|&n| lines[n].at()[0]);
        found.retain(|&n| {
            let (sign, name) = whole(&lines[n]);
            // The next party of a contract signs in the same row.
            let free = !(sign && has.0 || name && has.1);
            has = (has.0 || sign && free, has.1 || name && free);
            free
        });
        let mut parts: Vec<(usize, Line)> = Vec::new();
        for &n in found.iter().collect::<std::collections::BTreeSet<_>>().into_iter().rev() {
            parts.push((n, lines.remove(n)));
            i -= usize::from(n < i);
        }
        parts.sort_by_key(|p| p.1.at()[0]);
        for (_, l) in parts {
            lines[i].add(l, " ");
        }
        i += 1;
    }
    lines
}

/// A post and nothing else.
fn is_post(l: &Line) -> bool {
    let text = l.text();
    POST.is_match(&text)
        && text.split_whitespace().count() < 7
        && !text.contains(['.', ',', ':'])
        && l.p.origin.at.is_some()
}

/// Neighbours that stood in one row: pieces of a sentence that a stamp has torn, and «post [signature] name».
fn one_row(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for l in lines {
        let Some(last) = out.last_mut() else {
            out.push(l);
            continue;
        };
        let (a, b) = (last.at(), l.at());
        let size = last.size();
        let known = last.p.origin.at.is_some() && l.p.origin.at.is_some();
        let beside = b[0] > a[2] && (a[1].midpoint(a[3]) - b[1].midpoint(b[3])).abs() < 9 && l.text().starts_with('№');
        if !known || !level(&a, &b) && !beside || last.is_empty() || l.is_empty() {
            out.push(l);
            continue;
        }
        let after = b[0] >= a[0];
        let gap = f32::from(if after { b[0] - a[2] } else { a[0] - b[2] });
        let (said, more) = (last.text(), l.text());
        let names = NAME.find_iter(&said).count() + NAME.find_iter(&more).count();
        let signing = (last.signed || l.signed || POST.is_match(&said) || POST.is_match(&more))
            && (last.signed || l.signed || names == 1)
            && !(last.signed && l.signed)
            && names < 2;
        let torn = (-0.9 * size..1.2 * size).contains(&gap);
        // «Дата выдачи 06.10.2026   № 27/3»: what a number belongs to stands before it.
        let numbered = after && more.starts_with('№') && more.contains(|c: char| c.is_ascii_digit());
        if gap < -0.9 * size || !torn && !signing && !numbered {
            out.push(l);
            continue;
        }
        if after {
            last.add(l, " ");
        } else {
            let first = std::mem::replace(last, l);
            last.add(first, " ");
        }
        last.p.align = Align::Left;
        // A piece at the end is as heavy as the longer part before it.
        one_weight(&mut last.p.runs);
    }
    out
}

/// «(где проходили занятия)»: small print in brackets right under a line to write on, and nothing else in its row. What
/// is not surely that stays an ordinary row.
fn is_caption(l: &Line, above: Option<&Line>) -> bool {
    let text = l.text();
    let alone = BRACKETS.is_match(&text) && BRACKETS.replace_all(&text, "").trim().is_empty();
    alone && above.is_some_and(|a| a.field && a.above(l, 1.2) && l.size() < 0.85 * a.size())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{Origin, Tab};

    /// «|» starts and ends what stands on a line, «~» is a wide gap.
    fn row(text: &str, at: [i16; 4]) -> Block {
        let (mut runs, mut tabs, mut x) = (Vec::new(), Vec::new(), 0.0);
        let size = if text.starts_with('(') { 7.0 } else { 11.0 };
        for (i, part) in text.split('|').enumerate() {
            let said = if i % 2 == 1 { format!("\t{part}\t") } else { part.replace('~', "\t") };
            for c in said.chars() {
                x += if c == '\t' { 40.0 } else { 5.0 };
                if c == '\t' {
                    tabs.push(Tab { at: x, ..Tab::default() });
                }
            }
            if !said.is_empty() {
                runs.push(Run { text: said, style: Style { size, underline: i % 2 == 1, ..Style::default() } });
            }
        }
        Block::Para(Para { runs, tabs, origin: Origin { at: Some(at), ..Origin::default() }, ..Para::default() })
    }

    fn at(y: i16) -> [i16; 4] {
        [60, y, 500, y + 12]
    }

    fn said(rows: Vec<Block>, labels: bool) -> (Vec<String>, usize) {
        let mut gone = Vec::new();
        let out = run(rows, true, labels, &mut gone);
        let text = |b: &Block| {
            let Block::Para(p) = b else { panic!("only text is expected") };
            assert!(p.tabs.is_empty() && p.runs.iter().all(|r| !r.style.underline && !r.style.italic));
            text_of(p)
        };
        (out.iter().map(text).collect(), gone.len())
    }

    #[test]
    fn a_form_becomes_running_text() {
        let rows = vec![
            row("Гражданин |Ветров Олег Ильич|", at(100)),
            row("родившийся 3 сентября 1989 г.", at(118)),
            row("в городе Белозёрск,", at(127)),
            row("и гражданка |Лесная Анна Игоревна|", at(136)),
            row("заключили договор о совмест-", at(154)),
            row("ной работе.", at(172)),
            row("Дата выдачи |12.04.2016|~№ |7|", at(190)),
        ];
        let whole = "Гражданин Ветров Олег Ильич родившийся 3 сентября 1989 г. в городе Белозёрск, и гражданка Лесная \
                     Анна Игоревна заключили договор о совместной работе.";
        assert_eq!(said(rows, false), (vec![whole.into(), "Дата выдачи 12.04.2016 № 7".into()], 0));
    }

    #[test]
    fn a_signature_stands_between_post_and_name_and_captions_go() {
        let Block::Para(mut p) = row("учётных журналов |О. Т. Ячмень|", at(118)) else {
            unreachable!()
        };
        let style = p.runs[0].style.clone();
        p.runs.insert(1, Run { text: "[подпись]".into(), style });
        let rows = vec![
            row("Начальник Группы", at(104)),
            Block::Para(p),
            row("(подпись)~(инициалы, фамилия)", at(131)),
            row("Исполнитель~||", at(150)),
            row("М.П. (подпись)~(инициалы, фамилия)", at(163)),
        ];
        let want = ["Начальник Группы учётных журналов [подпись] О. Т. Ячмень", "Исполнитель", "М.П."];
        assert_eq!(said(rows, false), (want.map(String::from).to_vec(), 4));
    }

    #[test]
    fn a_full_row_with_a_comma_goes_on_and_words_are_whole() {
        let rows = vec![
            row("Склад стоит в деревне Копище, ул. Лопатина,", at(118)),
            row("5. Работников 86.", at(131)),
            row("Просим и поставит ь на место.", at(160)),
        ];
        let want = ["Склад стоит в деревне Копище, ул. Лопатина, 5. Работников 86.", "Просим и поставить на место."];
        assert_eq!(said(rows, false).0, want);
    }

    #[test]
    fn each_who_signs_has_a_row() {
        let both = "Завуч\t[подпись]\tТ. К. Бурак\tСекретарь\t[подпись]\tО. Л. Жданович\tКнига выдачи, строка 7";
        let want = ["Завуч [подпись] Т. К. Бурак", "Секретарь [подпись] О. Л. Жданович", "Книга выдачи, строка 7"];
        assert_eq!(said(vec![row(both, at(118))], false).0, want);
        let one = "Суддя\t[подпись]\tО. М. Петренко";
        assert_eq!(said(vec![row(one, at(118))], false).0, ["Суддя [подпись] О. М. Петренко"]);
    }

    #[test]
    fn the_ends_of_a_line_are_no_dashes() {
        let rows = vec![row("Секретарь — [подпись] - О. Л. Жданович", at(118))];
        assert_eq!(said(rows, false).0, ["Секретарь [подпись] О. Л. Жданович"]);
    }

    #[test]
    fn numbers_stay_with_their_words() {
        let right = |y: i16| [340, y, 480, y + 12];
        let rows = vec![
            row("Дата выдачи 06.10.2026", [40, 118, 180, 130]),
            row("№ 27/3-18", right(118)),
            row("Запись в журнале № Справка действительна год.", at(140)),
            row("г. Сосновец, ул. Мира, кв.", at(158)),
            row("6.", [18, 171, 28, 183]),
            row("P<XXZLUHAVETS<<MARYNA<<<< 4082716<<0XXZ8911072F<<<<", at(190)),
        ];
        let want = [
            "Дата выдачи 06.10.2026 № 27/3-18",
            "Запись в журнале №",
            "Справка действительна год.",
            "г. Сосновец, ул. Мира, кв. 6.",
            "P<XXZLUHAVETS<<MARYNA<<<<",
            "4082716<<0XXZ8911072F<<<<",
        ];
        assert_eq!(said(rows, false).0, want);
    }

    #[test]
    fn captions_go_and_other_brackets_stay() {
        let rows = vec![
            row("|Ветров Олег Ильич|", at(118)),
            row("(кому выданы права)", at(131)),
            row("Обучение на курсах:", at(150)),
            row("|Клуб «Волна»|", at(168)),
            row("(где проходили занятия)", at(181)),
            row("Сумма |15 000|", at(200)),
            row("(пятнадцать тысяч) рублей", at(213)),
            row("(без скидки)", at(231)),
        ];
        let (texts, gone) = said(rows, false);
        assert_eq!(texts[..2], ["Ветров Олег Ильич", "Обучение на курсах: Клуб «Волна»"]);
        assert_eq!(texts[2..].concat(), "Сумма 15 000(пятнадцать тысяч) рублей(без скидки)");
        assert_eq!(gone, 2);
        // As large as the text it is a part of it.
        let Block::Para(mut p) = row("(пятнадцать тысяч рублей)", at(213)) else { unreachable!() };
        p.runs[0].style.size = 11.0;
        assert_eq!(said(vec![row("Сумма |15 000|", at(200)), Block::Para(p)], false).1, 0);
    }

    #[test]
    fn a_torn_row_is_one_and_two_columns_are_not() {
        let torn =
            vec![row("Действительна шесть месяцев со", [66, 307, 265, 318]), row("дня выдачи.", [257, 307, 320, 318])];
        assert_eq!(said(torn, false).0, ["Действительна шесть месяцев со дня выдачи."]);
        let two = vec![row("Заказчик", [60, 100, 110, 112]), row("Исполнитель", [300, 100, 370, 112])];
        assert_eq!(said(two, false).0, ["Заказчик", "Исполнитель"]);
        let post =
            vec![row("Руководитель органа", [247, 308, 427, 319]), row("|Н. В. Калинова|", [431, 308, 601, 319])];
        assert_eq!(said(post, false).0, ["Руководитель органа Н. В. Калинова"]);
    }

    #[test]
    fn a_name_in_another_column_comes_to_its_post() {
        let rows = vec![
            row("Начальник отдела", [111, 430, 235, 455]),
            row("Регистратор", [111, 490, 172, 502]),
            row("||", [287, 443, 427, 455]),
            row("(подпись)", [357, 458, 384, 465]),
            row("(подпись)", [357, 504, 384, 511]),
            row("|П. Т. Ковыль|", [495, 442, 685, 454]),
            row("(инициалы, фамилия)", [561, 458, 620, 465]),
            row("||", [495, 489, 685, 501]),
            row("(инициалы, фамилия)", [561, 504, 620, 511]),
        ];
        assert_eq!(said(rows, false), (vec!["Начальник отдела П. Т. Ковыль".into(), "Регистратор".into()], 4));
        // Two parties sign side by side.
        let rows = vec![
            row("Директор", [60, 443, 110, 455]),
            row("|А. Б. Ветров|", [130, 443, 230, 455]),
            row("Директор", [300, 443, 350, 455]),
            row("|В. Г. Лесной|", [380, 443, 480, 455]),
        ];
        assert_eq!(said(rows, false).0, ["Директор А. Б. Ветров", "Директор В. Г. Лесной"]);
    }

    #[test]
    fn a_label_and_the_value_below_it_are_one_line() {
        let rows = vec![
            row("Фамилия", at(100)),
            row("ЛУГОВЕЦ / LUHAVETS", at(112)),
            row("Имя", at(130)),
            row("МАРИНА / MARYNA", at(142)),
        ];
        assert_eq!(said(rows, true).0, ["Фамилия: ЛУГОВЕЦ / LUHAVETS", "Имя: МАРИНА / MARYNA"]);
    }
}
