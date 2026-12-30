//! Hidden and restored without any translation, a Word file has exactly its own text again.

use shirma_core::detect::{self, FindError, Finder};
use shirma_core::docx::Package;
use shirma_core::lang::Lang;
use shirma_core::restore::{NoPhrases, Restored, Source, language_of, readable, restore, spellings};
use shirma_core::rules::Kind;
use shirma_core::{hide, rules};
use std::path::{Path, PathBuf};

/// Answers like a good model: the marked names that are on the page.
struct Marked(Vec<(Kind, String)>);

impl Finder for Marked {
    fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
        Ok(self.0.iter().filter(|(_, v)| page.contains(v.as_str())).cloned().collect())
    }
}

fn marked(folder: &Path) -> Marked {
    let truth: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(folder.join("truth.json")).unwrap()).unwrap();
    let kind = |t: &str| match t {
        "PERSON" => Some(Kind::Person),
        "ORG" => Some(Kind::Org),
        "ADDRESS" => Some(Kind::Address),
        "CITY" => Some(Kind::City),
        _ => None,
    };
    let entities = truth["entities"].as_array().cloned().unwrap_or_default();
    let pairs = entities.iter().filter_map(|e| Some((kind(e["type"].as_str()?)?, e["value"].as_str()?.to_string())));
    Marked(pairs.collect())
}

/// The files of the repository, or all of a folder: SHIRMA_CORPUS=<folder>.
fn sources() -> Vec<PathBuf> {
    let own = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/corpus");
    let root = std::env::var("SHIRMA_CORPUS").unwrap_or_else(|_| own.to_string());
    let mut out: Vec<PathBuf> = std::fs::read_dir(root).unwrap().map(|e| e.unwrap().path()).collect();
    out.retain(|p| p.join("source.docx").exists() && p.join("truth.json").exists());
    out.sort();
    out
}

#[test]
fn a_file_hidden_and_restored_has_its_own_text() {
    let list = sources();
    assert!(!list.is_empty());
    let seeds = std::env::var("SHIRMA_SEEDS").ok().and_then(|n| n.parse().ok()).unwrap_or(2);
    let mut wrong = Vec::new();
    for folder in &list {
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        let package = Package::read(&std::fs::read(folder.join("source.docx")).unwrap()).unwrap();
        let paragraphs = package.paragraphs().unwrap();
        // Without a model at all, and with a good one.
        for (way, mut finder) in [("rules", Marked(vec![])), ("model", marked(folder))] {
            let d = detect::detect(&paragraphs, &mut finder, |_, _| ());
            let findings = detect::chosen(&d.findings, Kind::hidden_by_default);
            // The person has looked at the questions and left those places visible.
            let left = d.doubts.iter().map(|(i, r)| paragraphs[*i].text[r.clone()].to_string()).collect();
            for seed in 0..seeds {
                let h = hide::hide_allowing(&package, &paragraphs, &findings, seed, &left).unwrap();
                if !h.leaks.is_empty() {
                    wrong.push(format!("{name}, {way}, seed {seed}: no file, paragraphs {:?}", h.leaks));
                    continue;
                }
                let list = spellings(&h.replacements, h.lang, h.lang, &mut NoPhrases);
                let source =
                    Source { package: &package, paragraphs: &paragraphs, replacements: &h.replacements, lang: h.lang };
                let sent = Package::read(&h.file).unwrap();
                let back = restore(&source, &sent, h.lang, &list).unwrap();
                for text in not_as_shown(&source, &sent, &back) {
                    wrong.push(format!("{name}, {way}, seed {seed}: shown but not written {text:?}"));
                }
                let back = Package::read(&back.file).unwrap().paragraphs().unwrap();
                assert_eq!(back.len(), paragraphs.len(), "{name}");
                for (i, (a, b)) in paragraphs.iter().zip(&back).enumerate().filter(|(_, (a, b))| a.text != b.text) {
                    wrong.push(format!("{name}, {way}, seed {seed}, {i}: {:?} -> {:?}", a.text, b.text));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Paragraphs of the translation as the window shows them, with every value in its place, that the finished file does
/// not have.
fn not_as_shown(source: &Source, sent: &Package, back: &Restored) -> Vec<String> {
    let solid = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let done = Package::read(&back.file).unwrap().paragraphs().unwrap();
    let done = done.iter().map(|p| solid(&p.text)).collect::<Vec<_>>().join("\n");
    let shown = readable(source, sent).unwrap().paragraphs().unwrap();
    let texts = shown.into_iter().enumerate().filter_map(|(n, p)| {
        let mut text = p.text;
        let list: Vec<_> = back.spots.iter().filter(|s| s.paragraph == n).collect();
        for s in list.iter().rev() {
            text.replace_range(s.range.clone(), &s.shown);
        }
        (!list.is_empty() && !done.contains(&solid(&text))).then_some(text)
    });
    texts.collect()
}

/// Another word in each paragraph of a file: two letters are added to one that is not a part of a mock.
fn touched(file: &[u8], mocks: &[&str]) -> Package {
    let mut package = Package::read(file).unwrap();
    let rule = regex::Regex::new(r"(?s)<w:p[ >].*?</w:p>").unwrap();
    let texts = regex::Regex::new(r"<w:t(?: [^>]*)?>([^<]*)</w:t>").unwrap();
    let word = regex::Regex::new(r"\b\p{Ll}{5,}\b").unwrap();
    for entry in package.entries.iter_mut().filter(|e| e.name == "word/document.xml") {
        let xml = String::from_utf8(entry.data.clone()).unwrap();
        let change = |p: &regex::Captures| -> String {
            for t in texts.captures_iter(&p[0]).filter_map(|c| c.get(1)) {
                let free = |w: &regex::Match| !mocks.iter().any(|m| m.contains(w.as_str()));
                if let Some(w) = word.find_iter(t.as_str()).find(free) {
                    let more = if w.as_str().is_ascii() { "qq" } else { "фф" };
                    let at = t.start() + w.end();
                    return format!("{}{more}{}", &p[0][..at], &p[0][at..]);
                }
            }
            p[0].to_string()
        };
        entry.data = rule.replace_all(&xml, change).into_owned().into_bytes();
    }
    package
}

/// The language is judged from the file that came back, as the window does it. A paper in two languages sent back
/// without a translation has its own letters in both. More seeds: SHIRMA_SEEDS=50, one document: SHIRMA_ONLY=diploma.
#[test]
fn a_file_sent_back_untranslated_keeps_its_letters() {
    let seeds = std::env::var("SHIRMA_SEEDS").ok().and_then(|n| n.parse().ok()).unwrap_or(3);
    let only = std::env::var("SHIRMA_ONLY").unwrap_or_default();
    let (mut wrong, mut reported, mut runs) = (Vec::new(), 0, 0);
    for folder in sources() {
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        if !name.contains(&only) {
            continue;
        }
        let package = Package::read(&std::fs::read(folder.join("source.docx")).unwrap()).unwrap();
        let paragraphs = package.paragraphs().unwrap();
        let d = detect::detect(&paragraphs, &mut marked(&folder), |_, _| ());
        let findings = detect::chosen(&d.findings, Kind::hidden_by_default);
        let left = d.doubts.iter().map(|(i, r)| paragraphs[*i].text[r.clone()].to_string()).collect();
        for seed in 0..seeds {
            let h = hide::hide_allowing(&package, &paragraphs, &findings, seed, &left).unwrap();
            if !h.leaks.is_empty() {
                wrong.push(format!("{name}, seed {seed}: no file, paragraphs {:?}", h.leaks));
                continue;
            }
            let source =
                Source { package: &package, paragraphs: &paragraphs, replacements: &h.replacements, lang: h.lang };
            let mocks: Vec<&str> = h.replacements.iter().map(|r| r.mock.as_str()).collect();
            for (way, sent) in [("unchanged", Package::read(&h.file).unwrap()), ("a word", touched(&h.file, &mocks))] {
                runs += 1;
                let to = language_of(&source, &sent).unwrap();
                let back =
                    restore(&source, &sent, to, &spellings(&h.replacements, h.lang, to, &mut NoPhrases)).unwrap();
                for text in not_as_shown(&source, &sent, &back) {
                    wrong.push(format!("{name}, {way}, seed {seed}: shown but not written {text:?}"));
                }
                let texts = Package::read(&back.file).unwrap().paragraphs().unwrap();
                let told: Vec<usize> = back.missing.iter().map(|i| h.replacements[*i].paragraph).collect();
                reported += told.len();
                if way == "unchanged" && !(told.is_empty() && back.guessed.is_empty()) {
                    wrong.push(format!("{name}, {way}, seed {seed}: reported {told:?}"));
                }
                for (i, (a, b)) in paragraphs.iter().zip(&texts).enumerate() {
                    let b = b.text.replace("фф", "").replace("qq", "");
                    if a.text != b && !told.contains(&i) {
                        wrong.push(format!("{name}, {way}, seed {seed}, {to:?}, {i}: {:?} -> {b:?}", a.text));
                    }
                }
            }
        }
    }
    println!("{runs} runs, reported as not found: {reported}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// The number and the date of an act of the state are public.
#[test]
fn acts_keep_their_numbers() {
    let text = "Правила утверждены постановлением Министерства лесного дела и охоты от 04.02.2011 № 17, пункт 3";
    let p = Package::plain(&[text]);
    let ps = p.paragraphs().unwrap();
    let d = detect::detect(&ps, &mut Marked(vec![]), |_, _| ());
    assert!(detect::chosen(&d.findings, Kind::hidden_by_default)[0].is_empty(), "{:?}", d.findings);
    assert_eq!(rules::laws(text).len(), 1);
}

/// How long hiding and the check after it take for about 100 pages: cargo test --release -- --ignored --nocapture
#[test]
#[ignore = "a measurement"]
fn time_for_a_hundred_pages() {
    let names = ["Кулик Андрей Викторович", "Жилинская Елена Сергеевна", "Ващенко Пётр Ильич", "Мороз Анна Юрьевна"];
    let towns = ["Волковыск", "Кобрин", "Слоним", "Орша"];
    let (mut lines, mut finds) = (vec![], vec![]);
    for i in 0..2500 {
        let mut text = format!("{i}. Настоящим подтверждается, что ");
        let mut found = vec![];
        let mut add = |text: &mut String, value: &str, kind: Kind| {
            found.push(rules::Finding::new(text.len()..text.len() + value.len(), kind));
            text.push_str(value);
        };
        if i % 2 == 0 {
            // A document this long has many people, not four.
            add(&mut text, &format!("{}ов {}", ["Бар", "Громыч", "Лос", "Зубр"][i % 4], names[i % 4]), Kind::Person);
            text.push_str(", проживающий в городе ");
            add(&mut text, towns[i / 2 % 4], Kind::City);
            text.push_str(", уплатил по квитанции ");
            add(&mut text, &format!("{}", 1_000_000 + i * 7919), Kind::DocNumber);
        }
        text.push_str(" в полном объёме исполнил обязанности, предусмотренные настоящим соглашением сторон.");
        lines.push(text);
        finds.push(found);
    }
    let package = Package::plain(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    let ps = package.paragraphs().unwrap();
    let start = std::time::Instant::now();
    let h = hide::hide(&package, &ps, &finds, 1).unwrap();
    let all = start.elapsed();
    let list = spellings(&h.replacements, h.lang, h.lang, &mut NoPhrases);
    let source = Source { package: &package, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
    let start = std::time::Instant::now();
    restore(&source, &Package::read(&h.file).unwrap(), h.lang, &list).unwrap();
    println!(
        "hidden and checked: {all:.1?}, one full restore: {:.1?}, unsure: {:?}, leaks: {:?}",
        start.elapsed(),
        h.unsure,
        h.leaks
    );
}

/// The initials of a stand-in are written in the letters of the translation, and the real ones come back there.
#[test]
fn changed_initials_are_found_in_a_translation() {
    let cases = [
        ("Договор подписал [], директор", "The contract was signed by [], director", Lang::Ru, Lang::En),
        ("Договір підписав [], директор", "Il contratto è stato firmato da [], direttore", Lang::Uk, Lang::It),
        ("The contract was signed by [], director", "Договор подписал [], директор", Lang::En, Lang::Ru),
    ];
    let people = [
        ["Д. М. Мельников", "Г. Петренко", "Савченко П. С."],
        ["Д. М. Мельник", "Г. Петренко", "Савченко П. С."],
        ["D. M. Thistlewood", "P. Ashworth", "Marsh S. R."],
    ];
    let (mut kept, mut reported, mut lost, mut runs) = (vec![], vec![], vec![], 0);
    for ((from, to, lang, target), people) in cases.into_iter().zip(people) {
        for name in people {
            let line = from.replace("[]", name);
            let package = Package::plain(&[&line, from.split("[]").next().unwrap()]);
            let paragraphs = package.paragraphs().unwrap();
            let at = line.find(name).unwrap();
            let findings = vec![vec![rules::Finding::new(at..at + name.len(), Kind::Person)], vec![]];
            for seed in 0..20 {
                let h = hide::hide(&package, &paragraphs, &findings, seed).unwrap();
                let r = &h.replacements[0];
                let same = name.split(' ').zip(r.mock.split(' ')).any(|(a, b)| a.ends_with('.') && a == b);
                if same {
                    kept.push(format!("{name} {seed}: {}", r.mock));
                }
                // The translator writes the stand-in as the program itself would write such a name.
                let stand_in = hide::Replacement { original: r.mock.clone(), ..r.clone() };
                let sent = to.replace("[]", &spellings(&[stand_in], lang, target, &mut NoPhrases)[0].text);
                let known = spellings(&h.replacements, lang, target, &mut NoPhrases);
                let source = Source { package: &package, paragraphs: &paragraphs, replacements: &h.replacements, lang };
                let sent_file = Package::plain(&[&sent, to.split("[]").next().unwrap()]);
                let back = restore(&source, &sent_file, target, &known).unwrap();
                assert_eq!(not_as_shown(&source, &sent_file, &back), Vec::<String>::new(), "{name} {seed}");
                let text = Package::read(&back.file).unwrap().paragraphs().unwrap()[0].text.clone();
                runs += 1;
                if text != to.replace("[]", &known[0].text) {
                    let list = if back.missing.is_empty() { &mut lost } else { &mut reported };
                    list.push(format!("{name} {seed}: {sent} -> {text}"));
                }
            }
        }
    }
    println!("{runs} runs, kept {}, reported {reported:?}, lost {lost:?}", kept.len());
    assert!(kept.is_empty(), "{kept:?}");
    assert!(lost.is_empty(), "nobody was told: {lost:?}");
    // A surname spelled in another alphabet is not always recognised; then the person is told.
    assert!(reported.len() * 50 <= runs, "{reported:?}");
}
