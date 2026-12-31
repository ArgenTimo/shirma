//! Which paragraphs of the translation belong to which paragraphs of the original.
//!
//! Translators merge and split paragraphs, drop empty ones, add titles and rebuild tables. Nothing here depends on the
//! language: numbers, mocks, length and place say enough.

use crate::docx::Cell;
use crate::lang::skeleton;
use crate::mock::name_words;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// A paragraph with text.
pub(crate) struct Unit<'a> {
    pub text: &'a str,
    pub part: &'a str,
    pub cell: Option<Cell>,
    /// The text box of the original in which it stands.
    pub home: Option<usize>,
    /// For the translation: units of the original whose marks stand in this paragraph.
    pub marks: Vec<usize>,
}

/// Paragraphs that say the same: one of the two ranges holds exactly one paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub ours: Range<usize>,
    pub theirs: Range<usize>,
}

/// Up to this many paragraphs may be merged into one.
const SPAN: usize = 6;
/// Longer documents are compared only near the diagonal.
const WHOLE: usize = 400;
const NEVER: f32 = -1.0e6;

struct Features {
    /// Numbers of the shared marks, sorted.
    marks: Vec<u32>,
    digits: bool,
    length: f32,
    capitals: bool,
    end: Option<char>,
}

/// One side of the comparison: features of every paragraph and of every row of 2, 3… paragraphs.
struct Side<'a> {
    units: &'a [Unit<'a>],
    spans: Vec<Vec<Features>>,
}

impl<'a> Side<'a> {
    fn new(units: &'a [Unit<'a>], known: &mut HashMap<String, u32>) -> Self {
        let one: Vec<Features> = units.iter().map(|u| features(u.text, known)).collect();
        let mut spans = vec![one];
        for size in 2..=SPAN {
            let join = |i: usize| {
                let list = &spans[0][i..i + size];
                let mut marks: Vec<u32> = list.iter().flat_map(|f| f.marks.iter().copied()).collect();
                marks.sort_unstable();
                marks.dedup();
                Features {
                    marks,
                    digits: list.iter().any(|f| f.digits),
                    length: list.iter().map(|f| f.length).sum(),
                    capitals: false,
                    end: list[size - 1].end,
                }
            };
            let next = (0..(units.len() + 1).saturating_sub(size)).map(join).collect();
            spans.push(next);
        }
        Self { units, spans }
    }

    /// Paragraphs of one part; those of different cells are joined unwillingly.
    fn joint(&self, r: Range<usize>) -> f32 {
        let list = &self.units[r];
        if list.windows(2).any(|w| w[0].part != w[1].part) {
            return NEVER;
        }
        let seams = list.windows(2).filter(|w| w[0].cell != w[1].cell || w[0].home != w[1].home).count();
        -0.2 * (list.len() - 1) as f32 - 0.5 * seams as f32
    }
}

fn features(text: &str, known: &mut HashMap<String, u32>) -> Features {
    let numbers = text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(str::to_string);
    let mut all: Vec<String> = numbers.collect();
    let digits = !all.is_empty();
    let names = name_words(text).into_iter().filter(|w| w.chars().next().is_some_and(char::is_uppercase));
    all.extend(names.map(skeleton).filter(|s| s.len() > 2));
    let whole = text.trim();
    if whole.len() < 80 {
        all.push(format!("={}", whole.to_lowercase()));
    }
    let next = |known: &mut HashMap<String, u32>, w: String| {
        let n = known.len() as u32;
        *known.entry(w).or_insert(n)
    };
    let mut marks: Vec<u32> = all.into_iter().map(|w| next(known, w)).collect();
    marks.sort_unstable();
    marks.dedup();
    let letters = || text.chars().filter(|c| c.is_alphabetic());
    Features {
        marks,
        digits,
        length: whole.chars().count().max(1) as f32,
        capitals: letters().count() > 2 && letters().all(|c| !c.is_lowercase()),
        end: whole.chars().next_back().filter(|c| !c.is_alphanumeric()),
    }
}

struct Aligner<'a> {
    ours: Side<'a>,
    theirs: Side<'a>,
    /// How much every shared mark says: a rare one more.
    weight: Vec<f32>,
    /// How much longer the translation is.
    growth: f32,
    /// Text pasted from a chat has no tables at all.
    flat: bool,
    /// For every paragraph of the translation, the paragraphs of text boxes whose marks it holds, and whether a
    /// paragraph of the original has its mark somewhere. Empty when no mark came back.
    marked: Vec<Vec<usize>>,
    claimed: Vec<bool>,
}

/// What a mark says for or against a pair. A number shared by both says more: a service may put texts back in
/// another order.
const MARK: f32 = 2.5;

/// `word/header2.xml` → `header`.
fn kind(part: &str) -> &str {
    part.trim_start_matches("word/").trim_end_matches(".xml").trim_end_matches(|c: char| c.is_ascii_digit())
}

impl Aligner<'_> {
    /// What the marks of the text boxes say about a pair; nothing for ordinary paragraphs.
    fn hint(&self, ours: Range<usize>, theirs: Range<usize>) -> f32 {
        if self.marked.is_empty() {
            return 0.0;
        }
        let mut named = self.marked[theirs.clone()].iter().flatten();
        let own = named.clone().any(|o| ours.contains(o));
        let strange = named.any(|o| !ours.contains(o));
        let elsewhere =
            ours.clone().any(|o| self.claimed[o] && !self.marked[theirs.clone()].iter().flatten().any(|m| *m == o));
        MARK * (f32::from(u8::from(own)) - f32::from(u8::from(strange)) - f32::from(u8::from(elsewhere)))
    }

    fn score(&self, i: usize, p: usize, j: usize, q: usize) -> f32 {
        let (x, y) = (&self.ours.spans[p - 1][i], &self.theirs.spans[q - 1][j]);
        let (a, b) = (&self.ours.units[i], &self.theirs.units[j]);
        if kind(a.part) != kind(b.part) {
            return NEVER;
        }
        let mut shared = 0.0;
        let mut number = false;
        let (mut m, mut n) = (0, 0);
        while m < x.marks.len() && n < y.marks.len() {
            match x.marks[m].cmp(&y.marks[n]) {
                std::cmp::Ordering::Less => m += 1,
                std::cmp::Ordering::Greater => n += 1,
                std::cmp::Ordering::Equal => {
                    shared += self.weight[x.marks[m] as usize];
                    number = true;
                    (m, n) = (m + 1, n + 1);
                }
            }
        }
        let length = x.length * self.growth;
        let mut out = shared + length.min(y.length) / length.max(y.length) - 0.5;
        out += self.hint(i..i + p, j..j + q);
        if x.digits && y.digits && !number {
            out -= 1.0;
        } else if x.digits != y.digits {
            out -= 0.3;
        }
        if x.capitals != y.capitals {
            out -= 0.1;
        }
        if x.end == y.end && x.end.is_some() {
            out += 0.15;
        }
        if !self.flat {
            out += match (a.cell, b.cell) {
                (Some(c), Some(d)) if (c.row, c.column) == (d.row, d.column) => 0.6,
                (Some(c), Some(d)) if c.column == d.column => 0.1,
                (Some(_), Some(_)) => -0.2,
                (None, None) => 0.0,
                _ => -0.7,
            };
        }
        // Every member of a merge that has numbers must share something, otherwise it was not merged but lost.
        let strangers = |list: &[Features], with: &Features| {
            let alone = |f: &&Features| f.digits && !f.marks.iter().any(|m| with.marks.binary_search(m).is_ok());
            list.iter().filter(alone).count() as f32
        };
        if p > 1 {
            out += self.ours.joint(i..i + p) - strangers(&self.ours.spans[0][i..i + p], y);
        }
        if q > 1 {
            out += self.theirs.joint(j..j + q) - strangers(&self.theirs.spans[0][j..j + q], x);
        }
        out
    }

    /// The best chain of links between two stretches. `bias` makes doubtful pairs more welcome.
    fn chain(&self, ours: Range<usize>, theirs: Range<usize>, bias: f32) -> (f32, Vec<Link>) {
        // A table row written as a list gives the longest splits.
        const STEPS: [(usize, usize); 11] =
            [(1, 1), (1, 0), (0, 1), (1, 2), (2, 1), (1, 3), (3, 1), (1, 4), (4, 1), (1, 5), (1, SPAN)];
        let (n, m) = (ours.len(), theirs.len());
        let reach = if n.max(m) <= WHOLE { m } else { n.abs_diff(m) + 200 };
        let band = |i: usize| {
            let centre = (i * m).checked_div(n).unwrap_or(m);
            centre.saturating_sub(reach)..(centre + reach).min(m) + 1
        };
        let mut best: Vec<Vec<f32>> = (0..=n).map(|i| vec![0.0; band(i).len()]).collect();
        let mut choice: Vec<Vec<u8>> = (0..=n).map(|i| vec![u8::MAX; band(i).len()]).collect();
        for i in (0..=n).rev() {
            let row = band(i);
            for j in row.clone().rev() {
                if i == n && j == m {
                    continue;
                }
                let mut top = (NEVER, u8::MAX);
                for (s, (p, q)) in STEPS.iter().enumerate() {
                    if i + p > n || j + q > m || !band(i + p).contains(&(j + q)) {
                        continue;
                    }
                    let step = if *p == 0 || *q == 0 {
                        0.0
                    } else {
                        let score = self.score(ours.start + i, *p, theirs.start + j, *q) + bias;
                        if score <= 0.0 {
                            continue;
                        }
                        score
                    };
                    let value = step + best[i + p][j + q - band(i + p).start];
                    if value > top.0 {
                        top = (value, s as u8);
                    }
                }
                (best[i][j - row.start], choice[i][j - row.start]) = top;
            }
        }
        let (mut i, mut j) = (0, 0);
        let mut out = Vec::new();
        while let Some((p, q)) = STEPS.get(usize::from(choice[i][j - band(i).start])) {
            if *p > 0 && *q > 0 {
                let (a, b) = (ours.start + i, theirs.start + j);
                out.push(Link { ours: a..a + p, theirs: b..b + q });
            }
            (i, j) = (i + p, j + q);
        }
        (best[0][0], out)
    }
}

/// Links in the order of the original. Paragraphs without a pair are in none of them.
pub(crate) fn align(ours: &[Unit], theirs: &[Unit]) -> Vec<Link> {
    let (n, m) = (ours.len(), theirs.len());
    if n == 0 || m == 0 {
        return vec![];
    }
    let mut known = HashMap::new();
    let (a, b) = (Side::new(ours, &mut known), Side::new(theirs, &mut known));
    let mut count = vec![0usize; known.len()];
    for f in a.spans[0].iter().chain(&b.spans[0]) {
        f.marks.iter().for_each(|m| count[*m as usize] += 1);
    }
    let size = |s: &Side| s.spans[0].iter().map(|f| f.length).sum::<f32>();
    let mut aligner = Aligner {
        weight: count.iter().map(|c| if *c <= 4 { 2.0 } else { 1.2 }).collect(),
        growth: (size(&b) / size(&a)).clamp(0.8, 1.25),
        flat: !theirs.iter().any(|u| u.cell.is_some()),
        marked: vec![],
        claimed: vec![],
        ours: a,
        theirs: b,
    };
    let captions = captions(&aligner);
    trust(&mut aligner, &captions);
    // The same number of paragraphs in the same places is the strongest sign. One paragraph merged and another split
    // give the same number too, but then the chain is clearly better.
    let place = |u: &Unit| u.cell.map(|c| (c.table, c.row, c.column));
    let alike = |same: &dyn Fn(&Unit, &Unit) -> bool| n == m && ours.iter().zip(theirs).all(|(x, y)| same(x, y));
    let shape = alike(&|x, y| kind(x.part) == kind(y.part) && (aligner.flat || x.cell.is_some() == y.cell.is_some()));
    let scores: Vec<f32> = if shape { (0..n).map(|i| aligner.score(i, 1, i, 1)).collect() } else { vec![] };
    let straight = || (0..n).map(|i| Link { ours: i..i + 1, theirs: i..i + 1 }).collect();
    // Captions of a drawing have no order of their own: one that names the number of another has changed places.
    let astray = |i: usize| {
        ours[i].home.is_some()
            && scores[i] <= 0.0
            && aligner.theirs.spans[0][i].marks.iter().any(|m| captions.contains(m))
            || aligner.hint(i..i + 1, i..i + 1) < 0.0
    };
    let shape = shape && !(0..n).any(astray);
    if shape && scores.iter().all(|s| *s > 0.0) {
        return straight();
    }
    let (best, mut links) = aligner.chain(0..n, 0..m, 0.0);
    if shape {
        let tables = ours.iter().any(|u| u.cell.is_some()) && alike(&|x, y| place(x) == place(y));
        if scores.iter().map(|s| s.max(0.0)).sum::<f32>() + if tables { 6.0 } else { 2.5 } > best {
            return straight();
        }
    }
    // Between two sure pairs even an unlikely one is right: «Да» and «Yes, it is».
    let mut sure = std::mem::take(&mut links);
    sure.push(Link { ours: n..n, theirs: m..m });
    let (mut i, mut j) = (0, 0);
    for link in sure {
        if i < link.ours.start && j < link.theirs.start {
            links.extend(aligner.chain(i..link.ours.start, j..link.theirs.start, 0.35).1);
        }
        (i, j) = (link.ours.end, link.theirs.end);
        if i > link.ours.start {
            links.push(link);
        }
    }
    absorb(&aligner, &mut links);
    swell(&aligner, &mut links);
    moved(&aligner, &mut links);
    links
}

/// Rare numbers and names in the text boxes of the original.
fn captions(aligner: &Aligner) -> HashSet<u32> {
    let ours = &aligner.ours;
    let boxed = ours.spans[0].iter().zip(ours.units).filter(|(_, u)| u.home.is_some());
    boxed.flat_map(|(f, _)| f.marks.iter().copied()).filter(|m| aligner.weight[*m as usize] >= 2.0).collect()
}

/// Takes the marks that came back. A mark whose text clearly belongs to another caption says nothing: the service
/// wrote the texts back in another order.
fn trust(aligner: &mut Aligner, captions: &HashSet<u32>) {
    let (ours, theirs) = (&aligner.ours, &aligner.theirs);
    if theirs.units.iter().all(|u| u.marks.is_empty()) {
        return;
    }
    let real = |j: usize| -> Vec<usize> {
        let text = &theirs.spans[0][j].marks;
        let shares = |i: usize| ours.spans[0][i].marks.iter().any(|m| text.contains(m));
        let known = theirs.units[j].marks.iter().copied().filter(|i| *i < ours.units.len());
        let list: Vec<usize> = known.collect();
        let another = || text.iter().any(|m| captions.contains(m));
        if list.iter().any(|i| shares(*i)) || !another() { list } else { vec![] }
    };
    let marked: Vec<Vec<usize>> = (0..theirs.units.len()).map(real).collect();
    let mut claimed = vec![false; ours.units.len()];
    marked.iter().flatten().for_each(|i| claimed[*i] = true);
    (aligner.marked, aligner.claimed) = (marked, claimed);
}

/// A short paragraph joined to a long neighbour hardly changes its length, so the chain leaves it alone. Its numbers
/// or the room for it in the neighbour's pair show where it went.
fn absorb(aligner: &Aligner, links: &mut [Link]) {
    // Length alone is not enough to join an extra paragraph of the translation: it may be an added heading.
    // Whether `more` of one side belongs to a pair whose other side is `whole` and whose own side is `part`.
    let belongs = |whole: &Features, part: &Features, more: &Features, growth: f32, merged: bool| {
        let new = |m: &&u32| !part.marks.contains(m);
        let fresh: Vec<&u32> = more.marks.iter().filter(new).collect();
        let shared = fresh.iter().filter(|m| whole.marks.contains(m)).count();
        let room = whole.length - part.length * growth;
        let size = more.length * growth;
        let fits = room > size * 0.4;
        more.digits && shared > 0 && shared * 2 >= fresh.len().saturating_sub(1) && fits
            || merged && size > 15.0 && size > whole.length * 0.35 && room > size * 0.6 && room < size * 1.6
    };
    let growth = aligner.growth;
    let (a, b) = (&aligner.ours, &aligner.theirs);
    let (mut left, mut right) = (vec![false; a.units.len()], vec![false; b.units.len()]);
    for l in links.iter() {
        left[l.ours.clone()].fill(true);
        right[l.theirs.clone()].fill(true);
    }
    for link in links {
        for before in [true, false] {
            // The free neighbour of a range on its own side, in the same part and cell.
            let free = |side: &Side, own: &Range<usize>, taken: &[bool]| {
                let i = if before { own.start.checked_sub(1)? } else { own.end };
                let (unit, next) = (side.units.get(i)?, &side.units[own.start]);
                (!taken[i] && unit.part == next.part && unit.cell == next.cell).then_some(i)
            };
            let Link { ours, theirs } = link.clone();
            let (Some(x), Some(y)) = (a.spans.get(ours.len() - 1), b.spans.get(theirs.len() - 1)) else { continue };
            let (x, y) = (&x[ours.start], &y[theirs.start]);
            let ours_free = free(a, &ours, &left).filter(|_| theirs.len() == 1);
            let theirs_free = free(b, &theirs, &right).filter(|_| ours.len() == 1);
            if let Some(i) = ours_free.filter(|i| belongs(y, x, &a.spans[0][*i], growth, true)) {
                link.ours = ours.start.min(i)..ours.end.max(i + 1);
                left[i] = true;
            } else if let Some(j) = theirs_free.filter(|j| belongs(x, y, &b.spans[0][*j], 1.0 / growth, false)) {
                link.theirs = theirs.start.min(j)..theirs.end.max(j + 1);
                right[j] = true;
            }
        }
    }
}

/// A whole cell or page written as one paragraph holds more paragraphs than the chain can join. While the text of the
/// translation is much longer than its pair, the free neighbours of the pair belong to it.
fn swell(aligner: &Aligner, links: &mut [Link]) {
    let units = aligner.ours.units;
    let length = |i: usize| aligner.ours.spans[0][i].length * aligner.growth;
    let mut taken = vec![false; units.len()];
    links.iter().for_each(|l| taken[l.ours.clone()].fill(true));
    for link in links.iter_mut().filter(|l| l.theirs.len() == 1) {
        let whole = aligner.theirs.spans[0][link.theirs.start].length;
        let mut room = whole - link.ours.clone().map(length).sum::<f32>();
        // Captions of a drawing written in one line are short.
        let least = if units[link.ours.start].home.is_some() { 3.0 } else { 20.0 };
        if room < whole * 0.3 || room < least {
            continue;
        }
        let first = &units[link.ours.start];
        let fits = |i: usize, room: f32, taken: &[bool]| {
            let u = &units[i];
            !taken[i] && u.part == first.part && (aligner.flat || u.cell == first.cell) && length(i) * 0.7 <= room
        };
        loop {
            let after = Some(link.ours.end).filter(|i| *i < units.len() && fits(*i, room, &taken));
            let before = link.ours.start.checked_sub(1).filter(|i| fits(*i, room, &taken));
            let Some(i) = after.or(before) else { break };
            link.ours = link.ours.start.min(i)..link.ours.end.max(i + 1);
            taken[i] = true;
            room -= length(i);
        }
    }
}

/// Paragraphs that stand elsewhere in the translation: headers of a rebuilt file, a table put after the text.
fn moved(aligner: &Aligner, links: &mut Vec<Link>) {
    let free = |count: usize, taken: &dyn Fn(&Link) -> Range<usize>| -> Vec<usize> {
        let mut used = vec![false; count];
        links.iter().for_each(|l| used[taken(l)].fill(true));
        (0..count).filter(|i| !used[*i]).collect()
    };
    let ours = free(aligner.ours.units.len(), &|l| l.ours.clone());
    let theirs = free(aligner.theirs.units.len(), &|l| l.theirs.clone());
    if ours.len() * theirs.len() > 1_000_000 {
        return;
    }
    let mut pairs = Vec::new();
    for i in &ours {
        for j in &theirs {
            let (x, y) = (&aligner.ours.spans[0][*i], &aligner.theirs.spans[0][*j]);
            let shared: f32 = x.marks.iter().filter(|m| y.marks.contains(m)).map(|m| aligner.weight[*m as usize]).sum();
            let ratio = x.length.min(y.length) / x.length.max(y.length);
            let hint = aligner.hint(*i..*i + 1, *j..*j + 1);
            if hint > 0.0 {
                pairs.push((shared + ratio + hint, *i, *j));
                continue;
            }
            // One common number is a coincidence.
            if shared >= 1.2 && ratio > 0.5 && shared + ratio > 2.4 {
                pairs.push((shared + ratio, *i, *j));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut left, mut right) = (vec![], vec![]);
    for (_, i, j) in pairs {
        if !left.contains(&i) && !right.contains(&j) {
            left.push(i);
            right.push(j);
            links.push(Link { ours: i..i + 1, theirs: j..j + 1 });
        }
    }
    links.sort_by_key(|l| l.ours.start);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(ours: &[&str], theirs: &[&str]) -> Vec<(Range<usize>, Range<usize>)> {
        fn units<'a>(list: &[&'a str]) -> Vec<Unit<'a>> {
            list.iter()
                .map(|text| Unit { text, part: "word/document.xml", cell: None, home: None, marks: vec![] })
                .collect()
        }
        align(&units(ours), &units(theirs)).into_iter().map(|l| (l.ours, l.theirs)).collect()
    }

    const TEXT: [&str; 5] = [
        "Договор аренды",
        "Стороны заключили настоящий договор о нижеследующем и обязуются его соблюдать.",
        "Арендная плата составляет 450 рублей в месяц и вносится до 5 числа каждого месяца.",
        "Да",
        "Договор вступает в силу со дня подписания и действует один год.",
    ];

    #[test]
    fn a_title_and_a_note_added_by_the_translator_have_no_pair() {
        let got = links(
            &TEXT,
            &[
                "Translation from Russian into English language made by the assistant",
                "Lease agreement",
                "The parties have concluded this agreement on the following and undertake to observe it.",
                "The rent is 450 roubles per month and is paid before the 5th day of every month.",
                "Yes",
                "The agreement comes into force on the day of signing and is valid for one year.",
            ],
        );
        let expected: Vec<_> = (0..5).map(|i| (i..i + 1, i + 1..i + 2)).collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn a_cell_written_as_one_paragraph_takes_all_its_paragraphs() {
        let ours: Vec<String> = (0..12).map(|i| format!("Строка текста без чисел {}", "аб".repeat(i))).collect();
        let theirs = [ours.join(" "), "Приказ 4417 от 12.03.2024".to_string()];
        let mut ours: Vec<&str> = ours.iter().map(String::as_str).collect();
        ours.push("Приказ 4417 от 12.03.2024");
        assert_eq!(links(&ours, &theirs.each_ref().map(|t| t.as_str())), [(0..12, 0..1), (12..13, 1..2)]);
    }

    #[test]
    fn a_short_title_joined_to_the_text_before_it_is_not_lost() {
        let long = "Стороны заключили настоящий договор о нижеследующем и обязуются его соблюдать, пока он действует.";
        let got = links(
            &[long, "2. Цена", "Арендная плата вносится каждый месяц не позднее пятого числа."],
            &[
                "The parties have concluded this agreement on the following and undertake to observe it while it is valid. 2. Price",
                "The rent is paid every month not later than on the fifth day.",
            ],
        );
        assert_eq!(got, [(0..2, 0..1), (2..3, 1..2)]);
    }

    #[test]
    fn split_and_merged_paragraphs_are_found() {
        let got = links(
            &TEXT,
            &[
                "Lease agreement",
                "The parties have concluded this agreement on the following",
                "and undertake to observe it.",
                "The rent is 450 roubles per month and is paid before the 5th day of every month.",
                "Yes",
                "The agreement comes into force on the day of signing and is valid for one year.",
            ],
        );
        assert_eq!(got, [(0..1, 0..1), (1..2, 1..3), (2..3, 3..4), (3..4, 4..5), (4..5, 5..6)]);
        let got = links(
            &[TEXT[1], TEXT[2], TEXT[4]],
            &[
                "The parties have concluded this agreement on the following and undertake to observe it. The rent is 450 roubles per month and is paid before the 5th day of every month.",
                "The agreement comes into force on the day of signing and is valid for one year.",
            ],
        );
        assert_eq!(got, [(0..2, 0..1), (2..3, 1..2)]);
    }
}
