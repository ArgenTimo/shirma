//! Precision and recall on invented documents marked up as `[[KIND|text]]`. A line of a table starts with `|`.

use crate::Result;
use shirma_core::detect::{FindError, Finder, detect};
use shirma_core::docx::Paragraph;
use shirma_core::rules::Kind;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::PathBuf;
use std::time::Instant;

pub type Gold = Vec<(String, Range<usize>)>;

/// Characters of an ordinary page: the unit of "per page" numbers.
const PAGE: f32 = 1800.0;

/// Repeats the answers of earlier runs from the folder `BENCH_CACHE`, so that only new questions wait for the model.
struct Memory<'a> {
    model: Option<&'a mut dyn Finder>,
    folder: Option<PathBuf>,
    asked: usize,
    letters: usize,
}

impl Finder for Memory<'_> {
    fn find(&mut self, page: &str) -> std::result::Result<Vec<(Kind, String)>, FindError> {
        self.asked += 1;
        self.letters += page.chars().count();
        let Some(model) = self.model.as_mut() else { return Ok(vec![]) };
        let name = |f: &PathBuf| {
            let hash = shirma_core::detect::ask::SYSTEM
                .bytes()
                .chain(page.bytes())
                .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
            f.join(format!("{hash:016x}.json"))
        };
        let file = self.folder.as_ref().map(name);
        if let Some(text) = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok())
            && let Ok(known) = serde_json::from_str(&text)
        {
            return Ok(known);
        }
        let answer = model.find(page)?;
        if let (Some(f), Ok(text)) = (file, serde_json::to_string(&answer)) {
            let _ = std::fs::write(f, text);
        }
        Ok(answer)
    }
}

/// A capital letter or a digit: only such words can point at somebody.
fn telling(word: &str) -> bool {
    word.chars().any(|c| c.is_uppercase() || c.is_ascii_digit()) && !word.chars().all(|c| c == '0')
}

#[derive(Default)]
struct Score {
    hit: usize,
    total: usize,
    right: usize,
    found: usize,
}

pub fn run(path: &str, only: &[&str]) -> Result<()> {
    let docs: BTreeMap<String, String> = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    // `SHIRMA_SERVER=none`: what the rules do alone.
    let alone = std::env::var("SHIRMA_SERVER").is_ok_and(|s| s == "none");
    let mut server = if alone { None } else { Some(crate::server()?) };
    let folder = std::env::var_os("BENCH_CACHE").map(PathBuf::from);
    let mut scores: BTreeMap<String, Score> = BTreeMap::new();
    let mut repeats = 0;
    let (mut size, mut wrong, mut doubts, mut shown, mut asked, mut letters) = (0, 0, 0, 0, 0, 0);
    for (name, doc) in docs {
        if !only.is_empty() && !only.contains(&name.as_str()) {
            continue;
        }
        let lines: Vec<(Paragraph, Gold)> = doc.lines().flat_map(cells).collect();
        let ps: Vec<Paragraph> = lines.iter().map(|(p, _)| p.clone()).collect();
        let mut memory = Memory {
            model: server.as_mut().map(|s| s as &mut dyn Finder),
            folder: folder.clone(),
            asked: 0,
            letters: 0,
        };
        let started = Instant::now();
        let d = detect(&ps, &mut memory, |_, _| {});
        let seconds = started.elapsed().as_secs_f32();
        (asked, letters) = (asked + memory.asked, letters + memory.letters);
        let (mut missed, mut extra) = (vec![], vec![]);
        for (i, (p, gold)) in lines.iter().enumerate() {
            size += p.text.chars().count();
            let found: Vec<_> = d.findings[i].iter().filter(|f| f.kind.hidden_by_default()).collect();
            let covered = |at: usize| found.iter().any(|f| f.range.contains(&at));
            for (kind, r) in gold {
                let score = scores.entry(kind.clone()).or_default();
                score.total += 1;
                // «г.», "of" inside an address may stay; a login in small letters may not.
                let whole = |w: &&str| kind == "OTHER" || kind == "URL" || kind == "EMAIL" || telling(w);
                let at = |w: &str| w.as_ptr() as usize - p.text.as_ptr() as usize;
                let parts = p.text[r.clone()].split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
                if parts.filter(whole).all(|w| covered(at(w))) {
                    score.hit += 1;
                    continue;
                }
                let noticed = d.doubts.iter().any(|(n, w)| *n == i && w.start < r.end && r.start < w.end);
                shown += usize::from(noticed);
                missed.push(format!("{kind}:{}{}", &p.text[r.clone()], if noticed { " (shown)" } else { "" }));
            }
            for f in found {
                let marked = |at: usize| gold.iter().any(|(_, r)| r.contains(&at));
                let bad = p.text[f.range.clone()]
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| {
                        !w.is_empty()
                            && !["Mr", "Mrs", "Ms", "Dr", "Miss"].contains(w)
                            && !marked(w.as_ptr() as usize - p.text.as_ptr() as usize)
                    })
                    .count();
                let score = scores.entry(format!("{:?}", f.kind).to_uppercase()).or_default();
                score.found += 1;
                score.right += usize::from(bad == 0);
                if bad > 0 {
                    wrong += bad;
                    extra.push(format!("{:?}:{}", f.kind, &p.text[f.range.clone()]));
                }
            }
        }
        let on: Vec<_> = shirma_core::detect::chosen(&d.findings, Kind::hidden_by_default);
        // What the program would ask before saving, besides the doubts.
        let again: Vec<&str> = shirma_core::hide::exposed(&ps, &on, &BTreeSet::new())
            .into_iter()
            .filter(|(i, r)| !d.doubts.iter().any(|(n, x)| n == i && x.start < r.end && r.start < x.end))
            .map(|(i, r)| &ps[i].text[r])
            .collect();
        repeats += again.len();
        println!("   repeated in the open: {again:?}");
        doubts += d.doubts.len();
        let doubted: Vec<&str> = d.doubts.iter().map(|(i, r)| &ps[*i].text[r.clone()]).collect();
        println!("{name}: {seconds:.1} s, {} questions, {} letters", memory.asked, memory.letters);
        println!("   missed: {missed:?}\n   extra: {extra:?}\n   doubts: {doubted:?}");
        if !d.unchecked_pages.is_empty() {
            println!("   unreliable pages: {}", d.unchecked_pages.len());
        }
    }
    let share = |a: usize, b: usize| (a * 100).checked_div(b).map_or("  -".to_string(), |s| format!("{s:3}"));
    println!("kind        recall            precision of findings");
    let (mut hit, mut total) = (0, 0);
    for (kind, s) in &scores {
        println!(
            "{kind:10} {}% ({}/{})   {}% ({}/{})",
            share(s.hit, s.total),
            s.hit,
            s.total,
            share(s.right, s.found),
            s.right,
            s.found
        );
        (hit, total) = (hit + s.hit, total + s.total);
    }
    let pages = size as f32 / PAGE;
    println!(
        "TOTAL: hidden {hit} of {total} ({shown} of the missed shown as doubts); {pages:.1} pages: {:.1} words hidden by mistake and {:.1} doubts per page, {repeats} repeats in the open; {asked} questions, {letters} letters of {size}",
        wrong as f32 / pages,
        doubts as f32 / pages
    );
    Ok(())
}

fn cells(line: &str) -> Vec<(Paragraph, Gold)> {
    let Some(row) = line.strip_prefix('|') else { return vec![parse(line)] };
    // The bar inside a mark does not separate cells.
    let row = row.replace("[[", "\u{1}").replace("]]", "\u{2}");
    let (mut out, mut cell, mut inside) = (vec![], String::new(), false);
    for c in row.chars() {
        inside = c == '\u{1}' || inside && c != '\u{2}';
        if c == '|' && !inside { out.push(std::mem::take(&mut cell)) } else { cell.push(c) }
    }
    out.push(cell);
    out.iter()
        .map(|c| {
            let (mut p, gold) = parse(&c.replace('\u{1}', "[[").replace('\u{2}', "]]"));
            p.in_table = true;
            (p, gold)
        })
        .collect()
}

pub fn parse(line: &str) -> (Paragraph, Gold) {
    let (mut text, mut gold, mut rest) = (String::new(), vec![], line);
    while let Some((head, tail)) = rest.split_once("[[") {
        let Some((mark, after)) = tail.split_once("]]") else {
            break;
        };
        text.push_str(head);
        let (kind, value) = mark.split_once('|').unwrap_or(("?", mark));
        gold.push((kind.to_string(), text.len()..text.len() + value.len()));
        text.push_str(value);
        rest = after;
    }
    text.push_str(rest);
    let p = Paragraph {
        part: "bench".into(),
        text,
        in_table: false,
        page_break_before: false,
        segments: vec![],
        pictures: vec![],
        comb: false,
        cell: None,
    };
    (p, gold)
}
