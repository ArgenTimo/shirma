//! A check with a real translator: invented document → text with mocks → translation → restoring.

use crate::Result;
use shirma_core::docx::{Entry, Package};
use shirma_core::hide::{Replacement, hide};
use shirma_core::lang::Lang;
use shirma_core::restore::{NoPhrases, Source, restore, spellings};
use shirma_core::rules::{Finding, Kind};
use shirma_core::xml::escape;
use std::collections::BTreeMap;
use std::path::Path;

pub fn package(lines: &[&str]) -> Package {
    let body: String = lines
        .iter()
        .map(|l| format!("<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", escape(l)))
        .collect();
    let ns = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let entry = |n: &str, d: String| Entry { name: n.into(), data: d.into_bytes() };
    Package {
        apart: false,
        entries: vec![
            entry("[Content_Types].xml", "<Types></Types>".into()),
            entry("word/document.xml", format!("<w:document xmlns:w=\"{ns}\"><w:body>{body}</w:body></w:document>")),
        ],
    }
}

pub fn mask(corpus: &str, lang: &str, dir: &str) -> Result<()> {
    let docs: BTreeMap<String, String> = serde_json::from_str(&std::fs::read_to_string(corpus)?)?;
    let (mut lines, mut findings) = (vec![], vec![]);
    for line in docs.get(lang).ok_or("no such language")?.lines() {
        let (p, gold) = crate::bench::parse(line);
        let found = gold.into_iter().map(|(k, range)| Finding::new(range, kind(&k))).collect();
        lines.push(p.text);
        findings.push(found);
    }
    let pkg = package(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    let ps = pkg.paragraphs()?;
    let h = hide(&pkg, &ps, &findings, 2026)?;
    let masked: Vec<String> = Package::read(&h.file)?.paragraphs()?.into_iter().map(|p| p.text).collect();
    let dir = Path::new(dir);
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("original.txt"), lines.join("\n"))?;
    std::fs::write(dir.join("masked.txt"), masked.join("\n"))?;
    std::fs::write(dir.join("case.json"), serde_json::to_string(&(h.lang.code(), &h.replacements))?)?;
    Ok(())
}

/// Hides the given words in a Word file: `words.json` is a list of `[TYPE, text]`. No model is needed.
pub fn hide_words(input: &str, words: &str, dir: &str) -> Result<()> {
    let pkg = Package::read(&std::fs::read(input)?)?;
    let ps = pkg.paragraphs()?;
    let mut words: Vec<(String, String)> = serde_json::from_str(&std::fs::read_to_string(words)?)?;
    words.sort_by_key(|(_, w)| std::cmp::Reverse(w.len()));
    let mut findings: Vec<Vec<Finding>> = Vec::new();
    for p in &ps {
        let mut list: Vec<Finding> = Vec::new();
        for (k, w) in &words {
            for (at, _) in p.text.match_indices(w.as_str()) {
                let range = at..at + w.len();
                if !list.iter().any(|f| f.range.start < range.end && range.start < f.range.end) {
                    list.push(Finding::new(range, kind(k)));
                }
            }
        }
        list.sort_by_key(|f| f.range.start);
        findings.push(list);
    }
    let h = hide(&pkg, &ps, &findings, 2026)?;
    let dir = Path::new(dir);
    std::fs::create_dir_all(dir)?;
    std::fs::copy(input, dir.join("original.docx"))?;
    std::fs::write(dir.join("masked.docx"), &h.file)?;
    std::fs::write(dir.join("case.json"), serde_json::to_string(&(h.lang.code(), &h.replacements))?)?;
    println!("hidden {}, leaks {}", h.replacements.len(), h.leaks.len());
    Ok(())
}

pub fn back(dir: &str, file: Option<&str>) -> Result<()> {
    let dir = Path::new(dir);
    let read = |n: &str| std::fs::read_to_string(dir.join(n));
    let (lang, replacements): (String, Vec<Replacement>) = serde_json::from_str(&read("case.json")?)?;
    let pkg = match std::fs::read(dir.join("original.docx")) {
        Ok(data) => Package::read(&data)?,
        Err(_) => package(&read("original.txt")?.lines().collect::<Vec<_>>()),
    };
    let ps = pkg.paragraphs()?;
    let sent = match file {
        Some(f) if f.ends_with(".txt") => {
            Package::plain(&std::fs::read_to_string(dir.join(f))?.lines().collect::<Vec<_>>())
        }
        Some(f) => Package::read(&std::fs::read(dir.join(f))?)?,
        None => package(&read("translated.txt")?.trim().lines().collect::<Vec<_>>()),
    };
    let from = Lang::from_code(&lang).ok_or("language")?;
    let to = shirma_core::restore::translation_language(&sent)?;
    let list = spellings(&replacements, from, to, &mut NoPhrases);
    let source = Source { package: &pkg, paragraphs: &ps, replacements: &replacements, lang: from };
    let r = restore(&source, &sent, to, &list)?;
    println!(
        "== {} → {} | {:?} | found {} of {}",
        lang,
        to.code(),
        r.mode,
        replacements.len() - r.missing.len(),
        replacements.len()
    );
    for i in &r.missing {
        println!(
            "   not found: {:?} {} (mock {})",
            replacements[*i].kind, replacements[*i].original, replacements[*i].mock
        );
    }
    if !r.leftovers.is_empty() {
        println!("   look like mocks: {:?}", r.leftovers);
    }
    for (what, list) in [("added", &r.added), ("not translated", &r.untranslated)] {
        for text in list {
            println!("   {what}: {}", text.chars().take(80).collect::<String>());
        }
    }
    std::fs::write(dir.join("restored.docx"), &r.file)?;
    let text: Vec<String> = Package::read(&r.file)?.paragraphs()?.into_iter().map(|p| p.text).collect();
    std::fs::write(dir.join("restored.txt"), text.join("\n"))?;
    Ok(())
}

pub fn kind(name: &str) -> Kind {
    match name {
        "PERSON" => Kind::Person,
        "ORG" => Kind::Org,
        "ADDRESS" => Kind::Address,
        "CITY" => Kind::City,
        "DATE" => Kind::Date,
        "BIRTH" => Kind::Birth,
        "AMOUNT" => Kind::Amount,
        "ACCOUNT" => Kind::Account,
        "DOCNUM" => Kind::DocNumber,
        "PHONE" => Kind::Phone,
        "EMAIL" => Kind::Email,
        "POSITION" => Kind::Position,
        _ => Kind::Number,
    }
}
