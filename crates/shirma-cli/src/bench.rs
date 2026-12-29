//! Полнота поиска на выдуманных документах с разметкой `[[ТИП|текст]]`.

use crate::Result;
use shirma_core::detect::detect;
use shirma_core::docx::Paragraph;
use std::collections::BTreeMap;
use std::ops::Range;
use std::time::Instant;

pub type Gold = Vec<(String, Range<usize>)>;

pub fn run(path: &str, only: &[&str]) -> Result<()> {
    let docs: BTreeMap<String, String> = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let mut server = crate::server()?;
    let (mut hit, mut total, mut doubted) = (0, 0, 0);
    for (name, doc) in docs {
        if !only.is_empty() && !only.contains(&name.as_str()) {
            continue;
        }
        let lines: Vec<(Paragraph, Gold)> = doc.lines().map(parse).collect();
        let ps: Vec<Paragraph> = lines.iter().map(|(p, _)| p.clone()).collect();
        let started = Instant::now();
        let d = detect(&ps, &mut server, |_, _| {});
        let seconds = started.elapsed().as_secs_f32();
        let (mut missed, mut extra) = (vec![], vec![]);
        let before = (hit, total);
        for (i, (p, gold)) in lines.iter().enumerate() {
            let hidden = |at: usize| d.findings[i].iter().any(|f| f.range.contains(&at));
            for (kind, r) in gold {
                total += 1;
                let open = p.text[r.clone()].char_indices().any(|(k, c)| c.is_alphanumeric() && !hidden(r.start + k));
                if open {
                    let left: String = p.text[r.clone()]
                        .char_indices()
                        .map(|(k, c)| if c.is_alphanumeric() && hidden(r.start + k) { '·' } else { c })
                        .collect();
                    println!("   открыто: {left}");
                }
                if !open {
                    hit += 1;
                    continue;
                }
                let noticed = d.doubts.iter().any(|(n, w)| *n == i && w.start < r.end && r.start < w.end);
                doubted += usize::from(noticed);
                missed.push(format!("{kind}:{}{}", &p.text[r.clone()], if noticed { " (показано)" } else { "" }));
            }
            for f in &d.findings[i] {
                if !gold.iter().any(|(_, r)| r.start < f.range.end && f.range.start < r.end) {
                    extra.push(p.text[f.range.clone()].to_string());
                }
            }
        }
        println!("{name}: {}/{} за {seconds:.1} с", hit - before.0, total - before.1);
        println!("   пропущено: {missed:?}\n   лишнее: {extra:?}\n   ненадёжных страниц: {}", d.unchecked_pages.len());
    }
    println!("ИТОГО: скрыто полностью {hit} из {total}; из пропущенных показано человеку {doubted}");
    Ok(())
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
    let p = Paragraph { part: "bench".into(), text, in_table: false, page_break_before: false, segments: vec![] };
    (p, gold)
}
