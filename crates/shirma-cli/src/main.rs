mod bench;
mod probe;
#[cfg(all(feature = "preview", unix))]
mod serve;

use shirma_core::docx::{Package, Paragraph};
use shirma_core::layout;
use shirma_core::ocr::{Eyes, Picture};
use shirma_core::pdf::{self, Page, Quality};
use shirma_core::speed::{self, Speed};
use shirma_core::vault::{Case, Form, Left, Vault};
use shirma_core::{detect, hide, llm, restore, rules::Kind, scan};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage:
  shirma-cli roundtrip <in.docx> <out.docx>
  shirma-cli pdf <in.pdf|jpg|png…> <out.docx> [text|copy]
                                                PDF or a picture to Word: only the text, or every thing
                                                in its place; needs SHIRMA_PDFIUM
  shirma-cli find <in.docx>                     how much of what is found, without document text
  shirma-cli hide <in.docx> <out.docx>          replace the data with invented data
  shirma-cli restore <translation.docx> <out.docx>  bring the real data back
  shirma-cli bench <set.json> [name…]           recall on a marked-up set

The model is set by SHIRMA_SERVER (llama-server), SHIRMA_MODEL (.gguf) and
SHIRMA_DEVICE (for example Vulkan0 or cpu). The folder with cases is SHIRMA_HOME.
SHIRMA_SPEED is fast, balanced or cool.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Some(speed) = std::env::var("SHIRMA_SPEED").ok().and_then(|s| Speed::from_code(&s)) {
        speed::set(speed);
    }
    let result = match args.as_slice() {
        ["roundtrip", input, output] => roundtrip(input, output),
        #[cfg(all(feature = "preview", unix))]
        ["serve", ui, port] => serve::run(ui, port),
        ["probe-mask", corpus, lang, dir] => probe::mask(corpus, lang, dir),
        ["probe-hide", input, words, dir] => probe::hide_words(input, words, dir),
        ["probe-back", dir] => probe::back(dir, None),
        ["probe-back", dir, file] => probe::back(dir, Some(file)),
        ["pdf", input, output] => pdf_to_word(input, output, Form::Text),
        ["pdf", input, output, "text"] => pdf_to_word(input, output, Form::Text),
        ["pdf", input, output, "copy"] => pdf_to_word(input, output, Form::Copy),
        ["find", input] => find(input),
        ["hide", input, output] => hide_file(input, output, false),
        ["hide", input, output, "--reviewed"] => hide_file(input, output, true),
        ["restore", input, output] => restore_file(input, output),
        ["bench", corpus, only @ ..] => bench::run(corpus, only),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn pdf_to_word(input: &str, output: &str, form: Form) -> Result<()> {
    let library = std::env::var("SHIRMA_PDFIUM").map_err(|_| "SHIRMA_PDFIUM is not set")?;
    let started = Instant::now();
    let mut eyes = Eyes::open(Path::new(&library).parent().unwrap_or(Path::new("")));
    let mut sure = Vec::new();
    let see = |picture: &Picture, page: &mut Page| sure.extend(eyes.as_mut().and_then(|e| e.read(picture, page)));
    let data = std::fs::read(input)?;
    let pages = if data.starts_with(b"%PDF") {
        let mut pages =
            pdf::read(Path::new(&library), &data, see, |_, _| true).map_err(|e| format!("PDF not read: {e:?}"))?;
        if let Some(eyes) = &mut eyes {
            for p in &mut pages {
                eyes.read_pictures(p);
            }
        }
        pages
    } else {
        let eyes = eyes.as_mut().ok_or("no recognition models")?;
        let (pages, clear) =
            scan::image_document(&data, eyes, |_, _| true).map_err(|e| format!("picture not read: {e:?}"))?;
        sure = clear;
        pages
    };
    let glyphs: usize = pages.iter().map(|p| p.glyphs.len()).sum();
    let bad: Vec<usize> = pages
        .iter()
        .enumerate()
        .filter(|(_, p)| matches!(p.quality, Quality::Scan | Quality::Broken))
        .map(|(i, _)| i + 1)
        .collect();
    let (package, left_out, languages) = layout::document_as(&pages, form);
    let kept: usize = package.paragraphs()?.iter().flat_map(|p| p.text.chars()).filter(|c| !c.is_whitespace()).count();
    println!("pages: {}, without reliable text: {bad:?}, confidence in scans: {sure:.2?}", pages.len());
    println!("letters in the PDF: {glyphs}, in Word: {kept}, time: {:.2} s", started.elapsed().as_secs_f32());
    let stamps = left_out.iter().filter(|l| l.kind == Left::Stamp).count();
    println!("stamps left out: {stamps}");
    if let Some(l) = languages {
        println!("the same in {:?}, taken: {:?}", l.found, l.taken);
    }
    std::fs::write(output, package.write()?)?;
    Ok(())
}

fn roundtrip(input: &str, output: &str) -> Result<()> {
    let pkg = Package::read(&std::fs::read(input)?)?;
    println!("parts with text: {}, paragraphs: {}", pkg.text_parts().len(), pkg.paragraphs()?.len());
    std::fs::write(output, pkg.write()?)?;
    Ok(())
}

pub fn server() -> Result<llm::Server> {
    let var = |n: &str| std::env::var(n).map_err(|_| format!("{n} is not set"));
    let device = std::env::var("SHIRMA_DEVICE").ok();
    let cpu = device.as_deref() == Some("cpu");
    let started = Instant::now();
    let server = llm::Server::start(&llm::Options {
        binary: Path::new(&var("SHIRMA_SERVER")?),
        model: Path::new(&var("SHIRMA_MODEL")?),
        device: if cpu { Some("none") } else { device.as_deref() },
        gpu: !cpu,
        threads: std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, 8)),
        stop: std::sync::Arc::default(),
    })
    .map_err(|_| "the model did not start")?;
    println!("model ready in {:.1} s", started.elapsed().as_secs_f32());
    Ok(server)
}

fn vault() -> Result<Vault> {
    let dir = std::env::var("SHIRMA_HOME").map_err(|_| "SHIRMA_HOME is not set")?;
    Ok(Vault::open(Path::new(&dir))?)
}

fn hide_file(input: &str, output: &str, reviewed: bool) -> Result<()> {
    let vault = vault()?;
    let original = std::fs::read(input)?;
    let pkg = Package::read(&original)?;
    let ps = pkg.paragraphs()?;
    let mut server = server()?;
    let d = detect::detect(&ps, &mut server, |n, all| eprintln!("page {n} of {all}"));
    // The standard library keys its hashes with system randomness.
    let seed = std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), 0);
    let findings = detect::chosen(&d.findings, Kind::hidden_by_default);
    // Whoever has read the doubtful places and hidden none of them leaves them visible: they do not stop the file.
    let left = d.doubts.iter().filter(|_| reviewed).map(|(i, r)| ps[*i].text[r.clone()].to_string()).collect();
    let h = hide::hide_allowing(&pkg, &ps, &findings, seed, &left)?;
    println!("language: {}, replacements: {}, removed: {:?}", h.lang.code(), h.replacements.len(), h.cleaned);
    println!("doubts: {}, unchecked pages: {}", d.doubts.len(), d.unchecked_pages.len());
    if !(d.unchecked_pages.is_empty() && d.doubts.is_empty()) && !reviewed {
        return Err(
            "no file created: there are unchecked or doubtful places; look at them and repeat with --reviewed".into()
        );
    }
    if !h.leaks.is_empty() {
        return Err(format!("no file created: real data is left in paragraphs {:?}", h.leaks).into());
    }
    if !h.unsure.is_empty() {
        println!("LOOK: paragraphs {:?} would not come back exactly", h.unsure);
    }
    let title = Path::new(input).file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let case = Case { replacements: h.replacements, ..Case::new(title, h.lang) };
    println!("case {}", vault.add(&case, &original)?);
    std::fs::write(output, h.file)?;
    Ok(())
}

fn restore_file(input: &str, output: &str) -> Result<()> {
    let vault = vault()?;
    let sent = Package::read(&std::fs::read(input)?)?;
    let mut best: Option<(f32, String, Case, Package, Vec<Paragraph>)> = None;
    for (id, case) in vault.list()? {
        let package = Package { apart: !case.combs, ..Package::read(&vault.document(&id, &case)?)? };
        let paragraphs = package.paragraphs()?;
        let source = restore::Source {
            package: &package,
            paragraphs: &paragraphs,
            replacements: &case.replacements,
            lang: case.lang,
        };
        let score = restore::likeness(&source, &sent)?;
        if best.as_ref().is_none_or(|(s, ..)| score > *s) {
            best = Some((score, id, case, package, paragraphs));
        }
    }
    let Some((score, id, case, package, paragraphs)) = best.filter(|b| b.0 >= 0.3) else {
        return Err("no original document found for this translation".into());
    };
    let source = restore::Source {
        package: &package,
        paragraphs: &paragraphs,
        replacements: &case.replacements,
        lang: case.lang,
    };
    let to = restore::language_of(&source, &sent)?;
    let list = restore::spellings(&case.replacements, case.lang, to, &mut restore::NoPhrases);
    let r = restore::restore(&source, &sent, to, &list)?;
    println!("case {id}, likeness {:.0}%, {} → {}, {:?}", score * 100.0, case.lang.code(), to.code(), r.mode);
    println!("restored {} of {}", case.replacements.len() - r.missing.len(), case.replacements.len());
    if !(r.missing.is_empty() && r.leftovers.is_empty()) {
        println!("LOOK: not found: {}, words like stand-ins: {}", r.missing.len(), r.leftovers.len());
    }
    if !r.tight.is_empty() {
        let mut pages: Vec<usize> = r.tight.iter().map(|t| t.page).collect();
        pages.dedup();
        println!("LOOK: {} texts are too long for their places, pages {pages:?}", r.tight.len());
    }
    std::fs::write(output, r.file)?;
    Ok(())
}

fn find(input: &str) -> Result<()> {
    let ps = Package::read(&std::fs::read(input)?)?.paragraphs()?;
    let mut server = server()?;
    let started = Instant::now();
    let d = detect::detect(&ps, &mut server, |n, all| eprintln!("page {n} of {all}"));
    let mut counts: BTreeMap<Kind, usize> = BTreeMap::new();
    for f in d.findings.iter().flatten() {
        *counts.entry(f.kind).or_default() += 1;
    }
    println!("{counts:?}");
    println!(
        "doubts: {}, pages with an unreliable answer: {}, time: {:.1} s",
        d.doubts.len(),
        d.unchecked_pages.len(),
        started.elapsed().as_secs_f32()
    );
    Ok(())
}
