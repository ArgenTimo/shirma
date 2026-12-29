mod bench;
mod probe;
#[cfg(all(feature = "preview", unix))]
mod serve;

use shirma_core::docx::{Package, Paragraph};
use shirma_core::layout;
use shirma_core::ocr::{Eyes, Picture};
use shirma_core::pdf::{self, Page, Quality};
use shirma_core::vault::{Case, Review, Vault};
use shirma_core::{detect, hide, llm, restore, rules::Kind};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "использование:
  shirma-cli roundtrip <вход.docx> <выход.docx>
  shirma-cli pdf <вход.pdf> <выход.docx>        PDF в Word, нужна SHIRMA_PDFIUM
  shirma-cli find <вход.docx>          сколько чего найдено, без текста документа
  shirma-cli hide <вход.docx> <выход.docx>       заменить данные выдуманными
  shirma-cli restore <перевод.docx> <выход.docx> вернуть настоящие данные
  shirma-cli bench <набор.json> [имя…] полнота на размеченном наборе

Модель задают переменные SHIRMA_SERVER (llama-server), SHIRMA_MODEL (.gguf),
SHIRMA_DEVICE (например Vulkan0 или cpu). Папка дел — SHIRMA_HOME.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["roundtrip", input, output] => roundtrip(input, output),
        #[cfg(all(feature = "preview", unix))]
        ["serve", ui, port] => serve::run(ui, port),
        ["probe-mask", corpus, lang, dir] => probe::mask(corpus, lang, dir),
        ["probe-back", dir] => probe::back(dir, None),
        ["probe-back", dir, file] => probe::back(dir, Some(file)),
        ["pdf", input, output] => pdf_to_word(input, output),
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
            eprintln!("Ошибка: {e}");
            ExitCode::FAILURE
        }
    }
}

fn pdf_to_word(input: &str, output: &str) -> Result<()> {
    let library = std::env::var("SHIRMA_PDFIUM").map_err(|_| "не задана переменная SHIRMA_PDFIUM")?;
    let started = Instant::now();
    let mut eyes = Eyes::open(Path::new(&library).parent().unwrap_or(Path::new("")));
    let mut sure = Vec::new();
    let see = |picture: &Picture, page: &mut Page| sure.extend(eyes.as_mut().and_then(|e| e.read(picture, page)));
    let pages = pdf::read(Path::new(&library), &std::fs::read(input)?, see, |_, _| true)
        .map_err(|e| format!("PDF не прочитан: {e:?}"))?;
    let glyphs: usize = pages.iter().map(|p| p.glyphs.len()).sum();
    let bad: Vec<usize> = pages
        .iter()
        .enumerate()
        .filter(|(_, p)| matches!(p.quality, Quality::Scan | Quality::Broken))
        .map(|(i, _)| i + 1)
        .collect();
    let package = layout::document(&pages);
    let kept: usize = package.paragraphs()?.iter().flat_map(|p| p.text.chars()).filter(|c| !c.is_whitespace()).count();
    println!("страниц: {}, без надёжного текста: {bad:?}, уверенность в сканах: {sure:.2?}", pages.len());
    println!("букв в PDF: {glyphs}, в Word: {kept}, время: {:.2} с", started.elapsed().as_secs_f32());
    std::fs::write(output, package.write()?)?;
    Ok(())
}

fn roundtrip(input: &str, output: &str) -> Result<()> {
    let pkg = Package::read(&std::fs::read(input)?)?;
    println!("частей с текстом: {}, абзацев: {}", pkg.text_parts().len(), pkg.paragraphs()?.len());
    std::fs::write(output, pkg.write()?)?;
    Ok(())
}

pub fn server() -> Result<llm::Server> {
    let var = |n: &str| std::env::var(n).map_err(|_| format!("не задана переменная {n}"));
    let device = std::env::var("SHIRMA_DEVICE").ok();
    let cpu = device.as_deref() == Some("cpu");
    let started = Instant::now();
    let server = llm::Server::start(&llm::Options {
        binary: Path::new(&var("SHIRMA_SERVER")?),
        model: Path::new(&var("SHIRMA_MODEL")?),
        device: if cpu { Some("none") } else { device.as_deref() },
        gpu: !cpu,
        threads: std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, 8)),
    })
    .map_err(|_| "модель не запустилась")?;
    println!("модель готова за {:.1} с", started.elapsed().as_secs_f32());
    Ok(server)
}

fn vault() -> Result<Vault> {
    let dir = std::env::var("SHIRMA_HOME").map_err(|_| "не задана переменная SHIRMA_HOME")?;
    Ok(Vault::open(Path::new(&dir))?)
}

fn hide_file(input: &str, output: &str, reviewed: bool) -> Result<()> {
    let vault = vault()?;
    let original = std::fs::read(input)?;
    let pkg = Package::read(&original)?;
    let ps = pkg.paragraphs()?;
    let mut server = server()?;
    let d = detect::detect(&ps, &mut server, |n, all| eprintln!("страница {n} из {all}"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let h = hide::hide(&pkg, &ps, &d.findings, now.as_nanos() as u64)?;
    println!("язык: {}, замен: {}, убрано: {:?}", h.lang.code(), h.replacements.len(), h.cleaned);
    println!("сомнительных мест: {}, непроверенных страниц: {}", d.doubts.len(), d.unchecked_pages.len());
    if !(d.unchecked_pages.is_empty() && d.doubts.is_empty()) && !reviewed {
        return Err(
            "файл не создан: есть непроверенные или сомнительные места; посмотрите их сами и повторите с --reviewed"
                .into(),
        );
    }
    if !h.leaks.is_empty() {
        return Err(format!("файл не создан: настоящие данные остались в абзацах {:?}", h.leaks).into());
    }
    let title = Path::new(input).file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let case = Case {
        created: now.as_secs(),
        title,
        lang: h.lang,
        replacements: h.replacements,
        seen: vec![],
        spellings: None,
        review: Review::default(),
        masked: None,
        finished: None,
    };
    println!("дело {}", vault.add(&case, &original)?);
    std::fs::write(output, h.file)?;
    Ok(())
}

fn restore_file(input: &str, output: &str) -> Result<()> {
    let vault = vault()?;
    let sent = Package::read(&std::fs::read(input)?)?;
    let mut best: Option<(f32, String, Case, Package, Vec<Paragraph>)> = None;
    for (id, case) in vault.list()? {
        let package = Package::read(&vault.document(&id)?)?;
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
        return Err("для этого перевода не нашлось исходного документа".into());
    };
    let source = restore::Source {
        package: &package,
        paragraphs: &paragraphs,
        replacements: &case.replacements,
        lang: case.lang,
    };
    let to = restore::translation_language(&sent)?;
    let list = restore::spellings(&case.replacements, case.lang, to, &mut restore::NoPhrases);
    let r = restore::restore(&source, &sent, to, &list)?;
    println!("дело {id}, сходство {:.0}%, {} → {}, {:?}", score * 100.0, case.lang.code(), to.code(), r.mode);
    println!("вернулось {} из {}", case.replacements.len() - r.missing.len(), case.replacements.len());
    std::fs::write(output, r.file)?;
    Ok(())
}

fn find(input: &str) -> Result<()> {
    let ps = Package::read(&std::fs::read(input)?)?.paragraphs()?;
    let mut server = server()?;
    let started = Instant::now();
    let d = detect::detect(&ps, &mut server, |n, all| eprintln!("страница {n} из {all}"));
    let mut counts: BTreeMap<Kind, usize> = BTreeMap::new();
    for f in d.findings.iter().flatten() {
        *counts.entry(f.kind).or_default() += 1;
    }
    println!("{counts:?}");
    println!(
        "сомнительных мест: {}, страниц с ненадёжным ответом: {}, время: {:.1} с",
        d.doubts.len(),
        d.unchecked_pages.len(),
        started.elapsed().as_secs_f32()
    );
    Ok(())
}
