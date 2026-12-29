//! Весь путь пользователя без окна: команды на входе, готовые для показа данные на выходе.
//!
//! Окно ничего не решает само, поэтому путь целиком проверяется тестами.

use crate::detect::{self, FindError, Finder, is_capitalised, locate, stem, words};
use crate::docx::{Package, Paragraph};
use crate::hide;
use crate::lang::Lang;
use crate::layout;
use crate::llm::{Options, Server};
use crate::ocr::{self, Eyes};
use crate::pdf::{self, PdfError, Quality};
use crate::restore::{self, Mode, Phrases, Source};
use crate::rules::{Finding, Kind, overlaps};
use crate::vault::{Case, Review, Vault};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Сообщение для человека: что случилось и что делать.
type Answer = Result<Value, String>;

/// Модель: ищет данные и переводит короткие слова вроде должностей.
pub trait Mind: Finder + Phrases + Send {}
impl<T: Finder + Phrases + Send> Mind for T {}
pub type Wake = Box<dyn Fn() -> Result<Box<dyn Mind>, FindError> + Send>;

/// Сколько держать модель в памяти без дела.
const IDLE: Duration = Duration::from_secs(300);

pub struct Desk {
    vault: Arc<Vault>,
    documents: PathBuf,
    jobs: Sender<Job>,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    cancel: AtomicBool,
    /// Дело читают, меняют и пишут под этим замком: иначе поздняя запись вернула бы старые отметки.
    edit: Mutex<()>,
    /// Правки, которые можно отменить, и перевод, который ждёт проверки.
    history: Mutex<Vec<(String, Review)>>,
    translated: Mutex<Option<(String, Vec<u8>)>>,
}

#[derive(Default, Clone)]
enum Status {
    #[default]
    Idle,
    Working {
        step: &'static str,
        page: usize,
        pages: usize,
    },
    Ready(String),
    Failed(String),
}

enum Job {
    Read(PathBuf),
    Match { data: Vec<u8>, case: Option<String> },
}

const NO_MODEL: &str =
    "Не получилось запустить помощника внутри программы. Перезагрузите компьютер и попробуйте ещё раз.";
const NOT_WORD: &str = "Этот файл не открывается как документ Word. Откройте его в Word, сохраните как «Документ Word (.docx)» и выберите снова.";
const NOT_SAVED: &str = "Не получилось сохранить файл. Проверьте, есть ли место на диске, и попробуйте ещё раз.";
const GONE: &str = "Этот документ не нашёлся. Вернитесь в начало и откройте его заново.";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    pub fn new(data: &Path, documents: &Path, pdfium: &Path, wake: Wake) -> Result<Self, String> {
        let vault = Arc::new(Vault::open(data).map_err(|e| format!("Не получилось открыть папку программы: {e}."))?);
        let shared = Arc::new(Shared::default());
        let (jobs, queue) = mpsc::channel();
        let worker = Worker {
            vault: Arc::clone(&vault),
            shared: Arc::clone(&shared),
            pdfium: pdfium.to_path_buf(),
            wake,
            mind: None,
        };
        // Один постоянный поток: модель привязана к потоку, который её запустил.
        std::thread::Builder::new()
            .name("shirma-worker".into())
            .spawn(move || worker.run(&queue))
            .map_err(|_| "Не хватает памяти. Закройте другие программы и попробуйте ещё раз.".to_string())?;
        Ok(Self { vault, documents: documents.to_path_buf(), jobs, shared })
    }

    /// Единственный вход для окна.
    pub fn call(&self, command: &str, args: &Value) -> Answer {
        let text = |k: &str| args[k].as_str().unwrap_or_default().to_string();
        let number = |k: &str| args[k].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(usize::MAX);
        match command {
            "home" => self.home(),
            "open" => self.open(&PathBuf::from(text("path"))),
            "status" => Ok(self.status()),
            "cancel" => {
                self.shared.cancel.store(true, Ordering::Relaxed);
                Ok(Value::Null)
            }
            "review" => self.review(&text("id")),
            "show" => self.change(&text("id"), |ps, r| unhide(ps, r, number("paragraph"), number("from"))),
            "hide" => self.change(&text("id"), |ps, r| mark(ps, r, number("paragraph"), number("from"), number("to"))),
            "keep" => self.change(&text("id"), |ps, r| keep(ps, r, number("paragraph"), number("from"))),
            "keep_all" => self.change(&text("id"), |_, r| r.doubts.clear()),
            "checked" => self.change(&text("id"), |_, r| r.unchecked.clear()),
            "undo" => self.undo(&text("id")),
            "save" => self.save(&text("id")),
            "request" => Ok(json!(request(&text("to")))),
            "translated" => {
                let data = std::fs::read(text("path")).map_err(|_| {
                    "Файл не открывается. Если он открыт в Word, закройте его и попробуйте ещё раз.".to_string()
                })?;
                self.translated(data, args)
            }
            "pasted" => {
                let pasted = text("text");
                if pasted.trim().is_empty() {
                    return Err("Вставьте сюда текст перевода.".into());
                }
                let lines: Vec<&str> = pasted.lines().filter(|l| !l.trim().is_empty()).collect();
                let data = Package::plain(&lines).write().map_err(|_| NOT_SAVED.to_string())?;
                self.translated(data, args)
            }
            "spellings" => self.spellings(&text("id")),
            "spell" => self.spell(&text("id"), number("index"), &text("text")),
            "finish" => self.finish(&text("id")),
            "delete" => {
                self.vault.delete(&text("id")).map_err(|_| GONE.to_string())?;
                self.home()
            }
            _ => Err("Неизвестная команда.".into()),
        }
    }

    fn case(&self, id: &str) -> Result<Case, String> {
        self.vault.case(id).map_err(|_| GONE.to_string())
    }

    fn document(&self, id: &str) -> Result<(Package, Vec<Paragraph>), String> {
        let data = self.vault.document(id).map_err(|_| GONE.to_string())?;
        let package = Package::read(&data).map_err(|_| GONE.to_string())?;
        let paragraphs = package.paragraphs().map_err(|_| GONE.to_string())?;
        Ok((package, paragraphs))
    }

    fn update(&self, id: &str, case: &Case) -> Result<(), String> {
        self.vault.update(id, case).map_err(|_| NOT_SAVED.to_string())
    }

    fn home(&self) -> Answer {
        let list = self.vault.list().map_err(|_| GONE.to_string())?;
        let cases: Vec<Value> = list
            .into_iter()
            .map(|(id, c)| {
                let state = match (&c.finished, &c.masked) {
                    (Some(_), _) => "ready",
                    (None, Some(_)) => "waiting",
                    _ => "review",
                };
                json!({"id": id, "title": c.title, "created": c.created, "state": state, "masked": c.masked, "finished": c.finished})
            })
            .collect();
        Ok(json!({ "cases": cases }))
    }

    fn start(&self, step: &'static str, job: Job) -> Answer {
        let mut status = lock(&self.shared.status);
        if matches!(*status, Status::Working { .. }) {
            return Err("Подождите, программа ещё занята предыдущим документом.".into());
        }
        *status = Status::Working { step, page: 0, pages: 0 };
        drop(status);
        self.shared.cancel.store(false, Ordering::Relaxed);
        self.jobs.send(job).map_err(|_| NO_MODEL.to_string())?;
        Ok(Value::Null)
    }

    fn open(&self, path: &Path) -> Answer {
        let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match extension.as_str() {
            "docx" | "pdf" => self.start("reading", Job::Read(path.to_path_buf())),
            _ => Err(NOT_WORD.into()),
        }
    }

    fn status(&self) -> Value {
        match lock(&self.shared.status).clone() {
            Status::Idle => json!({"state": "idle"}),
            Status::Working { step, page, pages } => {
                json!({"state": "working", "step": step, "page": page, "pages": pages})
            }
            Status::Ready(id) => json!({"state": "ready", "id": id}),
            Status::Failed(message) => json!({"state": "failed", "message": message}),
        }
    }

    // ------------------------------------------------------------ проверка

    fn review(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        let (_, ps) = self.document(id)?;
        let r = &case.review;
        let mut paragraphs = Vec::new();
        for (i, p) in ps.iter().enumerate().filter(|(_, p)| !p.text.trim().is_empty()) {
            let doubts = r.doubts.iter().filter(|(n, _)| *n == i).map(|(_, d)| (d.clone(), None));
            let mut marks: Vec<(Range<usize>, Option<Kind>)> =
                r.findings[i].iter().map(|f| (f.range.clone(), Some(f.kind))).chain(doubts).collect();
            marks.sort_by_key(|(m, _)| m.start);
            let mut pieces = Vec::new();
            let mut pos = 0;
            for (m, kind) in marks.into_iter().filter(|(m, _)| m.end <= p.text.len()) {
                if m.start < pos {
                    continue;
                }
                if m.start > pos {
                    pieces.push(json!({"text": &p.text[pos..m.start]}));
                }
                pieces.push(json!({
                    "text": &p.text[m.clone()],
                    "from": utf16(&p.text, m.start),
                    "kind": kind.map_or("Doubt", name),
                }));
                pos = m.end;
            }
            if pos < p.text.len() {
                pieces.push(json!({"text": &p.text[pos..]}));
            }
            let unchecked = r.unchecked.iter().any(|u| u.contains(&i));
            paragraphs.push(json!({"i": i, "table": p.in_table, "unchecked": unchecked, "pieces": pieces}));
        }
        let undo = lock(&self.shared.history).iter().any(|(h, _)| h == id);
        Ok(json!({
            "id": id, "title": case.title, "paragraphs": paragraphs, "undo": undo,
            "doubts": r.doubts.len(), "unchecked": !r.unchecked.is_empty(), "seen": case.seen,
        }))
    }

    fn change(&self, id: &str, edit: impl FnOnce(&[Paragraph], &mut Review)) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let (_, ps) = self.document(id)?;
        let before = case.review.clone();
        edit(&ps, &mut case.review);
        if case.review != before {
            // Файл с моками больше не соответствует отметкам.
            case.masked = None;
            case.replacements.clear();
            self.update(id, &case)?;
            lock(&self.shared.history).push((id.to_string(), before));
        }
        self.review(id)
    }

    fn undo(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let last = {
            let mut history = lock(&self.shared.history);
            history.iter().rposition(|(h, _)| h == id).map(|n| history.remove(n).1)
        };
        if let Some(review) = last {
            let mut case = self.case(id)?;
            case.review = review;
            case.masked = None;
            case.replacements.clear();
            self.update(id, &case)?;
        }
        self.review(id)
    }

    fn save(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        if !case.review.unchecked.is_empty() {
            return Err(
                "Есть страницы, которые программа не смогла проверить. Прочитайте их и нажмите «Прочитано, всё в порядке».".into(),
            );
        }
        if !case.review.doubts.is_empty() {
            return Err("Сначала ответьте, что делать с отмеченными местами: скрыть или оставить.".into());
        }
        let (package, ps) = self.document(id)?;
        let seed = u64::from_str_radix(id, 16).unwrap_or(0);
        let h = hide::hide(&package, &ps, &case.review.findings, seed).map_err(|_| NOT_SAVED.to_string())?;
        if !h.leaks.is_empty() {
            let places: Vec<usize> = h.leaks.iter().copied().filter(|i| *i < ps.len()).collect();
            return Ok(json!({ "leaks": places, "hidden": h.leaks.contains(&usize::MAX) }));
        }
        case.lang = h.lang;
        case.replacements = h.replacements;
        // Сначала дело, потом файл: файл без дела было бы нечем вернуть.
        self.update(id, &case)?;
        let path = self.write("Документ для перевода", &h.file)?;
        case.masked = Some(path.clone());
        case.finished = None;
        self.update(id, &case)?;
        Ok(json!({"path": path, "lang": case.lang.code(), "count": case.replacements.len()}))
    }

    /// Пишет рядом с прошлыми файлами и никогда не затирает существующий.
    /// Файл с моками уходит посторонним, поэтому имя у него общее: в исходном бывают фамилии.
    fn write(&self, name: &str, data: &[u8]) -> Result<PathBuf, String> {
        use std::io::Write;
        std::fs::create_dir_all(&self.documents).map_err(|_| NOT_SAVED.to_string())?;
        for n in 1..1000 {
            let suffix = if n == 1 { String::new() } else { format!(" ({n})") };
            let path = self.documents.join(format!("{name}{suffix}.docx"));
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    file.write_all(data).and_then(|()| file.sync_all()).map_err(|_| NOT_SAVED.to_string())?;
                    return Ok(path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => break,
            }
        }
        Err(NOT_SAVED.into())
    }

    // ------------------------------------------------------------ возврат

    fn translated(&self, data: Vec<u8>, args: &Value) -> Answer {
        Package::read(&data).and_then(|p| p.paragraphs()).map_err(|_| NOT_WORD.to_string())?;
        self.start("matching", Job::Match { data, case: args["id"].as_str().map(str::to_string) })
    }

    fn spellings(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        let (to, list) = case.spellings.as_ref().ok_or(GONE)?;
        let rows: Vec<Value> = list
            .iter()
            .enumerate()
            .map(|(i, s)| json!({"index": i, "kind": name(s.kind), "original": s.original, "text": s.text, "check": s.check}))
            .collect();
        Ok(json!({"id": id, "title": case.title, "from": case.lang.code(), "to": to.code(), "rows": rows}))
    }

    fn spell(&self, id: &str, index: usize, text: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let (_, list) = case.spellings.as_mut().ok_or(GONE)?;
        if index >= list.len() || text.trim().is_empty() {
            return Err("Это поле нельзя оставить пустым.".into());
        }
        restore::correct(list, index, text.trim());
        self.update(id, &case)?;
        self.spellings(id)
    }

    fn finish(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let data = {
            let held = lock(&self.shared.translated);
            held.as_ref().filter(|(h, _)| h == id).map(|(_, d)| d.clone())
        };
        let data = data.ok_or("Выберите файл с переводом ещё раз.")?;
        let sent = Package::read(&data).map_err(|_| NOT_WORD.to_string())?;
        let (package, ps) = self.document(id)?;
        let (to, list) = case.spellings.clone().ok_or(GONE)?;
        let source = Source { package: &package, paragraphs: &ps, replacements: &case.replacements, lang: case.lang };
        let r = restore::restore(&source, &sent, to, &list).map_err(|_| NOT_SAVED.to_string())?;
        let path = {
            let base = case.title.rsplit_once('.').map_or(case.title.as_str(), |(b, _)| b);
            self.write(&format!("{base} — перевод"), &r.file)?
        };
        case.finished = Some(path.clone());
        self.update(id, &case)?;
        let missing: Vec<Value> = r
            .missing
            .iter()
            .map(|i| {
                let x = &case.replacements[*i];
                let text = list.iter().find(|s| s.kind == x.kind && s.original == x.original).map_or(&x.original, |s| &s.text);
                json!({"kind": name(x.kind), "text": text, "mock": x.mock, "near": near(&ps[x.paragraph].text, &x.range)})
            })
            .collect();
        Ok(
            json!({"path": path, "missing": missing, "leftovers": r.leftovers, "frame": r.mode == Mode::Frame, "count": case.replacements.len()}),
        )
    }
}

fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Person => "Person",
        Kind::Org => "Org",
        Kind::Address => "Address",
        Kind::City => "City",
        Kind::Position => "Position",
        Kind::Date => "Date",
        Kind::Amount => "Amount",
        Kind::Account => "Account",
        Kind::DocNumber => "DocNumber",
        Kind::Phone => "Phone",
        Kind::Email => "Email",
        Kind::Url => "Url",
        Kind::Number => "Number",
        Kind::Other => "Other",
    }
}

/// Несколько слов вокруг места, чтобы человек нашёл его в документе.
fn near(text: &str, range: &Range<usize>) -> String {
    let start = text[..range.start].char_indices().rev().nth(30).map_or(0, |(i, _)| i);
    let end = text[range.end..].char_indices().nth(30).map_or(text.len(), |(i, _)| range.end + i);
    text[start..end].to_string()
}

/// Окно считает позиции в единицах UTF-16, ядро — в байтах.
fn utf16(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

fn byte(text: &str, units: usize) -> Option<usize> {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        if n >= units {
            return Some(i);
        }
        n += c.len_utf16();
    }
    (n >= units).then_some(text.len())
}

fn unhide(ps: &[Paragraph], r: &mut Review, paragraph: usize, from: usize) {
    let Some(p) = ps.get(paragraph) else { return };
    let Some(at) = byte(&p.text, from) else { return };
    let Some(f) = r.findings[paragraph].iter().find(|f| f.range.start == at) else { return };
    let value = p.text[f.range.clone()].to_lowercase();
    for (p, list) in ps.iter().zip(&mut r.findings) {
        list.retain(|f| p.text[f.range.clone()].to_lowercase() != value);
    }
}

fn mark(ps: &[Paragraph], r: &mut Review, paragraph: usize, from: usize, to: usize) {
    let Some(p) = ps.get(paragraph) else { return };
    let (Some(from), Some(to)) = (byte(&p.text, from), byte(&p.text, to)) else { return };
    if from >= to {
        return;
    }
    // Выделено полслова — скрываем слово целиком.
    let solid = |c: char| c.is_alphanumeric();
    let start = p.text[..from].char_indices().rev().take_while(|(_, c)| solid(*c)).last().map_or(from, |(i, _)| i);
    let start = if p.text[from..].starts_with(solid) { start } else { from };
    let tail: usize = p.text[to..].chars().take_while(|c| solid(*c)).map(char::len_utf8).sum();
    let end = if p.text[..to].ends_with(solid) { to + tail } else { to };
    let value = p.text[start..end].trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '«' | '»' | '+'));
    if value.is_empty() {
        return;
    }
    let capital = |w: &Range<usize>| value[w.clone()].starts_with(char::is_uppercase);
    let kind = match (value.chars().any(|c| c.is_ascii_digit()), words(value)) {
        (true, w) if w.is_empty() => Kind::Number,
        (true, _) => Kind::DocNumber,
        (false, w) if w.len() >= 2 && w.iter().all(capital) => Kind::Person,
        _ => Kind::Other,
    };
    for (i, p) in ps.iter().enumerate() {
        for range in locate(&p.text, value) {
            let list = &mut r.findings[i];
            // Новая отметка поглощает те, что внутри; чужая большая остаётся.
            if let Some(f) = list.iter_mut().find(|f| f.range.start <= range.start && range.end <= f.range.end) {
                // Имя внутри номера («48/Ромашкин-7»): мок номера сохранил бы буквы, поэтому меняем тип.
                // Почта, ссылки, должности и слова меняются целиком, их трогать нельзя.
                let coded = matches!(f.kind, Kind::DocNumber | Kind::Account | Kind::Number | Kind::Phone);
                if coded && value.chars().any(char::is_alphabetic) {
                    f.kind = Kind::Other;
                }
                continue;
            }
            let mut whole = range.clone();
            let mut kind = kind;
            for f in list.iter().filter(|f| overlaps(&f.range, &range)) {
                // Моки номеров и дат берегут буквы, поэтому их тип не наследуем: в выделенном может быть имя.
                if kind == Kind::Other && matches!(f.kind, Kind::Person | Kind::Org | Kind::City | Kind::Address) {
                    kind = f.kind;
                }
                whole = whole.start.min(f.range.start)..whole.end.max(f.range.end);
            }
            list.retain(|f| !overlaps(&f.range, &whole));
            list.push(Finding { range: whole.clone(), kind });
            list.sort_by_key(|f| f.range.start);
            r.doubts.retain(|(n, d)| *n != i || !overlaps(d, &whole));
        }
    }
    // Те же слова в других падежах: скрывать ли их, спросим.
    let stems: BTreeSet<String> = words(value)
        .into_iter()
        .map(|w| &value[w])
        .filter(|w| is_capitalised(w) && w.chars().count() >= 4)
        .map(stem)
        .collect();
    for (i, p) in ps.iter().enumerate() {
        for w in words(&p.text) {
            let word = &p.text[w.clone()];
            let taken = r.findings[i].iter().any(|f| overlaps(&f.range, &w))
                || r.doubts.iter().any(|(n, d)| *n == i && overlaps(d, &w));
            if is_capitalised(word) && stems.contains(&stem(word)) && !taken {
                r.doubts.push((i, w));
            }
        }
    }
    r.doubts.sort_by_key(|(i, d)| (*i, d.start));
}

fn keep(ps: &[Paragraph], r: &mut Review, paragraph: usize, from: usize) {
    let Some(at) = ps.get(paragraph).and_then(|p| byte(&p.text, from)) else { return };
    let Some((_, d)) = r.doubts.iter().find(|(n, d)| *n == paragraph && d.start == at) else { return };
    let value = ps[paragraph].text[d.clone()].to_lowercase();
    r.doubts.retain(|(n, d)| ps[*n].text[d.clone()].to_lowercase() != value);
}

/// Готовая просьба для ChatGPT или Claude. Чем точнее сохранена структура, тем лучше вернётся вид.
fn request(to: &str) -> String {
    let language = match Lang::from_code(to) {
        Some(Lang::Be) => "белорусский",
        Some(Lang::Ru) => "русский",
        Some(Lang::Uk) => "украинский",
        Some(Lang::En) => "английский",
        _ => "итальянский",
    };
    format!(
        "Переведи приложенный документ Word на {language} язык. Это юридический документ, перевод должен быть точным и полным.\n\n\
         Верни готовый файл .docx. Не создавай документ заново: открой мой файл и замени в нём текст переводом, абзац за абзацем.\n\
         — Сохрани все абзацы и таблицы в том же порядке. Не объединяй, не разделяй и не пропускай их.\n\
         — Не добавляй заголовков, примечаний и пояснений.\n\
         — Имена, названия, номера, даты и суммы перенеси точно. Не исправляй их, даже если они кажутся странными или итог не сходится.\n\
         — Имена и названия пиши одинаково во всём документе."
    )
}

// ------------------------------------------------------------ работа с моделью

struct Worker {
    pdfium: PathBuf,
    vault: Arc<Vault>,
    shared: Arc<Shared>,
    wake: Wake,
    mind: Option<Box<dyn Mind>>,
}

/// Останавливает разметку, когда человек нажал «Отменить».
struct Cancellable<'a> {
    mind: &'a mut (dyn Mind + 'static),
    cancel: &'a AtomicBool,
}

impl Finder for Cancellable<'_> {
    fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
        if self.cancel.load(Ordering::Relaxed) { Err(FindError::Unavailable) } else { self.mind.find(page) }
    }
}

impl Worker {
    fn run(mut self, queue: &mpsc::Receiver<Job>) {
        loop {
            let job = match queue.recv_timeout(IDLE) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => {
                    self.mind = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Сбой на одном документе не должен останавливать программу.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job {
                Job::Read(path) => self.read(&path),
                Job::Match { data, case } => self.find_case(data, case),
            }));
            let cancelled = self.shared.cancel.swap(false, Ordering::Relaxed);
            *lock(&self.shared.status) = match result {
                _ if cancelled => Status::Idle,
                Ok(Ok(id)) => Status::Ready(id),
                Ok(Err(message)) => Status::Failed(message),
                Err(_) => Status::Failed(
                    "С этим документом программа не справилась. Он не изменён. Попробуйте сохранить его в Word заново."
                        .into(),
                ),
            };
        }
    }

    fn step(&self, step: &'static str, page: usize, pages: usize) {
        *lock(&self.shared.status) = Status::Working { step, page, pages };
    }

    fn awake(&mut self) -> Result<(), String> {
        if self.mind.is_none() {
            self.step("waking", 0, 0);
            self.mind = Some((self.wake)().map_err(|_| NO_MODEL.to_string())?);
        }
        Ok(())
    }

    fn read(&mut self, path: &Path) -> Result<String, String> {
        let data = std::fs::read(path).map_err(|_| {
            "Файл не открывается. Если он открыт в Word, закройте его и попробуйте ещё раз.".to_string()
        })?;
        // PDF сразу становится документом Word, дальше путь один и тот же.
        let pdf = data.starts_with(b"%PDF") || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let (data, seen) = if pdf { self.convert_pdf(&data)? } else { (data, vec![]) };
        let ps = Package::read(&data).and_then(|p| p.paragraphs()).map_err(|_| NOT_WORD.to_string())?;
        if ps.iter().all(|p| p.text.trim().is_empty()) {
            return Err("В этом документе нет текста. Возможно, внутри только картинка. Сохраните документ как PDF и откройте его.".into());
        }
        self.awake()?;
        let shared = Arc::clone(&self.shared);
        let mind = self.mind.as_deref_mut().ok_or(NO_MODEL)?;
        let mut finder = Cancellable { mind, cancel: &shared.cancel };
        let d = detect::detect(&ps, &mut finder, |page, pages| {
            *lock(&shared.status) = Status::Working { step: "reading", page, pages };
        });
        if shared.cancel.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        let all = detect::pages(&ps).len();
        if all > 0 && d.unchecked_pages.len() == all {
            // Ни одной страницы: скорее всего, модель упала. В следующий раз запустим заново.
            self.mind = None;
        }
        let whole = ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let case = Case {
            created: now,
            title: path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            lang: Lang::detect(&whole),
            review: Review { findings: d.findings, doubts: d.doubts, unchecked: d.unchecked_pages },
            seen,
            replacements: vec![],
            spellings: None,
            masked: None,
            finished: None,
        };
        self.vault.add(&case, &data).map_err(|_| NOT_SAVED.to_string())
    }

    /// Документ Word и номера страниц, прочитанных с картинки.
    fn convert_pdf(&self, data: &[u8]) -> Result<(Vec<u8>, Vec<usize>), String> {
        let mut eyes = None;
        let mut blurred = false;
        let see = |picture: &ocr::Picture, page: &mut pdf::Page| {
            // Распознавание загружаем, только если встретился скан.
            let eyes = eyes.get_or_insert_with(|| Eyes::open(self.pdfium.parent().unwrap_or(Path::new(""))));
            if let Some(sure) = eyes.as_mut().and_then(|e| e.read(picture, page)) {
                blurred |= !page.glyphs.is_empty() && sure < ocr::CLEAR;
            }
        };
        let pages = pdf::read(&self.pdfium, data, see, |page, pages| {
            self.step("reading", page, pages);
            !self.shared.cancel.load(Ordering::Relaxed)
        })
        .map_err(|e| match e {
            PdfError::Password => "Этот PDF закрыт паролем. Откройте его, сохраните без пароля и выберите снова.",
            PdfError::TooLarge => "Этот PDF слишком большой. Разделите его на части и откройте их по одной.",
            PdfError::NotPdf => "Этот файл не открывается как PDF. Возможно, он повреждён.",
            PdfError::NoLibrary => "В программе не хватает файла для чтения PDF. Установите «Ширму» заново.",
        })?;
        if self.shared.cancel.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        // Нечитаемую страницу не пропускаем молча: на ней могут быть имена.
        let bad: Vec<String> = pages
            .iter()
            .enumerate()
            .filter(|(_, p)| matches!(p.quality, Quality::Scan | Quality::Broken))
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        if !bad.is_empty() {
            let shown =
                if bad.len() > 12 { format!("{} и другие", bad[..12].join(", ")) } else { bad.join(", ") };
            return Err(format!(
                "Эти страницы не получилось прочитать: {shown}. Установите «Ширму» заново или попробуйте другой скан."
            ));
        }
        if blurred && pages.iter().all(|p| p.quality == Quality::Seen) && pages.iter().all(|p| p.glyphs.len() < 20) {
            return Err(
                "На этом скане почти ничего не разобрать. Отсканируйте документ ещё раз, крупнее и ровнее.".into()
            );
        }
        let seen = pages.iter().enumerate().filter(|(_, p)| p.quality == Quality::Seen).map(|(i, _)| i + 1).collect();
        Ok((layout::document(&pages).write().map_err(|_| NOT_SAVED.to_string())?, seen))
    }

    /// Узнаёт, от какого документа этот перевод, и готовит таблицу написаний.
    fn find_case(&mut self, data: Vec<u8>, chosen: Option<String>) -> Result<String, String> {
        let sent = Package::read(&data).map_err(|_| NOT_WORD.to_string())?;
        let to = restore::translation_language(&sent).map_err(|_| NOT_WORD.to_string())?;
        let mut best: Option<(f32, String, Case)> = None;
        for (id, case) in self.vault.list().map_err(|_| GONE.to_string())? {
            if case.replacements.is_empty() || chosen.as_ref().is_some_and(|c| *c != id) {
                continue;
            }
            let source = Source { package: &sent, paragraphs: &[], replacements: &case.replacements, lang: case.lang };
            let score = restore::likeness(&source, &sent).unwrap_or(0.0);
            if best.as_ref().is_none_or(|(b, ..)| score > *b) {
                best = Some((score, id, case));
            }
        }
        let Some((_, id, case)) = best.filter(|(score, ..)| *score >= 0.3) else {
            return Err(
                "Этот перевод не похож ни на один из ваших документов. Проверьте, тот ли файл вы выбрали.".into()
            );
        };
        let known: BTreeSet<(Kind, String)> = case.replacements.iter().map(|r| (r.kind, r.original.clone())).collect();
        let same = case
            .spellings
            .as_ref()
            .is_some_and(|(l, list)| *l == to && list.iter().all(|s| known.contains(&(s.kind, s.original.clone()))));
        // Человек уже правил таблицу для этого языка: его правки не теряем.
        if !same {
            let phrases = case.replacements.iter().any(|r| {
                r.kind == Kind::Position
                    || !r.original.chars().any(|c| c.is_ascii_digit())
                        && matches!(r.kind, Kind::Date | Kind::Amount | Kind::Number)
            });
            let list = if phrases && case.lang != to && self.awake().is_ok() {
                self.step("matching", 0, 0);
                let mind = self.mind.as_deref_mut().ok_or(NO_MODEL)?;
                restore::spellings(&case.replacements, case.lang, to, &mut Through(mind))
            } else {
                restore::spellings(&case.replacements, case.lang, to, &mut restore::NoPhrases)
            };
            let _guard = lock(&self.shared.edit);
            let mut fresh = self.vault.case(&id).map_err(|_| GONE.to_string())?;
            if fresh.replacements != case.replacements {
                return Err(
                    "Пока программа работала, отметки в документе изменились. Сохраните его и переведите заново."
                        .into(),
                );
            }
            fresh.spellings = Some((to, list));
            self.vault.update(&id, &fresh).map_err(|_| NOT_SAVED.to_string())?;
        }
        *lock(&self.shared.translated) = Some((id.clone(), data));
        Ok(id)
    }
}

struct Through<'a>(&'a mut (dyn Mind + 'static));
impl Phrases for Through<'_> {
    fn translate(&mut self, text: &str, from: Lang, to: Lang) -> Option<String> {
        self.0.translate(text, from, to)
    }
}

/// Запуск настоящей модели: сначала на видеокарте, если не вышло — на процессоре.
pub fn wake(binary: PathBuf, model: PathBuf, device: Option<String>) -> Wake {
    Box::new(move || {
        let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, 8));
        let start = |gpu: bool| {
            let device = if gpu { device.as_deref() } else { Some("none") };
            Server::start(&Options { binary: &binary, model: &model, device, gpu, threads })
        };
        let server = start(true).or_else(|_| start(false))?;
        Ok(Box::new(server) as Box<dyn Mind>)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl Finder for Fake {
        fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
            let known = [(Kind::Person, "Зуев Игорь Павлович"), (Kind::City, "Минск"), (Kind::Position, "нотариус")];
            Ok(known.iter().filter(|(_, t)| page.contains(t)).map(|(k, t)| (*k, t.to_string())).collect())
        }
    }
    impl Phrases for Fake {
        fn translate(&mut self, text: &str, _: Lang, _: Lang) -> Option<String> {
            (text == "нотариус").then(|| "notaio".to_string())
        }
    }

    struct Table {
        desk: Desk,
        dir: PathBuf,
    }
    impl Drop for Table {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn table(name: &str) -> Table {
        let dir = std::env::temp_dir().join(format!("shirma-desk-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let desk =
            Desk::new(&dir.join("data"), &dir.join("Ширма"), Path::new("нет.so"), Box::new(|| Ok(Box::new(Fake))))
                .unwrap();
        Table { desk, dir }
    }

    impl Table {
        fn ok(&self, command: &str, args: Value) -> Value {
            self.desk.call(command, &args).unwrap_or_else(|e| panic!("{command}: {e}"))
        }
        fn wait(&self) -> Value {
            for _ in 0..500 {
                let s = self.ok("status", json!({}));
                if s["state"] != "working" {
                    return s;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("долго");
        }
        fn open(&self, lines: &[&str]) -> String {
            let path = self.dir.join("договор.docx");
            std::fs::write(&path, Package::plain(lines).write().unwrap()).unwrap();
            self.ok("open", json!({ "path": path }));
            self.wait()["id"].as_str().expect("документ разобран").to_string()
        }
    }

    fn lines(path: &Value) -> Vec<String> {
        let data = std::fs::read(path.as_str().unwrap()).unwrap();
        Package::read(&data).unwrap().paragraphs().unwrap().into_iter().map(|p| p.text).collect()
    }

    fn pieces(review: &Value, kind: &str) -> Vec<(u64, u64, String)> {
        let mut out = vec![];
        for p in review["paragraphs"].as_array().unwrap() {
            for x in p["pieces"].as_array().unwrap().iter().filter(|x| x["kind"] == kind) {
                out.push((p["i"].as_u64().unwrap(), x["from"].as_u64().unwrap(), x["text"].as_str().unwrap().into()));
            }
        }
        out
    }

    const DOC: [&str; 3] = [
        "Город Минск, 14.03.2024",
        "😀 Продавец Зуев Игорь Павлович и фирма Ромашка заключили договор",
        "Удостоверил нотариус, цена 187 500 рублей",
    ];

    #[test]
    fn the_whole_way_from_document_to_finished_translation() {
        let t = table("way");
        let id = t.open(&DOC);
        let review = t.ok("review", json!({ "id": id }));
        assert_eq!(pieces(&review, "Person"), [(1, 12, "Зуев Игорь Павлович".to_string())], "позиции в UTF-16");
        let doubt = pieces(&review, "Doubt");
        assert_eq!(doubt.len(), 1);
        assert!(t.desk.call("save", &json!({ "id": id })).is_err(), "сомнения не разобраны");
        let (p, from, text) = &doubt[0];
        let to = from + text.encode_utf16().count() as u64;
        t.ok("hide", json!({"id": id, "paragraph": p, "from": from, "to": to}));
        let saved = t.ok("save", json!({ "id": id }));
        let masked = lines(&saved["path"]);
        assert!(!saved["path"].as_str().unwrap().contains("договор"), "имя исходного файла не раскрываем");
        for secret in ["Минск", "Зуев", "Ромашка", "187 500", "14.03.2024"] {
            assert!(!masked.concat().contains(secret), "{secret}: {masked:?}");
        }
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "waiting");

        // «Перевод»: обычные слова по-итальянски, моки как есть.
        let sent: Vec<String> = masked
            .iter()
            .map(|l| {
                l.replace("Город", "Città di").replace("Продавец", "Il venditore").replace("и фирма", "e la ditta")
            })
            .map(|l| l.replace("заключили договор", "hanno stipulato il contratto della vendita"))
            .map(|l| {
                l.replace("Удостоверил", "Autenticato dal")
                    .replace("цена", "prezzo della casa")
                    .replace("рублей", "rubli")
            })
            .collect();
        t.ok("pasted", json!({ "text": sent.join("\n\n") }));
        let s = t.wait();
        assert_eq!(s["id"], id.as_str(), "{s}");
        let table = t.ok("spellings", json!({ "id": id }));
        assert_eq!(table["to"], "it");
        let rows = table["rows"].as_array().unwrap();
        assert!(rows.iter().any(|r| r["original"] == "нотариус" && r["text"] == "notaio"));
        let person = rows.iter().find(|r| r["kind"] == "Person").unwrap();
        t.ok("spell", json!({"id": id, "index": person["index"], "text": "Zuyeu Ihar Paulavich"}));
        let done = t.ok("finish", json!({ "id": id }));
        let out = lines(&done["path"]);
        assert_eq!(out[0], "Città di Minsk, 14.03.2024", "{done}");
        assert!(out[1].contains("Il venditore Zuyeu Ihar Paulavich e la ditta"), "{out:?}");
        assert!(out[2].contains("187 500 rubli"), "{out:?}");
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "ready");
        // Повторное сохранение не затирает прошлый файл.
        assert_ne!(t.ok("finish", json!({ "id": id }))["path"], done["path"]);
    }

    #[test]
    fn marks_change_everywhere_and_can_be_undone() {
        let t = table("marks");
        let id = t.open(&["Город Минск", "снова Минск и Борисов", "ещё Борисов"]);
        let r = t.ok("show", json!({"id": id, "paragraph": 0, "from": 6}));
        assert!(pieces(&r, "City").is_empty(), "сняли в одном месте — сняли везде");
        let r = t.ok("undo", json!({ "id": id }));
        assert_eq!((pieces(&r, "City").len(), &r["undo"]), (2, &json!(false)));
        // Выделено полслова.
        let r = t.ok("hide", json!({"id": id, "paragraph": 2, "from": 6, "to": 8}));
        assert_eq!(pieces(&r, "Other").iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["Борисов", "Борисов"]);
        assert_eq!(r["doubts"], 0);
        let id = t.open(&["фирма Ромашка", "для Ромашки"]);
        let r = t.ok("hide", json!({"id": id, "paragraph": 0, "from": 6, "to": 13}));
        assert_eq!(pieces(&r, "Doubt").iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["Ромашки"], "другой падеж");
        let id = t.open(&["почта zuev@romashka.by"]);
        t.ok("hide", json!({"id": id, "paragraph": 0, "from": 6, "to": 10}));
        t.ok("keep_all", json!({ "id": id }));
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]).concat();
        assert!(!out.contains("zuev") && !out.contains("romashka") && out.contains('@'), "{out}");
        let id = t.open(&["договор № 48/Ромашкин-7 и прочее"]);
        t.ok("hide", json!({"id": id, "paragraph": 0, "from": 13, "to": 21}));
        let review = t.desk.case(&id).unwrap().review;
        assert!(review.findings[0].iter().all(|f| f.kind != Kind::DocNumber), "{review:?}");
        t.ok("keep_all", json!({ "id": id }));
        assert!(!lines(&t.ok("save", json!({ "id": id }))["path"]).concat().contains("Ромашкин"));
        for (p, a, b) in [(99, 0, 5), (0, 5, 5), (0, 900, 901)] {
            t.ok("hide", json!({"id": id, "paragraph": p, "from": a, "to": b}));
        }
    }

    #[test]
    fn mistakes_are_explained_in_plain_words() {
        let t = table("mistakes");
        let bad = t.dir.join("x.docx");
        std::fs::write(&bad, b"not a zip").unwrap();
        t.ok("open", json!({ "path": bad }));
        assert!(t.wait()["message"].as_str().unwrap().contains("Word"));
        let pdf = t.dir.join("x.pdf");
        std::fs::write(&pdf, b"%PDF-1.7").unwrap();
        t.ok("open", json!({ "path": pdf }));
        assert!(t.wait()["message"].as_str().unwrap().contains("PDF"));
        t.open(&DOC);
        t.ok("pasted", json!({"text": "Совсем другой текст"}));
        assert!(t.wait()["message"].as_str().unwrap().contains("не похож"));
        assert!(t.desk.call("review", &json!({"id": "../../x"})).is_err());
    }
}
