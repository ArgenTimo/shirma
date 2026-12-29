//! The whole user journey without a window: commands in, ready-to-show data out.
//!
//! The window decides nothing itself, so tests cover the whole journey.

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
use crate::texts;
use crate::vault::{Case, Review, Vault};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A message for a person: what happened and what to do.
type Answer = Result<Value, String>;

/// The model: finds data and translates short words such as job titles.
pub trait Mind: Finder + Phrases + Send {}
impl<T: Finder + Phrases + Send> Mind for T {}
/// Starts the model. `true` means without the graphics card, which is slower but depends on no driver.
pub type Wake = Box<dyn Fn(&Arc<AtomicBool>, bool) -> Result<Box<dyn Mind>, FindError> + Send>;

/// How long an idle model stays in memory.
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
    cancel: Arc<AtomicBool>,
    /// A case is read, changed and written under this lock; otherwise a late write would bring old marks back.
    edit: Mutex<()>,
    /// Edits that can be undone, and a translation waiting for review.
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

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    pub fn new(data: &Path, documents: &Path, pdfium: &Path, wake: Wake) -> Result<Self, String> {
        let vault = Arc::new(Vault::open(data).map_err(|e| texts::no_folder(&e.to_string()))?);
        let shared = Arc::new(Shared::default());
        let (jobs, queue) = mpsc::channel();
        let worker = Worker {
            vault: Arc::clone(&vault),
            shared: Arc::clone(&shared),
            pdfium: pdfium.to_path_buf(),
            wake,
            mind: None,
        };
        // One permanent thread: the model is tied to the thread that started it.
        std::thread::Builder::new()
            .name("shirma-worker".into())
            .spawn(move || worker.run(&queue))
            .map_err(|_| texts::NO_MEMORY.to_string())?;
        Ok(Self { vault, documents: documents.to_path_buf(), jobs, shared })
    }

    /// The only entry point for the window.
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
            "hide_all" => self.change(&text("id"), hide_all),
            "keep_all" => self.change(&text("id"), |ps, r| {
                for x in std::mem::take(&mut r.doubts) {
                    allow(ps, r, &x);
                }
            }),
            "checked" => self.change(&text("id"), |_, r| r.unchecked.clear()),
            "undo" => self.undo(&text("id")),
            "save" => self.save(&text("id")),
            "request" => Ok(json!(texts::request(&text("to")))),
            "translated" => {
                let data = std::fs::read(text("path")).map_err(|_| texts::LOCKED.to_string())?;
                self.translated(data, args)
            }
            "pasted" => {
                let pasted = text("text");
                if pasted.trim().is_empty() {
                    return Err(texts::EMPTY_PASTE.into());
                }
                let lines: Vec<&str> = pasted.lines().filter(|l| !l.trim().is_empty()).collect();
                let data = Package::plain(&lines).write().map_err(|_| texts::NOT_SAVED.to_string())?;
                self.translated(data, args)
            }
            "spellings" => self.spellings(&text("id")),
            "spell" => self.spell(&text("id"), number("index"), &text("text")),
            "finish" => self.finish(&text("id")),
            "delete" => {
                self.vault.delete(&text("id")).map_err(|_| texts::GONE.to_string())?;
                self.home()
            }
            _ => Err(texts::UNKNOWN_COMMAND.into()),
        }
    }

    fn case(&self, id: &str) -> Result<Case, String> {
        self.vault.case(id).map_err(|_| texts::GONE.to_string())
    }

    fn document(&self, id: &str) -> Result<(Package, Vec<Paragraph>), String> {
        let data = self.vault.document(id).map_err(|_| texts::GONE.to_string())?;
        let package = Package::read(&data).map_err(|_| texts::GONE.to_string())?;
        let paragraphs = package.paragraphs().map_err(|_| texts::GONE.to_string())?;
        Ok((package, paragraphs))
    }

    fn update(&self, id: &str, case: &Case) -> Result<(), String> {
        self.vault.update(id, case).map_err(|_| texts::NOT_SAVED.to_string())
    }

    fn home(&self) -> Answer {
        let list = self.vault.list().map_err(|_| texts::GONE.to_string())?;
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
            return Err(texts::BUSY.into());
        }
        *status = Status::Working { step, page: 0, pages: 0 };
        drop(status);
        self.shared.cancel.store(false, Ordering::Relaxed);
        self.jobs.send(job).map_err(|_| texts::NO_MODEL.to_string())?;
        Ok(Value::Null)
    }

    fn open(&self, path: &Path) -> Answer {
        let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match extension.as_str() {
            "docx" | "pdf" => self.start("reading", Job::Read(path.to_path_buf())),
            _ => Err(texts::NOT_WORD.into()),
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

    // ------------------------------------------------------------ review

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
            // The file with mocks no longer matches the marks.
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
            return Err(texts::UNCHECKED_LEFT.into());
        }
        if !case.review.doubts.is_empty() {
            return Err(texts::DOUBTS_LEFT.into());
        }
        let (package, ps) = self.document(id)?;
        let seed = u64::from_str_radix(id, 16).unwrap_or(0);
        let h = hide::hide_allowing(&package, &ps, &case.review.findings, seed, &case.review.allowed)
            .map_err(|_| texts::NOT_SAVED.to_string())?;
        if !h.leaks.is_empty() {
            let places: Vec<usize> = h.leaks.iter().copied().filter(|i| *i < ps.len()).collect();
            // Point at the very words and ask: hidden data repeats there, but it may be an ordinary word.
            let asked = hide::exposed(&ps, &case.review.findings, &case.review.allowed);
            case.review.doubts.extend(asked.iter().cloned());
            case.review.warned.clone_from(&asked);
            self.update(id, &case)?;
            return Ok(json!({ "leaks": places, "asked": asked.len(), "hidden": h.leaks.contains(&usize::MAX) }));
        }
        case.lang = h.lang;
        case.replacements = h.replacements;
        // The case first, then the file: a file without a case could never be restored.
        self.update(id, &case)?;
        let path = self.write(texts::MASKED_NAME, &h.file)?;
        case.masked = Some(path.clone());
        case.finished = None;
        self.update(id, &case)?;
        Ok(json!({"path": path, "lang": case.lang.code(), "count": case.replacements.len()}))
    }

    /// Writes next to earlier files and never overwrites an existing one.
    /// The file with mocks goes to outsiders, so its name is generic: the original one may contain surnames.
    fn write(&self, name: &str, data: &[u8]) -> Result<PathBuf, String> {
        use std::io::Write;
        std::fs::create_dir_all(&self.documents).map_err(|_| texts::NOT_SAVED.to_string())?;
        for n in 1..1000 {
            let suffix = if n == 1 { String::new() } else { format!(" ({n})") };
            let path = self.documents.join(format!("{name}{suffix}.docx"));
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    file.write_all(data).and_then(|()| file.sync_all()).map_err(|_| texts::NOT_SAVED.to_string())?;
                    return Ok(path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => break,
            }
        }
        Err(texts::NOT_SAVED.into())
    }

    // ------------------------------------------------------------ restore

    fn translated(&self, data: Vec<u8>, args: &Value) -> Answer {
        Package::read(&data).and_then(|p| p.paragraphs()).map_err(|_| texts::NOT_WORD.to_string())?;
        self.start("matching", Job::Match { data, case: args["id"].as_str().map(str::to_string) })
    }

    fn spellings(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        let (to, list) = case.spellings.as_ref().ok_or(texts::GONE)?;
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
        let (_, list) = case.spellings.as_mut().ok_or(texts::GONE)?;
        if index >= list.len() || text.trim().is_empty() {
            return Err(texts::EMPTY_FIELD.into());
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
        let data = data.ok_or(texts::PICK_AGAIN)?;
        let sent = Package::read(&data).map_err(|_| texts::NOT_WORD.to_string())?;
        let (package, ps) = self.document(id)?;
        let (to, list) = case.spellings.clone().ok_or(texts::GONE)?;
        let source = Source { package: &package, paragraphs: &ps, replacements: &case.replacements, lang: case.lang };
        let r = restore::restore(&source, &sent, to, &list).map_err(|_| texts::NOT_SAVED.to_string())?;
        let path = {
            let base = case.title.rsplit_once('.').map_or(case.title.as_str(), |(b, _)| b);
            self.write(&texts::translated_name(base), &r.file)?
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

/// A few words around the place, so a person can find it in the document.
fn near(text: &str, range: &Range<usize>) -> String {
    let start = text[..range.start].char_indices().rev().nth(30).map_or(0, |(i, _)| i);
    let end = text[range.end..].char_indices().nth(30).map_or(text.len(), |(i, _)| range.end + i);
    text[start..end].to_string()
}

/// The window counts positions in UTF-16 units, the core in bytes.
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
    // Half a word is selected: hide the whole word.
    let solid = |c: char| c.is_alphanumeric();
    let start = p.text[..from].char_indices().rev().take_while(|(_, c)| solid(*c)).last().map_or(from, |(i, _)| i);
    let start = if p.text[from..].starts_with(solid) { start } else { from };
    let tail: usize = p.text[to..].chars().take_while(|c| solid(*c)).map(char::len_utf8).sum();
    let end = if p.text[..to].ends_with(solid) { to + tail } else { to };
    let value = p.text[start..end].trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '«' | '»' | '+'));
    if value.is_empty() {
        return;
    }
    // The person has changed their mind about words left visible earlier.
    let forms = hide::forms(value);
    r.allowed.retain(|a| !forms.contains(a));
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
            // A new mark absorbs the ones inside it; a larger existing one stays.
            if let Some(f) = list.iter_mut().find(|f| f.range.start <= range.start && range.end <= f.range.end) {
                // A name inside a number («48/Ромашкин-7»): a number mock would keep the letters, so change the kind.
                // Emails, links, job titles and words are replaced whole; leave them alone.
                let coded = matches!(f.kind, Kind::DocNumber | Kind::Account | Kind::Number | Kind::Phone);
                if coded && value.chars().any(char::is_alphabetic) {
                    f.kind = Kind::Other;
                }
                continue;
            }
            let mut whole = range.clone();
            let mut kind = kind;
            for f in list.iter().filter(|f| overlaps(&f.range, &range)) {
                // Mocks of numbers and dates keep letters, so their kind is not inherited: the selection may hold a name.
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
    // The same words in other grammatical cases: ask whether to hide them.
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

/// Hides every place in doubt. Hiding a word may raise doubts about its other forms: they are hidden too.
fn hide_all(ps: &[Paragraph], r: &mut Review) {
    let mut asked = r.doubts.clone();
    while let Some((i, d)) = r.doubts.first().cloned() {
        let text = &ps[i].text;
        asked.push((i, d.clone()));
        mark(ps, r, i, utf16(text, d.start), utf16(text, d.end));
        // Already inside a hidden place: nothing is left to ask about.
        r.doubts.retain(|x| *x != (i, d.clone()));
    }
    // Marking drops a doubt that it touches only partly. Whatever was asked about must be hidden to the last letter.
    for (i, d) in asked {
        let list = &mut r.findings[i];
        let covered = |at: usize| list.iter().any(|f| f.range.contains(&at));
        if ps[i].text[d.clone()].char_indices().all(|(n, c)| !c.is_alphanumeric() || covered(d.start + n)) {
            continue;
        }
        let touching = list.iter().filter(|f| overlaps(&f.range, &d));
        let whole = touching.fold(d.clone(), |w, f| w.start.min(f.range.start)..w.end.max(f.range.end));
        list.retain(|f| !overlaps(&f.range, &whole));
        list.push(Finding { range: whole, kind: Kind::Other });
        list.sort_by_key(|f| f.range.start);
    }
}

/// An ordinary doubt left as it is does not switch off the last check: only an answer to its own warning does.
fn allow(ps: &[Paragraph], r: &mut Review, x: &(usize, Range<usize>)) {
    if r.warned.contains(x) {
        r.allowed.extend(hide::forms(&ps[x.0].text[x.1.clone()]));
    }
}

fn keep(ps: &[Paragraph], r: &mut Review, paragraph: usize, from: usize) {
    let Some(at) = ps.get(paragraph).and_then(|p| byte(&p.text, from)) else { return };
    let Some(x) = r.doubts.iter().find(|(n, d)| *n == paragraph && d.start == at).cloned() else { return };
    let value = ps[paragraph].text[x.1.clone()].to_lowercase();
    allow(ps, r, &x);
    r.doubts.retain(|(n, d)| ps[*n].text[d.clone()].to_lowercase() != value);
}

// ------------------------------------------------------------ working with the model

struct Worker {
    pdfium: PathBuf,
    vault: Arc<Vault>,
    shared: Arc<Shared>,
    wake: Wake,
    mind: Option<Box<dyn Mind>>,
}

/// Stops detection once the person presses Cancel, and starts the model afresh if it has crashed.
struct Steady<'a> {
    mind: &'a mut Option<Box<dyn Mind>>,
    wake: &'a Wake,
    cancel: &'a Arc<AtomicBool>,
    restarts: u8,
}

impl Finder for Steady<'_> {
    fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(FindError::Unavailable);
            }
            let found = self.mind.as_deref_mut().map_or(Err(FindError::Unavailable), |m| m.find(page));
            let crashed = matches!(found, Err(FindError::Unavailable)) && !self.cancel.load(Ordering::Relaxed);
            if !crashed || self.restarts == 0 {
                return found;
            }
            self.restarts -= 1;
            *self.mind = None;
            *self.mind = Some((self.wake)(self.cancel, self.restarts == 0)?);
        }
    }
}

/// A PDF turned into a Word document.
struct Converted {
    file: Vec<u8>,
    /// Numbers of pages read from pictures.
    seen: Vec<usize>,
    /// Paragraphs of the pages that were read poorly.
    unclear: Vec<Range<usize>>,
}

/// Which paragraphs came from this page. Letters keep their order, so counting them is enough. `added` is
/// an upper bound of what the layout put in by itself (blanks, picture marks, turned text); what it dropped
/// (page numbers, headers, hyphens) follows from the totals. The range is wide enough for both.
fn paragraphs_of(page: usize, letters: &[usize], paragraphs: &[usize], added: usize) -> Range<usize> {
    const MARGIN: usize = 100;
    let (read, written) = (letters.iter().sum::<usize>(), paragraphs.iter().sum::<usize>());
    let dropped = (read + added).saturating_sub(written);
    let start: usize = letters[..page].iter().sum();
    let (from, to) = (start.saturating_sub(dropped + MARGIN), start + letters[page] + added + MARGIN);
    let mut end = 0;
    let mut range = paragraphs.len()..0;
    for (i, n) in paragraphs.iter().enumerate() {
        let begin = end;
        end += n;
        if end >= from && begin <= to {
            range = range.start.min(i)..i + 1;
        }
    }
    // Counting went wrong somewhere: a person reads everything.
    if range.is_empty() { 0..paragraphs.len() } else { range }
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
            // A failure on one document must not stop the program.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job {
                Job::Read(path) => self.read(&path),
                Job::Match { data, case } => self.find_case(data, case),
            }));
            let cancelled = self.shared.cancel.swap(false, Ordering::Relaxed);
            *lock(&self.shared.status) = match result {
                _ if cancelled => Status::Idle,
                Ok(Ok(id)) => Status::Ready(id),
                Ok(Err(message)) => Status::Failed(message),
                Err(_) => Status::Failed(texts::CRASHED.into()),
            };
        }
    }

    fn step(&self, step: &'static str, page: usize, pages: usize) {
        *lock(&self.shared.status) = Status::Working { step, page, pages };
    }

    fn awake(&mut self) -> Result<(), String> {
        if self.mind.is_none() {
            self.step("waking", 0, 0);
            self.mind = Some((self.wake)(&self.shared.cancel, false).map_err(|_| texts::NO_MODEL.to_string())?);
        }
        Ok(())
    }

    fn read(&mut self, path: &Path) -> Result<String, String> {
        let data = std::fs::read(path).map_err(|_| texts::LOCKED.to_string())?;
        // A PDF becomes a Word document at once; from there the path is the same.
        let pdf = data.starts_with(b"%PDF") || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let Converted { file: data, seen, unclear } =
            if pdf { self.convert_pdf(&data)? } else { Converted { file: data, seen: vec![], unclear: vec![] } };
        let ps = Package::read(&data).and_then(|p| p.paragraphs()).map_err(|_| texts::NOT_WORD.to_string())?;
        if ps.iter().all(|p| p.text.trim().is_empty()) {
            return Err(texts::NO_TEXT.into());
        }
        self.awake()?;
        let shared = Arc::clone(&self.shared);
        let mut finder = Steady { mind: &mut self.mind, wake: &self.wake, cancel: &shared.cancel, restarts: 2 };
        let d = detect::detect(&ps, &mut finder, |page, pages| {
            *lock(&shared.status) = Status::Working { step: "reading", page, pages };
        });
        if shared.cancel.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        let all = detect::pages(&ps).len();
        if all > 0 && d.unchecked_pages.len() == all {
            // Not a single page: the model has most likely crashed. Start it afresh next time.
            self.mind = None;
        }
        let whole = ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let case = Case {
            created: now,
            title: path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            lang: Lang::detect(&whole),
            // A poorly read page is not checked until a person has read it: saving waits for that.
            review: Review {
                findings: d.findings,
                doubts: d.doubts,
                unchecked: [d.unchecked_pages, unclear].concat(),
                warned: vec![],
                allowed: BTreeSet::new(),
            },
            seen,
            replacements: vec![],
            spellings: None,
            masked: None,
            finished: None,
        };
        self.vault.add(&case, &data).map_err(|_| texts::NOT_SAVED.to_string())
    }

    fn convert_pdf(&self, data: &[u8]) -> Result<Converted, String> {
        let mut eyes = None;
        // One entry per page read from a picture: can a person rely on it?
        let mut clear = Vec::new();
        let see = |picture: &ocr::Picture, page: &mut pdf::Page| {
            // Load recognition only when a scan turns up.
            let eyes = eyes.get_or_insert_with(|| Eyes::open(self.pdfium.parent().unwrap_or(Path::new(""))));
            let images = std::mem::take(&mut page.images);
            let Some(sure) = eyes.as_mut().and_then(|e| e.read(picture, page)) else { return };
            let ink = picture.data.iter().filter(|&&v| v < 110).count() * 500 > picture.data.len();
            if page.glyphs.is_empty() && ink {
                // Something is there but it is not readable text: leave a visible mark in the document.
                page.images = images;
            }
            clear.push(if page.glyphs.is_empty() { !ink } else { sure >= ocr::CLEAR });
        };
        let pages = pdf::read(&self.pdfium, data, see, |page, pages| {
            self.step("pages", page, pages);
            !self.shared.cancel.load(Ordering::Relaxed)
        })
        .map_err(|e| match e {
            PdfError::Password => texts::PDF_PASSWORD,
            PdfError::TooLarge => texts::PDF_TOO_LARGE,
            PdfError::NotPdf => texts::PDF_BROKEN,
            PdfError::NoLibrary => texts::PDF_NO_LIBRARY,
        })?;
        if self.shared.cancel.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        // Never skip an unreadable page silently: it may contain names.
        let bad: Vec<String> = pages
            .iter()
            .enumerate()
            .filter(|(_, p)| matches!(p.quality, Quality::Scan | Quality::Broken))
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        if !bad.is_empty() {
            return Err(texts::unreadable_pages(&bad));
        }
        let seen: Vec<usize> = (0..pages.len()).filter(|&i| pages[i].quality == Quality::Seen).collect();
        let blurred: Vec<usize> = seen.iter().zip(&clear).filter(|(_, clear)| !**clear).map(|(i, _)| *i).collect();
        let letters: Vec<usize> = pages.iter().map(|p| p.glyphs.len()).collect();
        if blurred.len() == pages.len() && letters.iter().all(|n| *n < 20) {
            return Err(texts::BLURRED.into());
        }
        let package = layout::document(&pages);
        let paragraphs = package.paragraphs().map_err(|_| texts::NOT_SAVED.to_string())?;
        let lengths: Vec<usize> =
            paragraphs.iter().map(|p| p.text.chars().filter(|c| !c.is_whitespace()).count()).collect();
        // Counted from the pages, not from the result: there a picture mark may be split between lines.
        let turned: usize = pages.iter().flat_map(|p| &p.turned).map(|t| t.chars().count()).sum();
        let pictures: usize = pages.iter().map(|p| p.images.len()).sum();
        let blanks: usize = paragraphs.iter().map(|p| p.text.matches('_').count()).sum();
        let added = turned + pictures * layout::PICTURE.chars().count() + blanks;
        Ok(Converted {
            file: package.write().map_err(|_| texts::NOT_SAVED.to_string())?,
            seen: seen.iter().map(|i| i + 1).collect(),
            unclear: blurred.iter().map(|&page| paragraphs_of(page, &letters, &lengths, added)).collect(),
        })
    }

    /// Finds which document this translation belongs to and prepares the table of spellings.
    fn find_case(&mut self, data: Vec<u8>, chosen: Option<String>) -> Result<String, String> {
        let sent = Package::read(&data).map_err(|_| texts::NOT_WORD.to_string())?;
        let to = restore::translation_language(&sent).map_err(|_| texts::NOT_WORD.to_string())?;
        let mut best: Option<(f32, String, Case)> = None;
        for (id, case) in self.vault.list().map_err(|_| texts::GONE.to_string())? {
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
            return Err(texts::STRANGER.into());
        };
        let known: BTreeSet<(Kind, String)> = case.replacements.iter().map(|r| (r.kind, r.original.clone())).collect();
        let same = case
            .spellings
            .as_ref()
            .is_some_and(|(l, list)| *l == to && list.iter().all(|s| known.contains(&(s.kind, s.original.clone()))));
        // The person has already edited the table for this language: keep the edits.
        if !same {
            let phrases = case.replacements.iter().any(|r| {
                r.kind == Kind::Position
                    || !r.original.chars().any(|c| c.is_ascii_digit())
                        && matches!(r.kind, Kind::Date | Kind::Amount | Kind::Number)
            });
            let list = if phrases && case.lang != to && self.awake().is_ok() {
                self.step("matching", 0, 0);
                let mind = self.mind.as_deref_mut().ok_or(texts::NO_MODEL)?;
                restore::spellings(&case.replacements, case.lang, to, &mut Through(mind))
            } else {
                restore::spellings(&case.replacements, case.lang, to, &mut restore::NoPhrases)
            };
            let _guard = lock(&self.shared.edit);
            let mut fresh = self.vault.case(&id).map_err(|_| texts::GONE.to_string())?;
            if fresh.replacements != case.replacements {
                return Err(texts::REVIEW_CHANGED.into());
            }
            fresh.spellings = Some((to, list));
            self.vault.update(&id, &fresh).map_err(|_| texts::NOT_SAVED.to_string())?;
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

/// Starts the real model: on the GPU first, on the CPU if that fails.
pub fn wake(binary: PathBuf, model: PathBuf, device: Option<String>) -> Wake {
    Box::new(move |stop, plain| {
        let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, 8));
        let start = |gpu: bool| {
            let device = if gpu { device.as_deref() } else { Some("none") };
            Server::start(&Options { binary: &binary, model: &model, device, gpu, threads, stop: Arc::clone(stop) })
        };
        let server = if plain { start(false)? } else { start(true).or_else(|_| start(false))? };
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
        let desk = Desk::new(
            &dir.join("data"),
            &dir.join("Ширма"),
            Path::new("missing.so"),
            Box::new(|_, _| Ok(Box::new(Fake))),
        )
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
            panic!("timed out");
        }
        fn open(&self, lines: &[&str]) -> String {
            let path = self.dir.join("договор.docx");
            std::fs::write(&path, Package::plain(lines).write().unwrap()).unwrap();
            self.ok("open", json!({ "path": path }));
            self.wait()["id"].as_str().expect("document processed").to_string()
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
    fn a_crashed_model_is_started_again_and_the_document_is_read() {
        struct Dead;
        impl Finder for Dead {
            fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
                Err(FindError::Unavailable)
            }
        }
        impl Phrases for Dead {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        // Crashes every time on the graphics card, works without it.
        let wake: Wake = Box::new(|_, plain| Ok(if plain { Box::new(Fake) as Box<dyn Mind> } else { Box::new(Dead) }));
        let cancel = Arc::default();
        let mut mind = None;
        let mut finder = Steady { mind: &mut mind, wake: &wake, cancel: &cancel, restarts: 2 };
        assert_eq!(finder.find("Минск").unwrap(), [(Kind::City, "Минск".to_string())]);
        cancel.store(true, Ordering::Relaxed);
        let mut finder = Steady { mind: &mut mind, wake: &wake, cancel: &cancel, restarts: 2 };
        assert!(finder.find("Минск").is_err(), "Cancel stops the work");
    }

    #[test]
    fn a_word_shared_with_hidden_data_is_asked_about_once() {
        let t = table("asked");
        let id = t.open(&["Ціна позову: 500 грн", "Оцінювач ПП «Точна Ціна», Мінськ", "Ціна договору та ціна послуг"]);
        t.ok("keep_all", json!({ "id": id }));
        let first = t.ok("save", json!({ "id": id }));
        assert_eq!((&first["asked"], &first["leaks"]), (&json!(2), &json!([0, 2])), "{first}");
        let review = t.ok("review", json!({ "id": id }));
        assert_eq!(pieces(&review, "Doubt").iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["Ціна", "Ціна"]);
        // The same words left as ordinary doubts do not switch the warning off.
        t.desk.change(&id, |_, r| r.warned.clear()).unwrap();
        t.ok("keep_all", json!({ "id": id }));
        assert_eq!(t.ok("save", json!({ "id": id }))["asked"], json!(2));
        // Left as it is after the warning: the program does not ask again.
        t.ok("keep", json!({"id": id, "paragraph": 0, "from": 0}));
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]);
        assert!(out[0].starts_with("Ціна позову") && !out[1].contains("Точна"), "{out:?}");
        // Changed their mind: hidden everywhere.
        t.ok("hide", json!({"id": id, "paragraph": 0, "from": 0, "to": 4}));
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]);
        assert!(!out.concat().contains("Ціна"), "{out:?}");
    }

    #[test]
    fn hiding_all_leaves_no_part_of_a_doubt() {
        let ps = Package::plain(&["Банк Лесной Двор и Двор"]).paragraphs().unwrap();
        let at = |w: &str| ps[0].text.find(w).map(|i| i..i + w.len()).unwrap();
        // The short word is marked first and touches the long doubt.
        let mut r = Review {
            findings: vec![vec![]],
            doubts: vec![(0, at("Двор")), (0, at("Лесной Двор"))],
            unchecked: vec![],
            warned: vec![],
            allowed: BTreeSet::new(),
        };
        hide_all(&ps, &mut r);
        let long = at("Лесной Двор");
        assert!(r.doubts.is_empty());
        assert!(r.findings[0].iter().any(|f| f.range.start <= long.start && f.range.end >= long.end), "{r:?}");
    }

    #[test]
    fn a_poorly_read_page_maps_to_its_paragraphs() {
        // Three pages of 1000 letters, ten paragraphs of 100 on each.
        assert_eq!(paragraphs_of(1, &[1000; 3], &[100; 30], 0), 8..22);
        assert_eq!(paragraphs_of(0, &[1000; 3], &[100; 30], 0), 0..12);
        assert_eq!(paragraphs_of(2, &[1000; 3], &[100; 30], 0), 18..30);
        // Nothing was read on the middle page: the place between its neighbours is marked.
        assert_eq!(paragraphs_of(1, &[1000, 0, 1000], &[100; 20], 0), 8..12);
        // 500 blanks before the page, and 300 letters dropped: the page is still inside the range.
        assert_eq!(paragraphs_of(1, &[1000, 1000], &[100; 22], 500), 5..22);
    }

    #[test]
    fn the_whole_way_from_document_to_finished_translation() {
        let t = table("way");
        let id = t.open(&DOC);
        let review = t.ok("review", json!({ "id": id }));
        assert_eq!(pieces(&review, "Person"), [(1, 12, "Зуев Игорь Павлович".to_string())], "positions are UTF-16");
        let doubt = pieces(&review, "Doubt");
        assert_eq!(doubt.len(), 1);
        assert!(t.desk.call("save", &json!({ "id": id })).is_err(), "doubts are unresolved");
        let (p, from, text) = &doubt[0];
        let to = from + text.encode_utf16().count() as u64;
        t.ok("hide", json!({"id": id, "paragraph": p, "from": from, "to": to}));
        let saved = t.ok("save", json!({ "id": id }));
        let masked = lines(&saved["path"]);
        assert!(!saved["path"].as_str().unwrap().contains("договор"), "the original file name is not disclosed");
        for secret in ["Минск", "Зуев", "Ромашка", "187 500", "14.03.2024"] {
            assert!(!masked.concat().contains(secret), "{secret}: {masked:?}");
        }
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "waiting");

        // A "translation": ordinary words in Italian, mocks as they are.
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
        // Saving again does not overwrite the previous file.
        assert_ne!(t.ok("finish", json!({ "id": id }))["path"], done["path"]);
    }

    #[test]
    fn marks_change_everywhere_and_can_be_undone() {
        let t = table("marks");
        let id = t.open(&["Город Минск", "снова Минск и Борисов", "ещё Борисов"]);
        let r = t.ok("show", json!({"id": id, "paragraph": 0, "from": 6}));
        assert!(pieces(&r, "City").is_empty(), "unhidden in one place, unhidden everywhere");
        let r = t.ok("undo", json!({ "id": id }));
        assert_eq!((pieces(&r, "City").len(), &r["undo"]), (2, &json!(false)));
        // Half a word is selected.
        let r = t.ok("hide", json!({"id": id, "paragraph": 2, "from": 6, "to": 8}));
        assert_eq!(pieces(&r, "Other").iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["Борисов", "Борисов"]);
        assert_eq!(r["doubts"], 0);
        let id = t.open(&["фирма Ромашка", "для Ромашки"]);
        let r = t.ok("hide", json!({"id": id, "paragraph": 0, "from": 6, "to": 13}));
        assert_eq!(
            pieces(&r, "Doubt").iter().map(|x| x.2.as_str()).collect::<Vec<_>>(),
            ["Ромашки"],
            "another case form"
        );
        t.ok("hide_all", json!({ "id": id }));
        let review = t.desk.case(&id).unwrap().review;
        assert!(review.doubts.is_empty() && review.findings.iter().all(|f| !f.is_empty()), "{review:?}");
        assert!(!lines(&t.ok("save", json!({ "id": id }))["path"]).concat().contains("Ромаш"));
        t.ok("undo", json!({ "id": id }));
        assert_eq!(t.ok("review", json!({ "id": id }))["doubts"], 1, "one step back brings all doubts back");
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
