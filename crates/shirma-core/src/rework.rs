//! A document that a person has changed in Word: where its old paragraphs stand now, and whether the file can be taken.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ops::Range;
use std::path::Path;
use std::time::SystemTime;

/// Texts longer than this between two unchanged places are matched word for word in their order, not in the best way.
const BEST: usize = 4_000_000;

/// Where the paragraphs of the old text are in the new one.
pub(crate) struct Places {
    /// The place of every old paragraph, in the order of the text. For one that is gone: where it would stand.
    at: Vec<usize>,
    /// The old paragraph that a new one comes from: unchanged, moved, or changed in its place.
    from: Vec<Option<usize>>,
    /// New paragraphs that took the place of old ones, and which ones: nobody can say what became what.
    mixed: Vec<(Range<usize>, Range<usize>)>,
}

impl Places {
    pub fn new(old: &[&str], new: &[&str]) -> Self {
        let mut at = vec![usize::MAX; old.len()];
        let mut from = vec![None; new.len()];
        for (o, n) in unchanged(old, new) {
            at[o] = n;
            from[n] = Some(o);
        }
        let mut mixed = Vec::new();
        let (mut o, mut n) = (0, 0);
        while o < old.len() || n < new.len() {
            if o < old.len() && at[o] == n && n < new.len() {
                (o, n) = (o + 1, n + 1);
                continue;
            }
            let last_o = (o..old.len()).find(|&i| at[i] != usize::MAX).unwrap_or(old.len());
            let last_n = at.get(last_o).copied().unwrap_or(new.len());
            for (i, place) in at[o..last_o].iter_mut().enumerate() {
                *place = (n + i).min(last_n);
            }
            if last_o - o == last_n - n {
                for i in 0..last_o - o {
                    from[n + i] = Some(o + i);
                }
            } else if last_o > o && last_n > n {
                mixed.push((o..last_o, n..last_n));
            }
            (o, n) = (last_o, last_n);
        }
        // A paragraph moved to another page keeps what is known about it.
        let mut moved: HashMap<&str, VecDeque<usize>> = HashMap::new();
        let taken: BTreeSet<usize> = from.iter().flatten().copied().collect();
        for (i, text) in old.iter().enumerate().filter(|(i, t)| !taken.contains(i) && !t.trim().is_empty()) {
            moved.entry(text).or_default().push_back(i);
        }
        for (n, text) in new.iter().enumerate() {
            if from[n].is_none() {
                from[n] = moved.get_mut(text).and_then(VecDeque::pop_front);
            }
        }
        Self { at, from, mixed }
    }

    pub fn place(&self, old: usize) -> usize {
        self.at.get(old).copied().unwrap_or(self.from.len())
    }

    /// Doubts move along with their paragraphs. Where it is not clear what a paragraph was made of, the doubt stays.
    pub fn doubts(&self, old: &[Range<usize>], texts: &[&str], new: &[&str]) -> Vec<Range<usize>> {
        let doubtful =
            |i: usize| old.iter().any(|r| r.contains(&i)) && texts.get(i).is_some_and(|t| !t.trim().is_empty());
        let mut out: Vec<Range<usize>> = Vec::new();
        for (n, text) in new.iter().enumerate().filter(|(_, t)| !t.trim().is_empty()) {
            let own = match self.from[n] {
                // An empty line that was marked with its page says nothing until something is written there.
                Some(i) => doubtful(i) || texts[i] != *text && old.iter().any(|r| r.contains(&i)),
                None => self.mixed.iter().any(|(o, m)| m.contains(&n) && o.clone().any(doubtful)),
            };
            match out.last_mut() {
                Some(r) if own && r.end == n => r.end += 1,
                _ if own => out.push(n..n + 1),
                _ => {}
            }
        }
        out
    }
}

/// Pairs of equal paragraphs in the order of both texts, as many as possible.
fn unchanged(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let mut out: Vec<(usize, usize)> = (0..head).map(|i| (i, i)).collect();
    if a.len().saturating_mul(b.len()) <= BEST {
        let wide = b.len() + 1;
        let mut long = vec![0u32; (a.len() + 1) * wide];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                long[i * wide + j] = if a[i] == b[j] {
                    long[(i + 1) * wide + j + 1] + 1
                } else {
                    long[(i + 1) * wide + j].max(long[i * wide + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                out.push((head + i, head + j));
                (i, j) = (i + 1, j + 1);
            } else if long[(i + 1) * wide + j] >= long[i * wide + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    } else {
        let mut next: HashMap<&str, VecDeque<usize>> = HashMap::new();
        for (j, text) in b.iter().enumerate() {
            next.entry(text).or_default().push_back(j);
        }
        let mut free = 0;
        for (i, text) in a.iter().enumerate().filter(|(_, t)| !t.trim().is_empty()) {
            let Some(places) = next.get_mut(text) else { continue };
            while places.front().is_some_and(|&j| j < free) {
                places.pop_front();
            }
            // One paragraph that was moved far down must not unpair everything between.
            if let Some(j) = places.front().copied().filter(|&j| j - free <= 200) {
                out.push((head + i, head + j));
                free = j + 1;
            }
        }
    }
    out.extend((0..tail).map(|k| (old.len() - tail + k, new.len() - tail + k)));
    out
}

/// Tells one saved state of a file from another without reading it.
pub(crate) type Stamp = (Option<SystemTime>, u64);

pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    let about = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
    Some((about.modified().ok(), about.len()))
}

/// Word and LibreOffice put a small file beside a document they have open. One left after a crash only means that the
/// person has to press the button themselves.
pub(crate) fn guarded(path: &Path) -> bool {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return false };
    let name = name.to_string_lossy();
    // Word replaces the first two letters of a long name.
    let short: String = name.chars().skip(2).collect();
    [format!("~${name}"), format!("~${short}"), format!(".~lock.{name}#")].iter().any(|n| folder.join(n).exists())
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn doubts(old: &[&str], marks: &[Range<usize>], new: &[&str]) -> Vec<Range<usize>> {
        Places::new(old, new).doubts(marks, old, new)
    }

    #[test]
    fn doubts_follow_their_paragraphs() {
        let old = ["one", "two", "three", "four", "five"];
        let mark = [1..2, 3..4];
        assert_eq!(doubts(&old, &mark, &old), mark);
        assert_eq!(doubts(&old, &mark, &["one", "new", "two", "three", "four", "five"]), [2..3, 4..5]);
        assert_eq!(
            doubts(&old, &mark, &["one", "three", "four", "five"]),
            [2..3],
            "a deleted one takes its doubt along"
        );
        assert_eq!(doubts(&old, &mark, &["one", "twoo", "three", "four", "five"]), mark, "changed in its place");
        assert_eq!(doubts(&old, &mark, &["one", "three", "four", "five", "two"]), [2..3, 4..5], "moved to the end");
        assert_eq!(doubts(&old, &mark, &["one", "tw", "o", "three", "four", "five"]), [1..3, 4..5], "cut in two");
        assert_eq!(doubts(&old, &mark, &["one", "", "three", "four", "five"]), [3..4], "an empty line is no doubt");
        assert!(doubts(&old, &[], &["else"]).is_empty());
        assert!(doubts(&[], &[], &["else"]).is_empty());
    }

    #[test]
    fn pages_begin_where_their_first_paragraph_is() {
        let old = ["a", "b", "c", "d"];
        let places = |new: &[&str]| -> Vec<usize> { (0..=4).map(|i| Places::new(&old, new).place(i)).collect() };
        assert_eq!(places(&["a", "b", "x", "c", "d"]), [0, 1, 3, 4, 5]);
        assert_eq!(places(&["a", "b", "C", "d"]), [0, 1, 2, 3, 4]);
        assert_eq!(places(&["a", "d"]), [0, 1, 1, 1, 2]);
        assert_eq!(places(&[]), [0; 5]);
    }

    /// Two thousand and more paragraphs with everything changed at both ends still take no time.
    #[test]
    fn a_long_document_is_followed_too() {
        let own: Vec<String> = (0..3000).map(|i| format!("line {i}")).collect();
        let old: Vec<&str> = own.iter().map(String::as_str).collect();
        let mut new = old.clone();
        (new[0], new[2999]) = ("first", "last");
        new.remove(1500);
        let p = Places::new(&old, &new);
        assert_eq!((p.place(1499), p.place(1501), p.place(2998)), (1499, 1500, 2997));
        assert_eq!(p.doubts(&[1600..1601], &old, &new), [1599..1600]);
    }
}
