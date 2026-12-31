//! A person corrects the text of a paragraph. Everything that points into it (marks, doubts, records of files already
//! sent) moves with the letters around it.

use std::ops::Range;

/// One changed place: old letters and the new text instead of them.
pub type Hunk = (Range<usize>, String);

/// The largest table of differences; longer changes count as one.
const TABLE: usize = 4_000_000;

/// Tabs and line breaks belong to the layout, not to the text: they stay where they are.
fn fixed(c: char) -> bool {
    matches!(c, '\t' | '\n')
}

/// What has to change to turn `old` into `new`, word by word, so that the words around keep their marks and their
/// formatting. `None`: a tab or a line break was added or removed.
pub fn difference(old: &str, new: &str) -> Option<Vec<Hunk>> {
    let new: String = new.chars().filter(|c| fixed(*c) || !c.is_control()).collect();
    // A line break from the clipboard means a space where the paragraph has none of its own.
    let new = if old.contains(fixed) { new } else { new.replace(fixed, " ") };
    if !old.chars().filter(|c| fixed(*c)).eq(new.chars().filter(|c| fixed(*c))) {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 0;
    for (a, b) in old.split(fixed).zip(new.split(fixed)) {
        out.extend(in_line(a, b).into_iter().map(|(r, text)| (r.start + at..r.end + at, text)));
        at += a.len() + 1;
    }
    Some(out)
}

/// Words and single signs.
fn tokens(text: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut word = false;
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        match out.last_mut() {
            Some(last) if word && c.is_alphanumeric() => last.end = end,
            _ => out.push(i..end),
        }
        word = c.is_alphanumeric();
    }
    out
}

/// The same without a rule for tabs and line breaks.
pub(crate) fn in_line(old: &str, new: &str) -> Vec<Hunk> {
    let (a, b) = (tokens(old), tokens(new));
    let same = |i: usize, j: usize| old[a[i].clone()] == new[b[j].clone()];
    let shortest = a.len().min(b.len());
    let head = (0..shortest).take_while(|&i| same(i, i)).count();
    let tail = (0..shortest - head).take_while(|&i| same(a.len() - 1 - i, b.len() - 1 - i)).count();
    let (n, m) = (a.len() - head - tail, b.len() - head - tail);
    if n + m == 0 {
        return vec![];
    }
    // Pairs of equal words between the common beginning and the common end.
    let mut pairs = Vec::new();
    if n * m <= TABLE {
        let mut best = vec![0u32; (n + 1) * (m + 1)];
        let at = |i: usize, j: usize| i * (m + 1) + j;
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                best[at(i, j)] = if same(head + i, head + j) {
                    best[at(i + 1, j + 1)] + 1
                } else {
                    best[at(i + 1, j)].max(best[at(i, j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if same(head + i, head + j) {
                pairs.push((head + i, head + j));
                (i, j) = (i + 1, j + 1);
            } else if best[at(i + 1, j)] >= best[at(i, j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    let start = |list: &[Range<usize>], i: usize, whole: usize| list.get(i).map_or(whole, |r| r.start);
    let mut out: Vec<Hunk> = Vec::new();
    let (mut i, mut j) = (head, head);
    for (x, y) in pairs.into_iter().chain([(a.len() - tail, b.len() - tail)]) {
        if i < x || j < y {
            let range = start(&a, i, old.len())..start(&a, x, old.len());
            let text = &new[start(&b, j, new.len())..start(&b, y, new.len())];
            // One word became several: the one that resembles it is the correction, the rest was added.
            let word = &old[range.clone()];
            let parts = tokens(text);
            match (parts.first(), parts.last()) {
                (Some(first), _) if x == i + 1 && y > j + 1 && alike(word, &text[first.clone()]) => {
                    out.push((range.clone(), text[..first.end].to_string()));
                    out.push((range.end..range.end, text[first.end..].to_string()));
                }
                (_, Some(last)) if x == i + 1 && y > j + 1 && alike(word, &text[last.clone()]) => {
                    out.push((range.start..range.start, text[..last.start].to_string()));
                    out.push((range, text[last.start..].to_string()));
                }
                _ => out.push((range, text.to_string())),
            }
        }
        (i, j) = (x + 1, y + 1);
    }
    out
}

/// Two spellings of one word: at least a half of the letters is the same at the ends.
fn alike(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let short = a.len().min(b.len());
    let head = (0..short).take_while(|&i| a[i] == b[i]).count();
    let tail = (0..short - head).take_while(|&i| a[a.len() - 1 - i] == b[b.len() - 1 - i]).count();
    a[0].is_alphanumeric() && b[0].is_alphanumeric() && 2 * (head + tail) >= a.len().max(b.len())
}

/// The same changes in a form that can be written into the document: an insertion takes a neighbouring letter along.
pub fn writable(old: &str, hunks: &[Hunk]) -> Vec<Hunk> {
    let lean = |(r, text): &Hunk| {
        if !r.is_empty() {
            return (r.clone(), text.clone());
        }
        let before = old[..r.start].chars().next_back().filter(|c| !fixed(*c));
        let after = old[r.end..].chars().next().filter(|c| !fixed(*c));
        match (before, after) {
            (Some(c), _) => (r.start - c.len_utf8()..r.end, format!("{c}{text}")),
            (None, Some(c)) => (r.start..r.end + c.len_utf8(), format!("{text}{c}")),
            (None, None) => (r.clone(), text.clone()),
        }
    };
    // An insertion needs a letter of its own to lean on: too close to another change, it becomes a part of it.
    let mut joined: Vec<Hunk> = Vec::new();
    for (r, text) in hunks {
        match joined.last_mut() {
            Some((last, before))
                if (last.start == last.end || r.start == r.end) && old[last.end..r.start].chars().count() < 2 =>
            {
                before.push_str(&old[last.end..r.start]);
                before.push_str(text);
                last.end = r.end;
            }
            _ => joined.push((r.clone(), text.clone())),
        }
    }
    joined.iter().map(lean).collect()
}

/// The way back.
pub fn inverse(old: &str, hunks: &[Hunk]) -> Vec<Hunk> {
    let mut shift = 0isize;
    let mut out = Vec::new();
    for (r, text) in hunks {
        let start = r.start.saturating_add_signed(shift);
        out.push((start..start + text.len(), old[r.clone()].to_string()));
        shift += text.len().cast_signed() - r.len().cast_signed();
    }
    out
}

/// Where a marked place is after the change. A place that was touched holds the whole new text: when in doubt, hide.
pub fn moved(place: &Range<usize>, hunks: &[Hunk]) -> Range<usize> {
    let (mut start, mut end) = (place.start, place.end);
    let mut shift = 0isize;
    let (mut a, mut b) = (None, None);
    for (r, text) in hunks {
        let new = r.start.saturating_add_signed(shift);
        if a.is_none() && place.start < r.end {
            a = Some(if place.start > r.start { new } else { place.start.saturating_add_signed(shift) });
        }
        if b.is_none() && place.end <= r.start {
            b = Some(place.end.saturating_add_signed(shift));
        } else if b.is_none() && place.end < r.end {
            b = Some(new + text.len());
        }
        shift += text.len().cast_signed() - r.len().cast_signed();
    }
    start = a.unwrap_or(start.saturating_add_signed(shift));
    end = b.unwrap_or(end.saturating_add_signed(shift));
    start..end.max(start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::splice;

    #[test]
    fn differences_are_words_and_can_be_undone() {
        let cases = [
            ("Продавец Звев Игорь", "Продавец Зуев Игорь", 1),
            ("один два три", "ноль один два три четыре", 2),
            ("а б", "а б", 0),
            ("", "слово", 1),
            ("слово", "", 1),
            ("a\tb\nc", "a1\tb\nc2", 2),
            ("x", "1x2", 1),
            ("a b", "xa by", 2),
            ("тел. 73-5", "тел. 73-52, Минск", 2),
            ("Звев", "г-н Зуев", 2),
            ("Звев", "совсем другое", 1),
            ("a", "1 a 2", 2),
        ];
        for (old, new, count) in cases {
            let hunks = difference(old, new).unwrap();
            assert_eq!(hunks.len(), count, "{old} {new} {hunks:?}");
            assert_eq!(splice(old, hunks.clone()), new);
            let back = inverse(old, &hunks);
            assert_eq!(splice(new, back), old);
            if !old.is_empty() {
                let wide = writable(old, &hunks);
                assert!(wide.iter().all(|(r, _)| r.start < r.end));
                assert_eq!(splice(old, wide), new, "{old} {new}");
            }
        }
        assert_eq!(difference("a\tb", "a b"), None);
        assert_eq!(difference("a b", "a\nb\u{1}").unwrap(), []);
    }

    #[test]
    fn marks_move_with_the_text() {
        let after = |old: &str, new: &str, word: &str| {
            let at = old.find(word).unwrap();
            let r = moved(&(at..at + word.len()), &difference(old, new).unwrap());
            new[r].to_string()
        };
        let old = "от Звев Игорь, г. Минск";
        for word in ["Звев Игорь", "Минск", "от", "г."] {
            assert_eq!(after(old, &format!("Прошу. {old}. Всё"), word), word);
        }
        assert_eq!(after(old, "от Зуев Игорь, г. Минск", "Звев Игорь"), "Зуев Игорь");
        assert_eq!(after(old, "от Зуев Игорь, г. Минск", "Минск"), "Минск");
        // Only a part of the corrected word was marked: the whole new word is.
        assert_eq!(after(old, "от Зуев Игорь, г. Минск", "вев"), "Зуев");
        assert_eq!(after(old, "от Звев Олег Игорь, г. Минск", "Звев Игорь"), "Звев Олег Игорь");
        assert_eq!(after(old, "от , г. Минск", "Звев Игорь"), "");
        assert_eq!(after("Звев", "новое Звев слово", "Звев"), "Звев");
        assert_eq!(after("тел. 73-5", "тел. 73-52, Минск", "73-5"), "73-52");
        assert_eq!(after("Звев", "г-н Зуев", "Звев"), "Зуев");
    }

    #[test]
    fn a_very_long_paragraph_is_one_change() {
        let long = |w: &str| (0..5000).map(|i| format!("{w}{i} ")).collect::<String>();
        let (old, new) = (long("а"), long("б"));
        let hunks = difference(&old, &new).unwrap();
        assert_eq!((hunks.len(), splice(&old, hunks)), (1, new));
    }
}
