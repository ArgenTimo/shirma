//! Hidden and restored without any translation, a Word file has exactly its own text again.

use shirma_core::detect::{self, FindError, Finder};
use shirma_core::docx::Package;
use shirma_core::restore::{NoPhrases, Source, restore, spellings};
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
            for seed in 0..2 {
                let h = hide::hide_allowing(&package, &paragraphs, &findings, seed, &left).unwrap();
                if !h.leaks.is_empty() {
                    wrong.push(format!("{name}, {way}, seed {seed}: no file, paragraphs {:?}", h.leaks));
                    continue;
                }
                let list = spellings(&h.replacements, h.lang, h.lang, &mut NoPhrases);
                let source =
                    Source { package: &package, paragraphs: &paragraphs, replacements: &h.replacements, lang: h.lang };
                let back = restore(&source, &Package::read(&h.file).unwrap(), h.lang, &list).unwrap();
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
