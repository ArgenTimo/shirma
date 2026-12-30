//! The whole user journey without a window: commands in, ready-to-show data out.
//!
//! The window decides nothing itself, so tests cover the whole journey.

use crate::comb::View;
use crate::detect::{self, FindError, Finder, is_capitalised, locate, stem, words};
use crate::docx::{DocxError, Package, Paragraph, ParagraphEdit};
use crate::edit::{self, Hunk};
use crate::guard;
use crate::hide;
use crate::hide::Replacement;
use crate::lang::Lang;
use crate::layout;
use crate::llm::{Options, Server};
use crate::look;
use crate::ocr::{self, Eyes};
use crate::orphan;
use crate::pdf::{self, PdfError, Quality};
use crate::restore::{self, Mode, Phrases, Source};
use crate::rework::{self, Places};
use crate::rules::{self, Finding, Kind, overlaps};
use crate::scan::{self, ImageError};
use crate::settings::Settings;
use crate::speed::{self, Speed};
use crate::texts;
use crate::vault::{
    Case, Compare, DOCUMENT, First, LOOK, Made, OWN, PIECE, Patch, Review, Rework, SOURCE, TRANSLATION, Unread, Vault,
    VaultError, create_private_dir, private,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A message for a person: what happened and what to do.
type Answer = Result<Value, String>;

/// The model: finds data and translates short words such as job titles.
pub trait Mind: Finder + Phrases + Send {
    /// Does the model still answer? It may have crashed or been killed while nobody asked it anything.
    fn alive(&mut self) -> bool {
        true
    }

    /// Does the model work on the graphics card?
    fn graphics(&self) -> bool {
        true
    }
}
/// Starts the model. `true` means without the graphics card, which is slower but depends on no driver.
pub type Wake = Box<dyn Fn(&Arc<AtomicBool>, bool) -> Result<Box<dyn Mind>, FindError> + Send>;

/// How many more sets of mocks to try, each with its own attempts, before giving the document back to the person.
const OTHER_MOCKS: u64 = 10;

/// How long an idle model stays in memory.
const IDLE: Duration = Duration::from_secs(300);

/// Finished documents nobody has touched for this long give up the pictures of their pages.
const RESTED: u64 = 30 * 24 * 3600;
/// All documents together may take this much. Beyond it the oldest finished ones give up everything but their entry.
const LIMIT: u64 = 1 << 30;

/// Files the program opens, for the dialog of the window. After the first four come pictures of a document.
pub const OPENED: [&str; 11] = ["docx", "docm", "dotx", "pdf", "jpg", "jpeg", "png", "tif", "tiff", "bmp", "webp"];

fn is_paper(name: &str) -> bool {
    is_picture(name) || name.to_lowercase().ends_with(".pdf")
}

fn agreed(case: &Case) -> bool {
    case.unread.as_ref().and_then(|u| u.compare.as_ref()).is_some_and(|c| c.agreed)
}

fn is_picture(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| OPENED[4..].contains(&e.to_lowercase().as_str()))
}

/// The switches of the window: kinds that a person sees as one thing. [`Kind::Other`] has no switch, it is marked by hand.
const GROUPS: [&[Kind]; 11] = [
    &[Kind::Person],
    &[Kind::Org],
    &[Kind::Address, Kind::City],
    &[Kind::Birth],
    &[Kind::Phone, Kind::Email, Kind::Url],
    &[Kind::Account],
    &[Kind::DocNumber],
    &[Kind::Amount],
    &[Kind::Date],
    &[Kind::Position],
    &[Kind::Number],
];

pub struct Desk {
    vault: Arc<Vault>,
    data: PathBuf,
    pdfium: PathBuf,
    /// Folders for finished files, the best one first. The next one is used when the one before does not work.
    folders: Vec<PathBuf>,
    jobs: Sender<(u64, Job)>,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    progress: Mutex<Progress>,
    /// Stops the work that the worker is doing now. The worker clears it when it takes the next job.
    cancel: Arc<AtomicBool>,
    /// A case is read, changed and written under this lock; otherwise a late write would bring old marks back.
    edit: Mutex<()>,
    /// Steps that can be undone.
    history: Mutex<Vec<(String, Step)>>,
    settings: Mutex<Settings>,
    /// Where settings are saved.
    data: PathBuf,
    /// The document that the worker is reading now.
    reading: Mutex<Option<String>>,
    /// How much of putting real data back is done, in percent.
    finished: AtomicUsize,
    battery: Battery,
    card: Card,
    /// How the working copy looked at the last question. A file still being written looks different every time.
    reworked: Mutex<Option<Reworked>>,
}

struct Reworked {
    path: PathBuf,
    stamp: rework::Stamp,
    changed: bool,
}

struct Battery {
    /// Tells whether the charge is low and no charger is connected.
    low: fn() -> bool,
    /// The work is waiting for a charger.
    waiting: AtomicBool,
    /// The person chose to go on. Forgotten when the charger is connected.
    ignored: AtomicBool,
}

impl Default for Battery {
    fn default() -> Self {
        Self { low: guard::battery_low, waiting: AtomicBool::default(), ignored: AtomicBool::default() }
    }
}

/// How the graphics card behaves. A driver that keeps failing must not be tried again and again.
#[derive(Default)]
struct Card {
    failures: AtomicUsize,
    /// Answers since the last failure.
    good: AtomicUsize,
}

/// After so many failures the card is left alone, also after the program was closed.
const FAILURES: usize = 3;
/// After so many good answers earlier failures are forgotten: a card may be lost once when the computer sleeps.
const RECOVERED: usize = 10;

/// What the last step changed.
#[derive(Clone)]
struct Step {
    review: Review,
    text: Option<Correction>,
}

#[derive(Clone)]
struct Correction {
    paragraph: usize,
    back: Vec<Hunk>,
    /// Records of files saved before the correction: as they were and as they are now. `None`: they kept the text
    /// they were made from.
    sent: Vec<(Vec<Replacement>, Option<Vec<Replacement>>)>,
}

/// The job the person is waiting for. A cancelled job is forgotten at once, even if the worker is still winding it down.
#[derive(Default)]
struct Progress {
    status: Status,
    live: Option<u64>,
    last: u64,
}

impl Shared {
    /// Kinds left visible in a new document: as the person chose last time.
    fn open_kinds(&self) -> BTreeSet<Kind> {
        let all = GROUPS.iter().copied().flatten().copied();
        lock(&self.settings).open.clone().unwrap_or_else(|| all.filter(|k| !k.hidden_by_default()).collect())
    }

    fn tell(&self, job: u64, status: Status) {
        let mut p = lock(&self.progress);
        if p.live == Some(job) {
            p.status = status;
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Waits while the battery is low. Everything read so far is saved. Ends when a charger is connected, when the
    /// person wants to go on, or on Cancel. Call it before every piece of heavy work.
    fn hold(&self) {
        let b = &self.battery;
        loop {
            let low = (b.low)();
            if !low {
                b.ignored.store(false, Ordering::Relaxed);
            }
            let wait = low && !b.ignored.load(Ordering::Relaxed) && !self.cancelled();
            b.waiting.store(wait, Ordering::Relaxed);
            if !wait {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// Must the model do without the graphics card?
    fn plain(&self) -> bool {
        self.card.failures.load(Ordering::Relaxed) >= FAILURES
            || lock(&self.settings).plain.as_deref() == Some(env!("CARGO_PKG_VERSION"))
    }

    fn card_failed(&self) {
        self.card.good.store(0, Ordering::Relaxed);
        if self.card.failures.fetch_add(1, Ordering::Relaxed) + 1 == FAILURES {
            let mut settings = lock(&self.settings);
            settings.plain = Some(env!("CARGO_PKG_VERSION").into());
            // Not saved: it is still remembered until the program is closed.
            let _ = settings.save(&self.data);
        }
    }

    fn card_worked(&self) {
        if self.card.good.fetch_add(1, Ordering::Relaxed) + 1 == RECOVERED && !self.plain() {
            self.card.failures.store(0, Ordering::Relaxed);
        }
    }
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
    /// Go on with a document whose reading was interrupted.
    Resume(String),
    /// Turn a page and read it again.
    Turn {
        id: String,
        page: usize,
        by: u8,
    },
    /// Without data: the translation stored for this case.
    Match {
        data: Option<Vec<u8>>,
        case: Option<String>,
    },
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    pub fn new(data: &Path, folders: &[PathBuf], pdfium: &Path, wake: Wake) -> Result<Self, String> {
        let used = Settings::used(data);
        let vault = Arc::new(Vault::open(data).map_err(|e| texts::no_folder(&e.to_string()))?);
        let mut settings = Settings::load(data);
        if !used {
            // A first start: everything is new to this person, so there is no news.
            settings.news = Some(env!("CARGO_PKG_VERSION").into());
            let _ = settings.save(data);
        }
        speed::set(settings.speed.as_deref().and_then(Speed::from_code).unwrap_or_default());
        let shared = Arc::new(Shared { settings: Mutex::new(settings), data: data.to_path_buf(), ..Shared::default() });
        let (jobs, queue) = mpsc::channel();
        let worker = Worker {
            vault: Arc::clone(&vault),
            shared: Arc::clone(&shared),
            pdfium: pdfium.to_path_buf(),
            wake,
            mind: None,
            job: 0,
            spare: BTreeMap::new(),
        };
        // One permanent thread: the model is tied to the thread that started it.
        std::thread::Builder::new()
            .name("shirma-worker".into())
            .spawn(move || {
                orphan::step_back();
                tidy(&worker.vault, &worker.shared, LIMIT);
                worker.run(&queue);
            })
            .map_err(|_| texts::NO_MEMORY.to_string())?;
        Ok(Self {
            vault,
            data: data.to_path_buf(),
            pdfium: pdfium.to_path_buf(),
            folders: folders.to_vec(),
            jobs,
            shared,
        })
    }

    /// Something the person has to know at the start.
    pub fn warning(&self) -> Option<&'static str> {
        self.vault.renewed.then_some(texts::KEY_RENEWED)
    }

    /// The only entry point for the window. Whatever happens inside, the window gets an answer.
    pub fn call(&self, command: &str, args: &Value) -> Answer {
        guarded(|| self.answer(command, args))
    }

    fn answer(&self, command: &str, args: &Value) -> Answer {
        let text = |k: &str| args[k].as_str().unwrap_or_default().to_string();
        let number = |k: &str| args[k].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(usize::MAX);
        // Until the search is over nothing can be marked or saved: only the pages themselves are looked at.
        let pages = ["review", "resume", "delete", "edit", "undo", "look", "sheet", "crop", "turn", "word"];
        let to_rework = command.starts_with("rework");
        if args["id"].is_string()
            && !to_rework
            && let Ok(case) = self.case(&text("id"))
        {
            // The copy in Word must not part from the document it was made of.
            if case.rework.is_some() && !["review", "resume", "delete"].contains(&command) {
                return Err(texts::REWORK.into());
            }
            let compared = case.unread.is_some_and(|u| u.compare.is_some());
            if compared && !pages.contains(&command) && !command.starts_with("compare") {
                return Err(texts::NOT_READ.into());
            }
        }
        match command {
            "home" => self.home(),
            "open" => self.open(&PathBuf::from(text("path"))),
            "resume" => self.resume(&text("id")),
            "settings" => Ok(json!({"speed": speed::now().code()})),
            "set_speed" => {
                let chosen = Speed::from_code(&text("speed")).ok_or(texts::UNKNOWN_COMMAND)?;
                speed::set(chosen);
                let mut settings = lock(&self.shared.settings);
                settings.speed = Some(chosen.code().into());
                settings.save(&self.data).map_err(|_| texts::NOT_SAVED.to_string())?;
                Ok(json!({"speed": chosen.code()}))
            }
            "news" => Ok(json!({"since": lock(&self.shared.settings).unread_since(env!("CARGO_PKG_VERSION"))})),
            "news_read" => {
                let mut settings = lock(&self.shared.settings);
                settings.news = Some(env!("CARGO_PKG_VERSION").into());
                // Not saved: the news come once more at the next start, which is no reason for a message.
                let _ = settings.save(&self.data);
                Ok(Value::Null)
            }
            "status" => Ok(self.status()),
            "ignore_battery" => {
                self.shared.battery.ignored.store(true, Ordering::Relaxed);
                Ok(Value::Null)
            }
            "cancel" => {
                let mut p = lock(&self.shared.progress);
                if p.live.take().is_some() {
                    p.status = Status::Idle;
                    self.shared.cancel.store(true, Ordering::Relaxed);
                }
                Ok(Value::Null)
            }
            "review" => self.review(&text("id")),
            // One place, or `parts`: everything a person has selected, which is one step to undo.
            "show" => self.change(&text("id"), |ps, r| match parts(args) {
                Some(parts) => unhide_all(ps, r, &parts),
                None => unhide(ps, r, number("paragraph"), number("from")),
            }),
            "hide" => self.change(&text("id"), |ps, r| {
                let one = || vec![(number("paragraph"), number("from"), number("to"))];
                for (paragraph, from, to) in parts(args).unwrap_or_else(one) {
                    mark(ps, r, paragraph, from, to);
                }
            }),
            "kind" => self.switch(&text("id"), &text("name"), args["on"].as_bool().unwrap_or(true)),
            "compare" => self.compare(&text("id")),
            "compare_page" => self.compare_page(&text("id"), number("page"), args["good"].as_bool()),
            "sheet" => self.sheet(&text("id"), number("page")),
            "crop" => self.crop(&text("id"), &text("part"), &text("link")),
            "turn" => self.turn(&text("id"), number("page"), number("by")),
            "compare_agreed" => self.agreed(&text("id")),
            "word" => self.word(&text("id")),
            "compared" => self.compared(&text("id")),
            "rework" => self.rework(&text("id")),
            "reworked" => self.reworked(&text("id")),
            "rework_take" => self.rework_take(&text("id")),
            "rework_cancel" => self.rework_cancel(&text("id")),
            "rework_back" => self.rework_back(&text("id")),
            "edit" => self.correct(&text("id"), number("paragraph"), &text("text")),
            "picture" => self.picture(&text("id"), number("paragraph"), number("index")),
            "look" => self.look(&text("id"), number("page")),
            "keep" => self.change(&text("id"), |ps, r| keep(ps, r, number("paragraph"), number("from"))),
            "hide_all" => self.change(&text("id"), hide_all),
            "keep_all" => self.change(&text("id"), |ps, r| {
                for x in std::mem::take(&mut r.doubts) {
                    allow(ps, r, &x);
                }
            }),
            "hide_lines" => self.change(&text("id"), |ps, r| {
                let lines = args["paragraphs"].as_array().into_iter().flatten().filter_map(Value::as_u64);
                for i in lines.filter_map(|i| usize::try_from(i).ok()) {
                    let size = ps.get(i).map_or(0, |p| p.text.encode_utf16().count());
                    mark(ps, r, i, 0, size);
                }
            }),
            "checked" => self.change(&text("id"), |_, r| r.unchecked.clear()),
            "undo" => self.undo(&text("id")),
            // `anyway`: the person has seen the places that would not come back by themselves.
            "save" => self.save(&text("id"), args["anyway"].as_bool().unwrap_or(false)),
            "request" => Ok(json!(texts::request(&text("to")))),
            "translated" => {
                let data = source(Path::new(&text("path")))?;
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
            "finish" => {
                // Without `seen` a file with an open question is not written: the person looks first.
                let done = self.finish(&text("id"), args["seen"].as_bool().unwrap_or(false))?;
                tidy(&self.vault, &self.shared, LIMIT);
                Ok(done)
            }
            "finish_percent" => Ok(json!(self.shared.finished.load(Ordering::Relaxed))),
            "delete" => self.delete(&text("id")),
            _ => Err(texts::UNKNOWN_COMMAND.into()),
        }
    }

    fn case(&self, id: &str) -> Result<Case, String> {
        self.vault.case(id).map_err(|_| texts::GONE.to_string())
    }

    fn package(&self, id: &str, case: &Case, patches: &[Patch]) -> Result<Package, String> {
        corrected(&self.vault, id, case, patches)
    }

    /// The original, only if the marks and replacements of the case still point at the same places in it.
    /// Another version may number paragraphs differently, and then data would come back into wrong places.
    fn document(&self, id: &str, case: &Case) -> Result<(Package, Vec<Paragraph>), String> {
        let package = self.package(id, case, &case.patches)?;
        let paragraphs = package.paragraphs().map_err(|_| texts::GONE.to_string())?;
        if !fits(case, &paragraphs) {
            return Err(texts::OTHER_VERSION.into());
        }
        Ok((package, paragraphs))
    }

    fn update(&self, id: &str, case: &Case) -> Result<(), String> {
        self.vault.update(id, case).map_err(|_| texts::NOT_SAVED.to_string())
    }

    fn home(&self) -> Answer {
        let list = self.vault.list().map_err(|_| texts::GONE.to_string())?;
        let leaving = lock(&self.shared.reading).clone().filter(|_| lock(&self.shared.progress).live.is_none());
        let cases: Vec<Value> = list
            .into_iter()
            // Cancelled before the first page was read: the worker is about to remove it.
            .filter(|(id, c)| leaving.as_ref() != Some(id) || c.unread.as_ref().is_none_or(started))
            .map(|(id, c)| {
                // Without the file with mocks there is nothing to translate: the marks were changed after saving.
                let state = match (&c.finished, &c.masked) {
                    _ if c.rework.is_some() => "rework",
                    _ if c.unread.as_ref().is_some_and(|u| u.compare.is_some()) => "compare",
                    _ if c.unread.is_some() => "reading",
                    _ if c.returned => "returned",
                    (_, None) => "review",
                    (None, Some(_)) => "waiting",
                    _ => "ready",
                };
                let (page, pages) = c.unread.as_ref().map_or((0, 0), |u| match &u.compare {
                    Some(c) => (c.page, c.starts.len()),
                    None => (u.page, u.pages),
                });
                json!({
                    "id": id, "title": c.title, "created": c.created, "touched": self.vault.touched(&id), "state": state,
                    "page": page, "pages": pages, "light": c.light, "agreed": agreed(&c),
                    "paper": c.rework.is_none() && is_paper(&c.title) && !c.light && c.unread.as_ref().is_none_or(|u| u.compare.is_some()),
                    "from": c.lang.code(), "masked": c.masked, "finished": c.finished,
                })
            })
            .collect();
        // The document the person was busy with last, to go on with it in one press.
        let last = cases
            .iter()
            .filter(|c| c["state"] != "ready" && c["light"] == false)
            .max_by_key(|c| c["touched"].as_u64())
            .map(|c| c["id"].clone());
        let full = size(&self.vault) > LIMIT;
        Ok(json!({ "cases": cases, "last": last, "full": full }))
    }

    fn start(&self, step: &'static str, job: Job) -> Answer {
        let mut p = lock(&self.shared.progress);
        if p.live.is_some() {
            return Err(texts::BUSY.into());
        }
        let id = p.last + 1;
        self.jobs.send((id, job)).map_err(|_| texts::NO_MODEL.to_string())?;
        *p = Progress { status: Status::Working { step, page: 0, pages: 0 }, live: Some(id), last: id };
        Ok(Value::Null)
    }

    fn open(&self, path: &Path) -> Answer {
        let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match extension.as_str() {
            "docx" | "docm" | "dotx" | "pdf" => self.start("reading", Job::Read(path.to_path_buf())),
            e if OPENED[4..].contains(&e) => self.start("reading", Job::Read(path.to_path_buf())),
            "doc" | "rtf" | "odt" => Err(texts::NOT_WORD.into()),
            _ => Err(texts::NOT_OPENED.into()),
        }
    }

    /// Goes on from where a document stopped. The answer tells which work has begun.
    fn resume(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        if case.rework.is_some() {
            return Ok(json!({"step": "rework"}));
        }
        if case.unread.as_ref().is_some_and(|u| u.compare.is_some()) {
            return Ok(json!({"step": "compare"}));
        }
        if case.unread.is_some() {
            self.start("reading", Job::Resume(id.to_string()))?;
            return Ok(json!({"step": "reading"}));
        }
        if case.returned {
            self.start("matching", Job::Match { data: None, case: Some(id.to_string()) })?;
            return Ok(json!({"step": "matching"}));
        }
        Ok(json!({ "step": null }))
    }

    fn status(&self) -> Value {
        match lock(&self.shared.progress).status.clone() {
            Status::Idle => json!({"state": "idle"}),
            Status::Working { step, page, pages } => {
                let battery = self.shared.battery.waiting.load(Ordering::Relaxed);
                json!({"state": "working", "step": step, "page": page, "pages": pages, "battery": battery})
            }
            Status::Ready(id) => json!({"state": "ready", "id": id}),
            Status::Failed(message) => json!({"state": "failed", "message": message}),
        }
    }

    // ------------------------------------------------------------ review

    fn review(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        if let Some(w) = &case.rework {
            return self.reworking(id, &case, w);
        }
        if case.unread.as_ref().is_some_and(|u| u.compare.is_some()) {
            // Not searched yet: the pages come first.
            return Ok(json!({"id": id, "compare": true, "agreed": agreed(&case), "own": case.own.is_some()}));
        }
        let (package, ps) = self.document(id, &case)?;
        Ok(self.view(id, &case, &package, &ps))
    }

    // ------------------------------------------------------------ comparing with the original

    /// Everything the window needs to draw the Word document page by page. Pictures are asked for one by one.
    fn compare(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        let c = case.unread.as_ref().and_then(|u| u.compare.as_ref()).ok_or(texts::GONE)?;
        let (package, ps) = self.document(id, &case)?;
        let mut parts = serde_json::Map::new();
        for name in package.entries.iter().map(|e| e.name.as_str()).filter(|n| {
            // What Word saves relies on its styles and lists; what the program makes says everything in its place.
            is_page_part(n) || case.own.is_some() && ["word/styles.xml", "word/numbering.xml"].contains(n)
        }) {
            parts.insert(name.to_string(), json!(package.part_str(name).map_err(|_| texts::GONE.to_string())?));
        }
        let mut lines = Vec::new();
        for (i, p) in ps.iter().enumerate() {
            let Ok(part) = package.part_str(&p.part) else { continue };
            let Some(at) = p.start() else { continue };
            // The number of the paragraph in its part: the window counts them in the same order.
            let n = part[..at].matches("<w:p>").count() + part[..at].matches("<w:p ").count();
            lines.push(json!({"i": i, "part": p.part, "n": n.saturating_sub(1), "text": p.text, "fixed": !p.codes().is_empty()}));
        }
        let undo = lock(&self.shared.history).iter().any(|(h, _)| h == id);
        Ok(json!({
            "id": id, "title": case.title, "page": c.page, "pages": c.starts.len(), "good": c.good, "poor": c.poor,
            "own": case.own.is_some(), "seen": c.seen, "starts": c.starts, "parts": parts, "lines": lines, "undo": undo,
            "unclear": case.review.unchecked.iter().map(|u| [u.start, u.end]).collect::<Vec<_>>(),
        }))
    }

    /// Remembers where the person is and what they have said about a page.
    fn compare_page(&self, id: &str, page: usize, good: Option<bool>) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let c = case.unread.as_mut().and_then(|u| u.compare.as_mut()).ok_or(texts::GONE)?;
        if !(1..=c.starts.len()).contains(&page) {
            return Err(texts::GONE.into());
        }
        c.page = page;
        c.agreed = false;
        match good {
            Some(true) => _ = c.good.insert(page),
            Some(false) => _ = c.good.remove(&page),
            None => {}
        }
        self.update(id, &case)?;
        Ok(Value::Null)
    }

    /// The page of the original.
    fn sheet(&self, id: &str, page: usize) -> Answer {
        if let Ok(data) = self.vault.get(id, &format!("{LOOK}{page}")) {
            return Ok(json!(look::address(&data)));
        }
        let data = self.vault.get(id, SOURCE).map_err(|_| texts::NO_LOOK.to_string())?;
        let picture = page.checked_sub(1).and_then(|n| pdf::draw(&self.pdfium, &data, n));
        let small = picture.as_ref().and_then(look::page).ok_or(texts::NO_LOOK)?;
        Ok(json!(look::address(&small)))
    }

    /// A picture of the Word document as it is there.
    fn crop(&self, id: &str, part: &str, link: &str) -> Answer {
        let case = self.case(id)?;
        let package = self.package(id, &case, &[])?;
        let data = look::find(&package, part, link).ok_or(texts::NO_LOOK)?;
        Ok(json!(look::address(data)))
    }

    /// Turns a page by `by` quarters to the right and reads it again.
    fn turn(&self, id: &str, page: usize, by: usize) -> Answer {
        let case = self.case(id)?;
        let c = case.unread.as_ref().and_then(|u| u.compare.as_ref()).ok_or(texts::GONE)?;
        if case.own.is_some() {
            return Err(texts::REWORK_TURN.into());
        }
        if !c.seen.contains(&page) || !(1..=3).contains(&by) {
            return Err(texts::GONE.into());
        }
        self.start("pages", Job::Turn { id: id.to_string(), page, by: by as u8 })
    }

    /// The pages are approved: what to do next is the choice of the person.
    fn agreed(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        case.unread.as_mut().and_then(|u| u.compare.as_mut()).ok_or(texts::GONE)?.agreed = true;
        self.update(id, &case)?;
        Ok(Value::Null)
    }

    /// The document as Word, with the real data, the corrections and all pictures. Nothing else changes in the case.
    fn word(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let data = self.package(id, &case, &case.patches)?.write().map_err(|_| texts::NOT_SAVED.to_string())?;
        let base = case.title.rsplit_once('.').map_or(case.title.as_str(), |(b, _)| b);
        let print = print(&data);
        // Pressed twice: the file is there already. One in an earlier folder could not be opened from the window.
        let same =
            |f: &&Made| f.print == print && self.ours(&f.path) && std::fs::read(&f.path).is_ok_and(|d| d == data);
        if let Some(f) = case.made.iter().find(same) {
            return Ok(json!({ "path": f.path }));
        }
        let path = self.write(&texts::word_name(base), &data)?;
        case.made.push(Made { path: path.clone(), print });
        if let Err(message) = self.update(id, &case) {
            // Nobody would know about this file, and it holds real data.
            let _ = std::fs::remove_file(&path);
            return Err(message);
        }
        Ok(json!({ "path": path }))
    }

    /// The search begins.
    fn compared(&self, id: &str) -> Answer {
        {
            let _guard = lock(&self.shared.edit);
            if lock(&self.shared.progress).live.is_some() {
                return Err(texts::BUSY.into());
            }
            let mut case = self.case(id)?;
            // Without a finished document there is nothing to agree to, and the source is still needed.
            let unread = case.unread.as_mut().filter(|u| u.converted).ok_or(texts::GONE)?;
            unread.compare = None;
            // From here on the document is the one that was approved.
            case.first = None;
            self.update(id, &case)?;
            // An undo from before the search would take its findings away.
            lock(&self.shared.history).retain(|(h, _)| h != id);
            let _ = self.vault.drop_parts(id, |n| n == SOURCE || n.starts_with(PIECE));
            clear_out(&self.vault, id, &case);
        }
        self.start("reading", Job::Resume(id.to_string()))
    }

    // ------------------------------------------------------------ changing the document in Word

    /// Puts a working copy into the folder of the case, for Word. Called again it gives the same copy.
    fn rework(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        // A page may be read anew at this moment.
        if lock(&self.shared.progress).live.is_some() {
            return Err(texts::BUSY.into());
        }
        let mut case = self.case(id)?;
        let folder = self.vault.outside(id).map_err(|_| texts::GONE.to_string())?;
        if let Some(w) = &case.rework
            && folder.join(&w.file).is_file()
        {
            return self.reworking(id, &case, w);
        }
        let data = self.package(id, &case, &case.patches)?.write().map_err(|_| texts::NOT_SAVED.to_string())?;
        // Nothing here is known to the case, so nobody would miss it.
        let _ = std::fs::remove_dir_all(&folder);
        let base = case.title.rsplit_once('.').map_or(case.title.as_str(), |(b, _)| b);
        let path = place(&folder, &texts::rework_name(base), &data).map_err(|e| unsaved(&VaultError::Io(e)))?;
        let file = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let w = Rework { file, print: print(&data) };
        case.rework = Some(w.clone());
        if let Err(message) = self.update(id, &case) {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(message);
        }
        self.reworking(id, &case, &w)
    }

    fn reworking(&self, id: &str, case: &Case, w: &Rework) -> Answer {
        let path = self.vault.outside(id).map_err(|_| texts::GONE.to_string())?.join(&w.file);
        // After the search the document is searched again, and the window says so.
        Ok(json!({"id": id, "rework": true, "title": case.title, "path": path, "searched": case.unread.is_none()}))
    }

    /// The case with its working copy.
    fn copy(&self, id: &str) -> Result<(Case, Rework, PathBuf), String> {
        let case = self.case(id)?;
        let w = case.rework.clone().ok_or(texts::GONE)?;
        let path = self.vault.outside(id).map_err(|_| texts::GONE.to_string())?.join(&w.file);
        Ok((case, w, path))
    }

    /// What the person is doing with the copy: `open` in Word, `ready` to be taken, still the `same`, or `gone`.
    /// Word replaces the file in several steps, so `ready` needs a closed file that has stayed as it is for a while.
    fn reworked(&self, id: &str) -> Answer {
        let (_, w, path) = self.copy(id)?;
        let mut known = lock(&self.shared.reworked);
        let Some(stamp) = rework::stamp(&path) else {
            *known = None;
            return Ok(json!({"state": "gone"}));
        };
        if rework::guarded(&path) || !free(&path) {
            *known = None;
            return Ok(json!({"state": "open"}));
        }
        let state = match known.as_ref().filter(|k| k.path == path && k.stamp == stamp) {
            Some(k) if k.changed => "ready",
            Some(_) => "same",
            None => {
                let changed = source(&path).is_ok_and(|data| print(&data) != w.print);
                *known = Some(Reworked { path, stamp, changed });
                if changed { "open" } else { "same" }
            }
        };
        Ok(json!({ "state": state }))
    }

    /// The changed file becomes the document. Whatever is wrong with it, the document from before stays as it is.
    fn rework_take(&self, id: &str) -> Answer {
        let guard = lock(&self.shared.edit);
        if lock(&self.shared.progress).live.is_some() {
            return Err(texts::BUSY.into());
        }
        let (mut case, w, path) = self.copy(id)?;
        let before = rework::stamp(&path).ok_or(texts::REWORK_GONE)?;
        if !free(&path) {
            return Err(texts::REWORK_OPEN.into());
        }
        let data = source(&path)?;
        if rework::stamp(&path) != Some(before) {
            return Err(texts::REWORK_OPEN.into());
        }
        if print(&data) == w.print {
            return Err(texts::REWORK_SAME.into());
        }
        // Reading a package takes macros away, and what is stored is the package as it was read.
        let read = Package::read(&data).and_then(|p| Ok((p.paragraphs()?, p.write()?)));
        let (now, data) = read.map_err(|e| {
            if matches!(e, DocxError::Encrypted) { texts::REWORK_PASSWORD } else { texts::REWORK_BROKEN }.to_string()
        })?;
        if now.iter().all(|p| p.text.trim().is_empty()) {
            return Err(texts::REWORK_EMPTY.into());
        }
        let (_, old) = self.document(id, &case)?;
        let texts_of = |ps: &'_ [Paragraph]| -> Vec<String> { ps.iter().map(|p| p.text.clone()).collect() };
        let (old, new) = (texts_of(&old), texts_of(&now));
        let (old, new): (Vec<&str>, Vec<&str>) =
            (old.iter().map(String::as_str).collect(), new.iter().map(String::as_str).collect());
        let places = Places::new(&old, &new);
        guard::disk(&self.data, data.len()).map_err(|_| texts::NO_DISK.to_string())?;
        let part = format!("{OWN}{}", print(&data));
        self.vault.put(id, &part, &data).map_err(|e| unsaved(&e))?;

        let unchecked = places.doubts(&case.review.unchecked, &old, &new);
        let looks = case.looks.iter().map(|(page, at)| (*page, places.place(*at).min(new.len() - 1))).collect();
        let searched = case.unread.is_none();
        if let Some(c) = case.unread.as_mut().and_then(|u| u.compare.as_mut()) {
            if case.own.is_none() {
                case.first = Some(Box::new(First {
                    patches: case.patches.clone(),
                    review: case.review.clone(),
                    reading: case.reading.clone(),
                    looks: case.looks.clone(),
                    compare: c.clone(),
                    combs: case.combs,
                }));
            }
            // Every page may look different now.
            c.good.clear();
            c.agreed = false;
            c.starts.iter_mut().for_each(|s| *s = places.place(*s));
        } else {
            // What was saved for translation was made of the old text.
            self.unsave(id, &mut case);
            (case.earlier, case.frozen, case.base) = (vec![], vec![], None);
            // Without `print`: the file it came from is not this document any more. `costly` keeps it when stopped early.
            case.unread = Some(Unread { converted: true, costly: true, ..Unread::default() });
        }
        case.review = Review {
            findings: vec![vec![]; new.len()],
            unchecked,
            // What the person has hidden by hand is hidden again after the new search.
            by_hand: std::mem::take(&mut case.review.by_hand),
            ..Review::default()
        };
        (case.looks, case.own, case.rework) = (looks, Some(part), None);
        case.patches.clear();
        case.combs = true;
        case.reading = reading(&now);
        self.update(id, &case)?;
        lock(&self.shared.history).retain(|(h, _)| h != id);
        clear_out(&self.vault, id, &case);
        drop(guard);
        if searched {
            self.start("reading", Job::Resume(id.to_string()))?;
            return Ok(json!({"step": "reading"}));
        }
        Ok(json!({"step": "compare"}))
    }

    /// Forgets the working copy. The document is the same as before it was opened in Word.
    fn rework_cancel(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let (mut case, _, path) = self.copy(id)?;
        if path.is_file() && !free(&path) {
            return Err(texts::REWORK_OPEN.into());
        }
        case.rework = None;
        self.update(id, &case)?;
        clear_out(&self.vault, id, &case);
        Ok(Value::Null)
    }

    /// Brings back the document as it was read from paper, with the corrections made before Word.
    fn rework_back(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        if case.rework.is_some() {
            return Err(texts::REWORK.into());
        }
        let first = *case.first.take().ok_or(texts::GONE)?;
        let compare = case.unread.as_mut().and_then(|u| u.compare.as_mut()).ok_or(texts::GONE)?;
        *compare = Compare { agreed: false, page: compare.page, ..first.compare };
        (case.patches, case.review, case.reading) = (first.patches, first.review, first.reading);
        (case.looks, case.combs, case.own) = (first.looks, first.combs, None);
        self.update(id, &case)?;
        lock(&self.shared.history).retain(|(h, _)| h != id);
        clear_out(&self.vault, id, &case);
        Ok(Value::Null)
    }

    fn view(&self, id: &str, case: &Case, package: &Package, ps: &[Paragraph]) -> Value {
        let r = &case.review;
        let mut doubts: BTreeMap<usize, Vec<Range<usize>>> = BTreeMap::new();
        for (i, d) in &r.doubts {
            doubts.entry(*i).or_default().push(d.clone());
        }
        let mut paragraphs = Vec::new();
        for (i, p) in ps.iter().enumerate() {
            let pictures: Vec<bool> = p.pictures.iter().map(|id| look::find(package, &p.part, id).is_some()).collect();
            if p.text.trim().is_empty() && pictures.is_empty() {
                continue;
            }
            let pieces: Vec<Value> = pieces(p, &r.findings[i], doubts.get(&i).map_or(&[], Vec::as_slice), r)
                .into_iter()
                .map(|(range, mark)| {
                    let text = &p.text[range.clone()];
                    match mark {
                        None => json!({ "text": text }),
                        Some((kind, false)) => json!({"text": text, "from": utf16(&p.text, range.start), "kind": kind}),
                        Some((kind, true)) => {
                            json!({"text": text, "from": utf16(&p.text, range.start), "kind": kind, "open": true})
                        }
                    }
                })
                .collect();
            let mut line = json!({
                "i": i, "table": p.in_table, "unchecked": r.unchecked.iter().any(|u| u.contains(&i)), "pieces": pieces,
            });
            // Rare things are named only where they are: a long document stays light.
            if !p.codes().is_empty() {
                line["fixed"] = json!(true);
            }
            if !pictures.is_empty() {
                line["pictures"] = json!(pictures);
            }
            if let Some((page, _)) = case.looks.iter().find(|(_, at)| *at == i) {
                line["look"] = json!(page);
            }
            paragraphs.push(line);
        }
        let undo = lock(&self.shared.history).iter().any(|(h, _)| h == id);
        json!({
            "id": id, "title": case.title, "paragraphs": paragraphs, "undo": undo,
            "doubts": r.doubts.len(), "unchecked": !r.unchecked.is_empty(), "seen": case.seen, "kinds": kinds(ps, r),
            "looks": case.looks.iter().map(|(page, _)| page).collect::<Vec<_>>(),
        })
    }

    fn change(&self, id: &str, edit: impl FnOnce(&[Paragraph], &mut Review)) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let (package, ps) = self.document(id, &case)?;
        let before = case.review.clone();
        edit(&ps, &mut case.review);
        // There is nothing left to ask about a place that is hidden now.
        let hidden = chosen(&ps, &case.review);
        case.review
            .doubts
            .retain(|(i, d)| !hidden[*i].iter().any(|f| f.range.start <= d.start && d.end <= f.range.end));
        if case.review != before {
            self.unsave(id, &mut case);
            self.update(id, &case)?;
            lock(&self.shared.history).push((id.to_string(), Step { review: before, text: None }));
        }
        Ok(self.view(id, &case, &package, &ps))
    }

    /// Hides or opens a whole kind of data, here and in the documents to come.
    fn switch(&self, id: &str, group: &str, on: bool) -> Answer {
        let Some(kinds) = GROUPS.iter().find(|g| name(g[0]) == group) else {
            return Err(texts::UNKNOWN_COMMAND.into());
        };
        let answer = self.change(id, |_, r| {
            for kind in *kinds {
                if on {
                    r.open.remove(kind);
                } else {
                    r.open.insert(*kind);
                }
            }
        })?;
        self.prefer(&self.case(id)?.review);
        Ok(answer)
    }

    /// The last choice holds for the next documents. Not being able to remember it is no reason to stop.
    fn prefer(&self, r: &Review) {
        let mut settings = lock(&self.shared.settings);
        if settings.open.as_ref() != Some(&r.open) {
            settings.open = Some(r.open.clone());
            let _ = settings.save(&self.data);
        }
    }

    fn undo(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let last = lock(&self.shared.history).iter().rfind(|(h, _)| h == id).map(|(_, step)| step.clone());
        if let Some(step) = last {
            let mut case = self.case(id)?;
            self.unsave(id, &mut case);
            let switched = case.review.open != step.review.open;
            if let Some(text) = &step.text {
                let (_, rest) = case.patches.split_last().ok_or(texts::GONE)?;
                let ps = self.package(id, &case, rest)?.paragraphs().map_err(|_| texts::GONE.to_string())?;
                let line = &ps[text.paragraph].text;
                let known = |list: &Vec<Replacement>| text.sent.iter().find(|(_, now)| now.as_ref() == Some(list));
                case.carry(|list| match known(list) {
                    Some((before, _)) => Some(before.clone()),
                    None => carry(list, text.paragraph, &text.back, line),
                });
                case.patches.pop();
                for (before, _) in text.sent.iter().filter(|(_, now)| now.is_none()) {
                    case.frozen.retain(|(list, _)| list != before);
                    case.earlier.push(before.clone());
                }
                case.reading = reading(&ps);
            }
            case.review = step.review;
            self.update(id, &case)?;
            // Only now: a step that was not saved can be tried again.
            let mut history = lock(&self.shared.history);
            if let Some(n) = history.iter().rposition(|(h, _)| h == id) {
                history.remove(n);
            }
            drop(history);
            if switched {
                self.prefer(&case.review);
            }
        }
        self.review(id)
    }

    /// The file with mocks no longer matches the document, and a translation of it does not fit any more.
    fn unsave(&self, id: &str, case: &mut Case) {
        case.masked = None;
        case.replace(vec![]);
        case.returned = false;
        // The file itself is still where the person took it from.
        let _ = self.vault.drop_parts(id, |n| n == TRANSLATION);
    }

    /// Puts the text of one paragraph right, for example after a scan was read with a mistake.
    fn correct(&self, id: &str, paragraph: usize, text: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let (mut package, ps) = self.document(id, &case)?;
        let p = ps.get(paragraph).ok_or(texts::GONE)?;
        if !p.codes().is_empty() || p.text.is_empty() {
            return Err(texts::NOT_EDITED.into());
        }
        let hunks = edit::difference(&p.text, text).ok_or(texts::LINES_CHANGED)?;
        if hunks.is_empty() {
            return Ok(self.view(id, &case, &package, &ps));
        }
        let before = case.review.clone();
        self.unsave(id, &mut case);
        let old = package.part_str(&p.part).map_err(|_| texts::NOT_EDITED.to_string())?.to_string();
        let change = ParagraphEdit { paragraph, replacements: edit::writable(&p.text, &hunks) };
        package.replace_exactly(&ps, &[change]).map_err(|_| texts::NOT_EDITED.to_string())?;
        let now = package.paragraphs().map_err(|_| texts::NOT_EDITED.to_string())?;
        // Exactly this paragraph got exactly this text, and nothing else has moved.
        let wanted = crate::xml::splice(&p.text, hunks.clone());
        if now.len() != ps.len()
            || now
                .iter()
                .zip(&ps)
                .enumerate()
                .any(|(i, (n, o))| n.text != *if i == paragraph { &wanted } else { &o.text })
        {
            return Err(texts::NOT_EDITED.into());
        }
        let mut sent = Vec::new();
        case.carry(|list| {
            let after = carry(list, paragraph, &hunks, &wanted);
            sent.push((list.clone(), after.clone()));
            after
        });
        let new = package.part_str(&p.part).map_err(|_| texts::NOT_EDITED.to_string())?;
        case.patches.push(patch(&p.part, &old, new));
        case.reading = reading(&now);
        follow(&mut case.review, paragraph, &hunks, &p.text, &now);
        self.update(id, &case)?;
        let back = edit::inverse(&p.text, &hunks);
        let step = Step { review: before, text: Some(Correction { paragraph, back, sent }) };
        lock(&self.shared.history).push((id.to_string(), step));
        Ok(self.view(id, &case, &package, &now))
    }

    /// A picture inside the document, small.
    fn picture(&self, id: &str, paragraph: usize, index: usize) -> Answer {
        let case = self.case(id)?;
        let (package, ps) = self.document(id, &case)?;
        let small = ps.get(paragraph).and_then(|p| look::find(&package, &p.part, p.pictures.get(index)?));
        let small = small.and_then(look::inside).ok_or(texts::NO_LOOK)?;
        Ok(json!(look::address(&small)))
    }

    /// A scanned page as it was in the file.
    fn look(&self, id: &str, page: usize) -> Answer {
        let data = self.vault.get(id, &format!("{LOOK}{page}")).map_err(|_| texts::NO_LOOK.to_string())?;
        Ok(json!(look::address(&data)))
    }

    fn save(&self, id: &str, anyway: bool) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        if !case.review.unchecked.is_empty() {
            return Err(texts::UNCHECKED_LEFT.into());
        }
        if !case.review.doubts.is_empty() {
            return Err(texts::DOUBTS_LEFT.into());
        }
        let (package, ps) = self.document(id, &case)?;
        let seed = u64::from_str_radix(id, 16).unwrap_or(0);
        // What the person has left visible is not hidden, and it is not a secret to look for either.
        let findings = chosen(&ps, &case.review);
        let mut h = hide::hide_allowing(&package, &ps, &findings, seed, &case.review.allowed)
            .map_err(|_| texts::NOT_HIDDEN.to_string())?;
        // There is nothing to ask when a mock itself looks like real data: other mocks help.
        for n in 1..=OTHER_MOCKS {
            if h.leaks.iter().all(|i| *i == usize::MAX)
                || !hide::exposed(&ps, &findings, &case.review.allowed).is_empty()
            {
                break;
            }
            h = hide::hide_allowing(&package, &ps, &findings, seed.wrapping_add(n), &case.review.allowed)
                .map_err(|_| texts::NOT_HIDDEN.to_string())?;
        }
        if !h.leaks.is_empty() {
            let places: Vec<usize> = h.leaks.iter().copied().filter(|i| *i < ps.len()).collect();
            // Point at the very words and ask: hidden data repeats there, but it may be an ordinary word.
            let asked = hide::exposed(&ps, &findings, &case.review.allowed);
            case.review.doubts.extend(asked.iter().cloned());
            case.review.warned.clone_from(&asked);
            self.update(id, &case)?;
            return Ok(json!({ "leaks": places, "asked": asked.len(), "hidden": h.leaks.contains(&usize::MAX) }));
        }
        // Neither other words nor keys helped: these places would come back wrong, so the person decides first.
        if !h.unsure.is_empty() && !anyway {
            return Ok(json!({ "leaks": h.unsure, "asked": 0, "hidden": false, "unsure": true }));
        }
        case.lang = h.lang;
        case.replace(h.replacements);
        // The case first, then the file: a file without a case could never be restored.
        self.update(id, &case)?;
        let path = self.write(texts::MASKED_NAME, &h.file)?;
        case.made.push(Made { path: path.clone(), print: print(&h.file) });
        case.masked = Some(path.clone());
        case.finished = None;
        case.returned = false;
        self.update(id, &case)?;
        let unsure: Vec<&str> = h.unsure.iter().map(|i| ps[*i].text.trim()).collect();
        Ok(
            json!({"path": path, "lang": case.lang.code(), "count": case.replacements.len(), "unsure": unsure, "unchecked": h.unchecked}),
        )
    }

    /// Writes next to earlier files and never overwrites an existing one.
    /// The file with mocks goes to outsiders, so its name is generic: the original one may contain surnames.
    fn write(&self, name: &str, data: &[u8]) -> Result<PathBuf, String> {
        // Windows may protect Documents from new programs, or the folder may be on a drive that is gone.
        let mut full = false;
        for folder in &self.folders {
            match place(folder, name, data) {
                Ok(path) => return Ok(path),
                Err(e) => full |= e.kind() == std::io::ErrorKind::StorageFull,
            }
        }
        Err(if full { texts::NO_DISK } else { texts::NOT_SAVED }.into())
    }

    /// The window may open only what the program itself saved.
    pub fn saved(&self, path: &Path) -> bool {
        if !path.extension().is_some_and(|e| e == "docx") || !path.is_file() {
            return false;
        }
        // A file from an earlier folder is still ours: its path is in the case.
        self.ours(path)
            || self.vault.list().is_ok_and(|cases| {
                cases.iter().any(|(id, c)| {
                    let copy = c.rework.as_ref().and_then(|w| Some(self.vault.outside(id).ok()?.join(&w.file)));
                    [&c.masked, &c.finished, &copy].into_iter().flatten().any(|p| p == path)
                })
            })
    }

    fn ours(&self, path: &Path) -> bool {
        let inside = |real: PathBuf| self.folders.iter().any(|f| f.canonicalize().is_ok_and(|f| real.starts_with(f)));
        path.canonicalize().is_ok_and(inside)
    }

    /// Deletes the case and the files made for it. A file that was changed since then holds somebody's work,
    /// so it stays and is named in the answer.
    fn delete(&self, id: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let busy = lock(&self.shared.reading).as_deref() == Some(id);
        if busy && lock(&self.shared.progress).live.is_some() {
            return Err(texts::BUSY.into());
        }
        let case = self.case(id)?;
        let here = case.made.iter().filter(|f| f.path.exists());
        let (own, kept): (Vec<&Made>, Vec<&Made>) = here.partition(|f| {
            self.ours(&f.path)
                && (f.print.is_empty() || std::fs::read(&f.path).map_or(true, |data| f.print == print(&data)))
        });
        // Check all of them first, so that nothing is deleted half-way.
        let copy = self.copy(id).ok().map(|(_, _, path)| path).filter(|p| p.is_file());
        if own.iter().map(|f| &f.path).chain(&copy).any(|p| !free(p)) {
            return Err(texts::MADE_LOCKED.into());
        }
        for f in &own {
            std::fs::remove_file(&f.path).map_err(|_| texts::MADE_LOCKED.to_string())?;
        }
        // The case goes last: if something fails before, deleting can be repeated.
        self.vault.delete(id).map_err(|_| texts::NOT_DELETED.to_string())?;
        lock(&self.shared.history).retain(|(h, _)| h != id);
        let mut home = self.home()?;
        let kept: Vec<String> = kept.iter().map(|f| f.path.display().to_string()).collect();
        let mut messages = Vec::new();
        if !kept.is_empty() {
            messages.push(texts::files_left(&kept));
        }
        if !case.tracked {
            let folder = case.made.first().and_then(|f| f.path.parent()).or(self.folders.first().map(PathBuf::as_path));
            messages.push(texts::older_files(&folder.unwrap_or(Path::new("")).display().to_string()));
        }
        if !messages.is_empty() {
            home["message"] = json!(messages.join(" "));
        }
        Ok(home)
    }

    // ------------------------------------------------------------ restore

    fn translated(&self, data: Vec<u8>, args: &Value) -> Answer {
        Package::read(&data).and_then(|p| p.paragraphs()).map_err(not_word)?;
        self.start("matching", Job::Match { data: Some(data), case: args["id"].as_str().map(str::to_string) })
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

    fn finish(&self, id: &str, seen: bool) -> Answer {
        let _guard = lock(&self.shared.edit);
        let tell = |percent| self.shared.finished.store(percent, Ordering::Relaxed);
        tell(0);
        let mut case = self.case(id)?;
        let data = self.vault.get(id, TRANSLATION).map_err(|_| texts::PICK_AGAIN.to_string())?;
        let sent = Package::read(&data).map_err(not_word)?;
        let (package, ps) = match &case.base {
            None => self.document(id, &case)?,
            // The file was sent before a correction that does not fit it: it comes back to the text it was made from.
            Some(patches) => {
                let package = self.package(id, &case, patches)?;
                let ps = package.paragraphs().map_err(|_| texts::GONE.to_string())?;
                if !in_place(&case.replacements, &ps) {
                    return Err(texts::OTHER_VERSION.into());
                }
                (package, ps)
            }
        };
        let (to, list) = case.spellings.clone().ok_or(texts::GONE)?;
        if case.replacements.is_empty() {
            return Err(texts::REVIEW_CHANGED.into());
        }
        let source = Source { package: &package, paragraphs: &ps, replacements: &case.replacements, lang: case.lang };
        let r =
            restore::restore_telling(&source, &sent, to, &list, &tell).map_err(|_| texts::NOT_RESTORED.to_string())?;
        let places = |of: &[usize]| -> Vec<Value> {
            of.iter()
            .map(|i| {
                let x = &case.replacements[*i];
                let text = list.iter().find(|s| s.kind == x.kind && s.original == x.original).map_or(&x.original, |s| &s.text);
                json!({"kind": name(x.kind), "text": text, "mock": x.mock, "near": near(&ps[x.paragraph].text, &x.range)})
            })
            .collect()
        };
        let mut answer = json!({"path": null, "missing": places(&r.missing), "guessed": places(&r.guessed), "real": places(&r.real), "leftovers": r.leftovers, "untranslated": r.untranslated, "added": r.added, "frame": r.mode == Mode::Frame, "count": case.replacements.len()});
        // Invented data may still stand in the text, and in a finished translation it looks like real data.
        if !seen && !(r.missing.is_empty() && r.leftovers.is_empty()) {
            return Ok(answer);
        }
        let path = {
            let base = case.title.rsplit_once('.').map_or(case.title.as_str(), |(b, _)| b);
            self.write(&texts::translated_name(base), &r.file)?
        };
        case.made.push(Made { path: path.clone(), print: print(&r.file) });
        case.finished = Some(path.clone());
        case.returned = false;
        if let Err(message) = self.update(id, &case) {
            // Nobody would know about this file, and it holds real data.
            let _ = std::fs::remove_file(&path);
            return Err(message);
        }
        answer["path"] = json!(path);
        Ok(answer)
    }
}

/// The text of the document with the corrections made by the person.
fn corrected(vault: &Vault, id: &str, case: &Case, patches: &[Patch]) -> Result<Package, String> {
    if case.unread.as_ref().is_some_and(|u| u.compare.is_none()) {
        return Err(texts::NOT_READ.into());
    }
    if case.light {
        return Err(texts::EMPTIED.into());
    }
    let data = vault.document(id, case).map_err(|_| texts::GONE.to_string())?;
    let mut package = patched(&data, patches)?;
    package.apart = !case.combs;
    Ok(package)
}

fn guarded(work: impl FnOnce() -> Answer) -> Answer {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(texts::CRASHED.into()))
}

#[allow(clippy::needless_pass_by_value)]
fn not_word(e: DocxError) -> String {
    if matches!(e, DocxError::Encrypted) { texts::WORD_PASSWORD } else { texts::NOT_WORD }.into()
}

/// The texts of all paragraphs in one number, to notice that a document is read differently than before.
fn reading(ps: &[Paragraph]) -> String {
    let all: Vec<u8> = ps.iter().flat_map(|p| p.text.bytes().chain([0xff])).collect();
    print(&all)
}

/// Whether every replaced place holds exactly the data that the record says.
fn in_place(list: &[Replacement], ps: &[Paragraph]) -> bool {
    let place = |x: &Replacement| ps.get(x.paragraph).and_then(|p| p.text.get(x.range.clone()));
    list.iter().all(|x| place(x) == Some(x.original.as_str()))
}

fn fits(case: &Case, ps: &[Paragraph]) -> bool {
    let place = |i: usize, r: &Range<usize>| ps.get(i).and_then(|p| p.text.get(r.clone()));
    let r = &case.review;
    // The command line makes cases without marks.
    (r.findings.is_empty() || r.findings.len() == ps.len())
        && (case.reading.is_empty() || case.reading == reading(ps))
        && (case.base.is_some() || in_place(&case.replacements, ps))
        && case.earlier.iter().all(|list| in_place(list, ps))
        && r.findings.iter().enumerate().all(|(i, list)| list.iter().all(|f| place(i, &f.range).is_some()))
        && r.doubts.iter().all(|(i, d)| place(*i, d).is_some())
        && r.unchecked.iter().all(|u| u.end <= ps.len())
}

fn size(vault: &Vault) -> u64 {
    let sizes = |id: &str| vault.parts(id).unwrap_or_default().iter().map(|(_, n)| n).sum::<u64>();
    vault.list().unwrap_or_default().iter().map(|(id, _)| sizes(id)).sum()
}

/// Gives disk space back. Unfinished documents are never touched. A finished one loses the pictures of its pages after
/// a month of rest; when everything together is over the limit, the oldest finished ones lose their text as well, but
/// only while the finished translation is in its place. The list of documents says so.
fn tidy(vault: &Vault, shared: &Shared, limit: u64) {
    let _guard = lock(&shared.edit);
    let Ok(cases) = vault.list() else { return };
    let mut finished = Vec::new();
    for (id, mut case) in cases {
        clear_out(vault, &id, &case);
        if case.unread.is_some() {
            continue;
        }
        // Left behind when the program was stopped between two steps.
        let _ = vault.drop_parts(&id, |n| n.starts_with(PIECE) || n == SOURCE || n.contains('.'));
        let done = case.finished.as_ref().is_some_and(|f| f.is_file()) && case.masked.is_some() && !case.returned;
        if !done {
            continue;
        }
        let touched = vault.touched(&id);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if !case.looks.is_empty() && now.saturating_sub(touched) > RESTED {
            lighten(vault, &id, &mut case, false);
        }
        finished.push((touched, id, case));
    }
    finished.sort_by_key(|(touched, ..)| *touched);
    for whole in [false, true] {
        for (_, id, case) in &mut finished {
            if size(vault) <= limit {
                return;
            }
            if !case.light {
                lighten(vault, id, case, whole);
            }
        }
    }
}

/// Removes what changes in Word have left behind: the working copy when nobody works on it, and texts the case has turned
/// away from. A copy that is still held by another program goes at the next start.
fn clear_out(vault: &Vault, id: &str, case: &Case) {
    if case.rework.is_none()
        && let Ok(folder) = vault.outside(id)
    {
        let _ = std::fs::remove_dir_all(folder);
    }
    let own = case.own.as_deref();
    let _ = vault.drop_parts(id, |n| {
        n.starts_with(OWN) && Some(n) != own || n == DOCUMENT && own.is_some() && case.first.is_none()
    });
}

/// The case first: it must never promise a file that is gone.
fn lighten(vault: &Vault, id: &str, case: &mut Case, whole: bool) {
    case.looks.clear();
    case.light = whole;
    if vault.update(id, case).is_ok() {
        let _ = vault.drop_parts(id, |n| n.starts_with(LOOK) || whole);
    }
}

/// Why something was not saved.
fn unsaved(e: &VaultError) -> String {
    let full = matches!(e, VaultError::Io(e) if e.kind() == std::io::ErrorKind::StorageFull);
    if full { texts::NO_DISK } else { texts::NOT_SAVED }.into()
}

/// A larger file would take most of the memory of an ordinary computer.
const MAX_FILE: u64 = 500 << 20;
/// Pieces kept in memory while the disk takes nothing. The rest is read again if it is needed.
const MAX_SPARE: usize = 200 << 20;

/// Reads the file a person has chosen.
fn source(path: &Path) -> Result<Vec<u8>, String> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_FILE) {
        return Err(texts::FILE_TOO_LARGE.into());
    }
    std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => texts::SOURCE_GONE.into(),
        std::io::ErrorKind::OutOfMemory => texts::NO_MEMORY.into(),
        _ => texts::LOCKED.into(),
    })
}

/// Tells whether a file is still the one the program made. Not a protection, only a comparison (FNV-1a).
fn print(data: &[u8]) -> String {
    let hash = data.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}-{}", data.len())
}

/// Can the file be deleted now? Word keeps an open document to itself.
fn free(path: &Path) -> bool {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    options.open(path).is_ok()
}

/// Where finished files go, the best folder first. They hold real data, so folders that a cloud copies are left out.
pub fn folders(documents: Option<PathBuf>, home: Option<PathBuf>, data: &Path, clouds: &[PathBuf]) -> Vec<PathBuf> {
    // Windows does not tell letter case apart in paths.
    let low = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let cloudy = |p: &PathBuf| {
        let p = low(p);
        clouds.iter().any(|c| !c.as_os_str().is_empty() && p.starts_with(low(c)))
            || p.components().any(|c| c.as_os_str().to_string_lossy().starts_with("onedrive"))
    };
    let mut out: Vec<PathBuf> = [documents, home].into_iter().flatten().filter(|p| !cloudy(p)).collect();
    out.push(data.to_path_buf());
    out.into_iter().map(|f| f.join(texts::APP)).collect()
}

/// Saves under a free name. The file appears under its name only when it is complete.
fn place(folder: &Path, name: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    guard::disk(folder, data.len())?;
    create_private_dir(folder).map_err(|_| std::io::ErrorKind::Other)?;
    let fresh = |path: &Path| private().create_new(true).open(path);
    let fill = |mut file: std::fs::File| file.write_all(data).and_then(|()| file.sync_all());
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let draft = folder.join(format!("{unique:x}.tmp"));
    let written = fresh(&draft).and_then(fill);
    let placed = written.and_then(|()| {
        let mut n = 1u32;
        loop {
            let suffix = if n == 1 { String::new() } else { format!(" ({n})") };
            let path = folder.join(format!("{name}{suffix}.docx"));
            match fresh(&path) {
                // The name is ours now. If something holds the empty file, write into it instead of moving.
                Ok(file) => {
                    let done = std::fs::rename(&draft, &path).or_else(|_| fill(file));
                    if done.is_err() {
                        let _ = std::fs::remove_file(&path);
                    }
                    return done.map(|()| path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e),
            }
        }
    });
    let _ = std::fs::remove_file(&draft);
    placed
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
        Kind::Birth => "Birth",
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

/// The places a person has selected, in the numbers of the window.
fn parts(args: &Value) -> Option<Vec<(usize, usize, usize)>> {
    let number = |v: &Value, k: &str| v[k].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(usize::MAX);
    let list = args["parts"].as_array()?;
    Some(list.iter().map(|v| (number(v, "paragraph"), number(v, "from"), number(v, "to"))).collect())
}

/// Whether this finding will be replaced: its kind is switched on, or the person has marked it by hand.
fn is_hidden(r: &Review, text: &str, f: &Finding) -> bool {
    f.is_on(|k| !r.open.contains(&k)) || r.by_hand.contains(&text[f.range.clone()].to_lowercase())
}

/// The findings that will be replaced.
fn chosen(ps: &[Paragraph], r: &Review) -> Vec<Vec<Finding>> {
    let hidden =
        |(p, list): (&Paragraph, &Vec<Finding>)| list.iter().filter(|f| is_hidden(r, &p.text, f)).cloned().collect();
    ps.iter().zip(&r.findings).map(hidden).collect()
}

/// The switches with the number of different values behind each.
fn kinds(ps: &[Paragraph], r: &Review) -> Vec<Value> {
    let mut values: BTreeMap<Kind, BTreeSet<String>> = BTreeMap::new();
    for (p, list) in ps.iter().zip(&r.findings) {
        for f in list {
            values.entry(f.kind).or_default().insert(p.text[f.range.clone()].to_lowercase());
        }
    }
    let count = |g: &[Kind]| g.iter().filter_map(|k| values.get(k)).map(BTreeSet::len).sum::<usize>();
    let row = |g: &&[Kind]| json!({"name": name(g[0]), "count": count(g), "on": !r.open.contains(&g[0])});
    GROUPS.iter().filter(|g| count(g) > 0).map(row).collect()
}

/// A piece of a paragraph; the mark is the kind and whether it stays visible.
type Piece = (Range<usize>, Option<(&'static str, bool)>);

/// Cuts a paragraph into plain and marked pieces. A question comes before a mark that hides nothing.
fn pieces(p: &Paragraph, findings: &[Finding], doubts: &[Range<usize>], r: &Review) -> Vec<Piece> {
    let (hidden, open): (Vec<&Finding>, Vec<&Finding>) = findings.iter().partition(|f| is_hidden(r, &p.text, f));
    let mut marks: Vec<(Range<usize>, &'static str, bool)> = Vec::new();
    let mut place = |range: &Range<usize>, kind: &'static str, open: bool| {
        // What an earlier mark has taken is left out.
        let mut rest = vec![range.clone()];
        for (m, ..) in &marks {
            rest = rest.into_iter().flat_map(|x| [x.start..x.end.min(m.start), x.start.max(m.end)..x.end]).collect();
            rest.retain(|x| x.start < x.end);
        }
        rest.retain(|x| x.end <= p.text.len());
        marks.extend(rest.into_iter().map(|x| (x, kind, open)));
    };
    for f in hidden {
        place(&f.range, name(f.kind), false);
    }
    for d in doubts {
        place(d, "Doubt", false);
    }
    for f in open {
        place(&f.range, name(f.kind), true);
    }
    marks.sort_by_key(|(m, ..)| m.start);
    let mut out: Vec<Piece> = Vec::new();
    let mut pos = 0;
    for (m, kind, open) in marks {
        if m.start > pos {
            out.push((pos..m.start, None));
        }
        pos = m.end;
        out.push((m, Some((kind, open))));
    }
    if pos < p.text.len() {
        out.push((pos..p.text.len(), None));
    }
    out
}

/// The places of a saved file after a correction of the text. `None`: a replaced place has vanished or has run into
/// another one, so its data could not come back.
fn carry(list: &[Replacement], paragraph: usize, hunks: &[Hunk], text: &str) -> Option<Vec<Replacement>> {
    let mut out = list.to_vec();
    let mut end = 0;
    for r in out.iter_mut().filter(|r| r.paragraph == paragraph) {
        r.range = edit::moved(&r.range, hunks);
        r.original = text.get(r.range.clone())?.to_string();
        if r.original.trim().is_empty() || r.range.start < end {
            return None;
        }
        end = r.range.end;
    }
    Some(out)
}

/// The smallest change that turns one text of a part into another.
fn patch(part: &str, old: &str, new: &str) -> Patch {
    let at = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let at = (0..=at).rev().find(|&i| old.is_char_boundary(i) && new.is_char_boundary(i)).unwrap_or(0);
    let most = old.len().min(new.len()) - at;
    let tail = old.bytes().rev().zip(new.bytes().rev()).take(most).take_while(|(a, b)| a == b).count();
    let edge = |n: &usize| old.is_char_boundary(old.len() - n) && new.is_char_boundary(new.len() - n);
    let tail = (0..=tail).rev().find(edge).unwrap_or(0);
    Patch {
        part: part.to_string(),
        at,
        old: old[at..old.len() - tail].to_string(),
        new: new[at..new.len() - tail].to_string(),
    }
}

/// Marks and questions move with the corrected text. What was typed anew is looked through too: a corrected number
/// is still a number, and a name hidden elsewhere is hidden here.
fn follow(r: &mut Review, paragraph: usize, hunks: &[Hunk], old: &str, ps: &[Paragraph]) {
    let text = &ps[paragraph].text;
    let solid = |range: &Range<usize>| text.get(range.clone()).is_some_and(|t| t.chars().any(char::is_alphanumeric));
    // Values hidden by hand keep their protection under the new spelling.
    let mut list: Vec<Finding> = Vec::new();
    let mut by_hand = Vec::new();
    for f in std::mem::take(&mut r.findings[paragraph]) {
        let range = edit::moved(&f.range, hunks);
        if !solid(&range) {
            continue;
        }
        if r.by_hand.contains(&old[f.range.clone()].to_lowercase()) {
            by_hand.push(text[range.clone()].to_lowercase());
        }
        match list.last_mut() {
            Some(last) if range.start < last.range.end => {
                last.range.end = last.range.end.max(range.end);
                last.takes(&f);
            }
            _ => list.push(Finding { range, ..f }),
        }
    }
    r.by_hand.extend(by_hand);
    let fresh: Vec<Range<usize>> = edit::inverse(old, hunks).into_iter().map(|(at, _)| at).collect();
    let mut add = |f: Finding| {
        let touched = fresh.iter().any(|x| overlaps(x, &f.range));
        if touched && !list.iter().any(|x| overlaps(&x.range, &f.range)) {
            list.push(f);
        }
    };
    let known: BTreeSet<(&str, Kind)> = ps
        .iter()
        .zip(&r.findings)
        .flat_map(|(p, fs)| fs.iter().filter_map(|f| Some((p.text.get(f.range.clone())?, f.kind))))
        .collect();
    for (value, kind) in known {
        locate(text, value).into_iter().for_each(|range| add(Finding::new(range, kind)));
    }
    let laws = rules::law_numbers(text);
    rules::find(text).into_iter().filter(|f| !laws.iter().any(|l| overlaps(l, &f.range))).for_each(add);
    list.sort_by_key(|f| f.range.start);
    r.findings[paragraph] = list;
    for places in [&mut r.doubts, &mut r.warned] {
        for (_, d) in places.iter_mut().filter(|(i, _)| *i == paragraph) {
            *d = edit::moved(d, hunks);
        }
        places.retain(|(i, d)| *i != paragraph || solid(d));
        places.dedup();
    }
}

fn unhide(ps: &[Paragraph], r: &mut Review, paragraph: usize, from: usize) {
    let Some(p) = ps.get(paragraph) else { return };
    let Some(at) = byte(&p.text, from) else { return };
    let Some(f) = r.findings[paragraph].iter().find(|f| f.range.start == at) else { return };
    let value = p.text[f.range.clone()].to_lowercase();
    open_values(ps, r, &[value].into());
}

/// Opens everything inside the selection. As with one word, the same values open in the whole document.
fn unhide_all(ps: &[Paragraph], r: &mut Review, parts: &[(usize, usize, usize)]) {
    let mut values = BTreeSet::new();
    for (paragraph, from, to) in parts {
        let Some(p) = ps.get(*paragraph) else { continue };
        let (Some(from), Some(to)) = (byte(&p.text, *from), byte(&p.text, *to)) else { continue };
        let inside = r.findings[*paragraph].iter().filter(|f| overlaps(&f.range, &(from..to)));
        values.extend(inside.filter(|f| is_hidden(r, &p.text, f)).map(|f| p.text[f.range.clone()].to_lowercase()));
        let asked: Vec<_> =
            r.doubts.iter().filter(|(i, d)| i == paragraph && overlaps(d, &(from..to))).cloned().collect();
        for x in asked {
            allow(ps, r, &x);
            values.insert(p.text[x.1].to_lowercase());
        }
    }
    r.doubts.retain(|(n, d)| !values.contains(&ps[*n].text[d.clone()].to_lowercase()));
    open_values(ps, r, &values);
}

fn open_values(ps: &[Paragraph], r: &mut Review, values: &BTreeSet<String>) {
    for (p, list) in ps.iter().zip(&mut r.findings) {
        list.retain(|f| !values.contains(&p.text[f.range.clone()].to_lowercase()));
    }
    r.by_hand.retain(|v| !values.contains(v));
}

fn mark(ps: &[Paragraph], r: &mut Review, paragraph: usize, from: usize, to: usize) {
    let Some(p) = ps.get(paragraph) else { return };
    let (Some(from), Some(to)) = (byte(&p.text, from), byte(&p.text, to)) else { return };
    if from >= to {
        return;
    }
    // «И В А Н О В» is one word: a click on a letter means all of them.
    let view = View::new(ps);
    let p = &view.ps[paragraph];
    let Range { start: from, end: to } = view.there(paragraph, &(from..to));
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
    // «Пл», "De": a mock of a person keeps words of addresses and firms, and here one of them may be a name.
    let capital = |w: &Range<usize>| {
        let word = &value[w.clone()];
        let plain = !crate::mock::keeps(word) || crate::mock::is_title(word) || word.chars().count() == 1;
        word.starts_with(char::is_uppercase) && plain
    };
    // «МР 2614730», «15а». «мхов 5» and «МХОВ 5» are not codes: a mock of a number may keep the words beside the digits.
    let code = words(value).into_iter().all(|w| {
        let word = &value[w.clone()];
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        let glued = digit(value[..w.start].chars().next_back()) || digit(value[w.end..].chars().next());
        let size = word.chars().count();
        size == 1 && glued || size <= 3 && !word.contains(char::is_lowercase)
    });
    let kind = match (value.chars().any(|c| c.is_ascii_digit()), words(value)) {
        (true, w) if w.is_empty() => Kind::Number,
        // «мхов 5»: a mock of a number keeps the words beside the digits, and one of them may be a misread name.
        (true, _) if code => Kind::DocNumber,
        (true, _) => Kind::Other,
        (false, w) if w.len() >= 2 && w.iter().all(capital) => Kind::Person,
        _ => Kind::Other,
    };
    for (i, p) in ps.iter().enumerate() {
        for range in locate(&view.ps[i].text, value) {
            let range = view.back(i, &range);
            let list = &mut r.findings[i];
            // A new mark absorbs the ones inside it; a larger existing one stays.
            if let Some(f) = list.iter_mut().find(|f| f.range.start <= range.start && range.end <= f.range.end) {
                // A name inside a number («48/Ромашкин-7»): a number mock would keep the letters, so change the kind.
                // Emails, links, job titles and words are replaced whole; leave them alone.
                let coded = matches!(f.kind, Kind::DocNumber | Kind::Account | Kind::Number | Kind::Phone);
                if coded && value.chars().any(char::is_alphabetic) {
                    f.becomes(Kind::Other);
                }
                if r.open.contains(&f.kind) {
                    r.by_hand.insert(p.text[f.range.clone()].to_lowercase());
                }
                continue;
            }
            let mut whole = range.clone();
            let mut kind = kind;
            for f in list.iter().filter(|f| overlaps(&f.range, &range)) {
                // Mocks of numbers and dates keep letters, so their kind is not inherited: the selection may hold a name.
                // Mocks of names keep words in small letters: a word outside of the name would stay visible.
                let covered = words(&p.text[range.clone()]).into_iter().all(|w| {
                    let own = range.start + w.start..range.start + w.end;
                    overlaps(&own, &f.range) || crate::mock::stays(&p.text[own])
                });
                if kind == Kind::Other
                    && covered
                    && matches!(f.kind, Kind::Person | Kind::Org | Kind::City | Kind::Address)
                {
                    kind = f.kind;
                }
                whole = whole.start.min(f.range.start)..whole.end.max(f.range.end);
            }
            list.retain(|f| !overlaps(&f.range, &whole));
            // The person has asked for it, so the switch of its kind does not matter now or later.
            r.by_hand.insert(p.text[whole.clone()].to_lowercase());
            list.push(Finding::new(whole.clone(), kind));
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

/// Not a piece of a longer word.
fn alone(text: &str, p: &Range<usize>) -> bool {
    let solid = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let inside = &text[p.clone()];
    !inside.is_empty()
        && !(solid(text[..p.start].chars().next_back()) && solid(inside.chars().next()))
        && !(solid(inside.chars().next_back()) && solid(text[p.end..].chars().next()))
}

/// Hides what the person had hidden by hand before the document was searched anew. `value` is in lower case.
fn hide_again(ps: &[Paragraph], r: &mut Review, value: &str) {
    for i in 0..ps.len() {
        let text = &ps[i].text;
        // Lower case may take another number of bytes, so the letters are compared one by one.
        let end = |from: usize| {
            let mut left = value;
            for (n, c) in text[from..].char_indices() {
                if left.is_empty() {
                    return Some(from + n);
                }
                left = c.to_lowercase().try_fold(left, |left, c| left.strip_prefix(c))?;
            }
            left.is_empty().then_some(text.len())
        };
        let places: Vec<Range<usize>> =
            text.char_indices().filter_map(|(from, _)| Some(from..end(from)?)).filter(|p| alone(text, p)).collect();
        for p in places {
            let hidden = r.findings[i].iter().any(|f| f.range.start <= p.start && p.end <= f.range.end);
            if !hidden || r.findings[i].iter().any(|f| overlaps(&f.range, &p) && r.open.contains(&f.kind)) {
                mark(ps, r, i, utf16(text, p.start), utf16(text, p.end));
            }
        }
    }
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
        r.by_hand.insert(ps[i].text[whole.clone()].to_lowercase());
        list.push(Finding::new(whole, Kind::Other));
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
    job: u64,
    /// Finished pieces that could not be saved. Opened again, the document does not have to be read again.
    spare: BTreeMap<String, Vec<u8>>,
}

/// How far a document whose reading was interrupted got: is there anything worth keeping?
fn started(u: &Unread) -> bool {
    u.costly || u.page > 0
}

/// Finished pieces of the reading, saved one by one. The name comes from what was read and from the version of the
/// program, so a piece never answers for another page.
struct Pieces<'a> {
    vault: &'a Vault,
    id: &'a str,
    spare: &'a mut BTreeMap<String, Vec<u8>>,
    /// The folder of the program, to ask how much space is left.
    data: &'a Path,
}

impl Pieces<'_> {
    fn name(of: &[u8]) -> String {
        format!("{PIECE}{}-{}", env!("CARGO_PKG_VERSION").replace('.', "-"), print(of))
    }

    fn get<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        let stored = self.vault.get(self.id, name).ok().or_else(|| self.spare.get(name).cloned())?;
        serde_json::from_slice(&stored).ok()
    }

    /// A full disk must not stop the reading: then the piece lives until the program is closed.
    fn put(&mut self, name: &str, value: &impl Serialize) {
        let Ok(data) = serde_json::to_vec(value) else { return };
        if guard::disk(self.data, data.len()).is_err() || self.vault.put(self.id, name, &data).is_err() {
            let kept: usize = self.spare.values().map(Vec::len).sum();
            if kept + data.len() <= MAX_SPARE {
                self.spare.insert(name.to_string(), data);
            }
        }
    }
}

/// Answers from the saved pieces first.
struct Remembering<'a, 'b> {
    finder: Steady<'a>,
    pieces: Pieces<'b>,
}

impl Finder for Remembering<'_, '_> {
    fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
        let name = Pieces::name(page.as_bytes());
        if let Some(known) = self.pieces.get(&name) {
            return Ok(known);
        }
        let found = self.finder.find(page)?;
        self.pieces.put(&name, &found);
        Ok(found)
    }
}

/// Why a reading has stopped.
enum Stop {
    /// Nothing will help this file: only the message is left of it.
    Useless(String),
    /// It can go on later. An empty message means that the person pressed Cancel.
    Later(String),
}

impl From<String> for Stop {
    fn from(message: String) -> Self {
        Self::Useless(message)
    }
}

impl From<&str> for Stop {
    fn from(message: &str) -> Self {
        Self::Useless(message.into())
    }
}

/// Stops detection once the person presses Cancel, and starts the model afresh if it has crashed.
struct Steady<'a> {
    mind: &'a mut Option<Box<dyn Mind>>,
    wake: &'a Wake,
    shared: &'a Shared,
    /// The graphics card has failed twice in a row: finish this document without it.
    plain: bool,
    /// The model does not start any more, or keeps failing.
    lost: bool,
    /// Pages in a row that the model could not read.
    misses: usize,
}

/// After so many unread pages in a row the rest of the document is left for a person instead of loading the model
/// again for every page.
const MISSES: usize = 3;

impl<'a> Steady<'a> {
    fn new(mind: &'a mut Option<Box<dyn Mind>>, wake: &'a Wake, shared: &'a Shared) -> Self {
        Self { mind, wake, shared, plain: false, lost: false, misses: 0 }
    }

    fn cancelled(&self) -> bool {
        self.shared.cancelled()
    }

    /// The model did not answer.
    fn failed(&self) {
        if self.mind.as_ref().is_some_and(|m| m.graphics()) {
            self.shared.card_failed();
        }
    }

    fn restart(&mut self, plain: bool) -> bool {
        self.plain |= plain || self.shared.plain();
        *self.mind = None;
        if !self.lost && !self.cancelled() {
            *self.mind = (self.wake)(&self.shared.cancel, self.plain).ok();
            self.lost = self.mind.is_none();
        }
        self.mind.is_some()
    }
}

impl Finder for Steady<'_> {
    fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
        self.shared.hold();
        // Counted for every page anew: one page that breaks the model must not leave the rest unread.
        for restarts in 0..3 {
            if self.cancelled() || restarts > 0 && !self.restart(restarts == 2) {
                return Err(FindError::Unavailable);
            }
            let Some(mind) = self.mind.as_deref_mut() else { continue };
            let found = mind.find(page);
            if !matches!(found, Err(FindError::Unavailable)) || self.cancelled() {
                self.misses = 0;
                if found.is_ok() {
                    self.shared.card_worked();
                }
                return found;
            }
            self.failed();
        }
        self.misses += 1;
        if self.misses >= MISSES {
            self.lost = true;
            *self.mind = None;
        }
        Err(FindError::Unavailable)
    }
}

impl Phrases for Steady<'_> {
    fn translate(&mut self, text: &str, from: Lang, to: Lang) -> Option<String> {
        self.shared.hold();
        for restarts in 0..3 {
            if self.cancelled() || restarts > 0 && !self.restart(restarts == 2) {
                return None;
            }
            let Some(mind) = self.mind.as_deref_mut() else { continue };
            let found = mind.translate(text, from, to);
            if found.is_some() || mind.alive() || self.cancelled() {
                return found;
            }
            self.failed();
        }
        None
    }
}

/// A PDF turned into a Word document.
struct Converted {
    file: Vec<u8>,
    /// Numbers of pages read from pictures.
    seen: Vec<usize>,
    /// Paragraphs of the pages that were read poorly.
    unclear: Vec<Range<usize>>,
    /// Where the pages read from pictures begin.
    looks: Vec<(usize, usize)>,
    /// Where every page begins.
    starts: Vec<usize>,
    /// Pages that were read poorly, counted from 1.
    poor: BTreeSet<usize>,
}

/// Applies the corrections of the person to the stored document.
fn patched(data: &[u8], patches: &[Patch]) -> Result<Package, String> {
    let mut package = Package::read(data).map_err(|_| texts::GONE.to_string())?;
    for p in patches {
        let part = package.part_str(&p.part).map_err(|_| texts::OTHER_VERSION.to_string())?;
        let end = p.at.saturating_add(p.old.len());
        if part.get(p.at..end) != Some(p.old.as_str()) {
            return Err(texts::OTHER_VERSION.into());
        }
        let new = [&part[..p.at], &p.new, &part[end..]].concat();
        package.set(&p.part, new.into_bytes());
    }
    Ok(package)
}

/// Parts with text and with the links to their pictures.
fn is_page_part(name: &str) -> bool {
    let file = name.strip_prefix("word/").unwrap_or_default();
    let file = file.strip_prefix("_rels/").and_then(|f| f.strip_suffix(".rels")).unwrap_or(file);
    file == "document.xml" || (file.starts_with("header") || file.starts_with("footer")) && file.ends_with(".xml")
}

/// The corrections made before a page was read again, put into the new document wherever the old text still stands.
fn repeat(old: &Package, fixed: &Package, file: &[u8]) -> Option<Vec<Patch>> {
    let (old, fixed) = (old.paragraphs().ok()?, fixed.paragraphs().ok()?);
    let mut package = Package::read(file).ok()?;
    let mut out = Vec::new();
    for (i, (was, now)) in old.iter().zip(&fixed).enumerate().filter(|(_, (a, b))| a.text != b.text) {
        let ps = package.paragraphs().ok()?;
        let same = ps.iter().enumerate().filter(|(_, p)| p.text == was.text).min_by_key(|(n, _)| n.abs_diff(i));
        let Some((n, p)) = same else { continue };
        let hunks = edit::difference(&p.text, &now.text)?;
        let before = package.part_str(&p.part).ok()?.to_string();
        let change = ParagraphEdit { paragraph: n, replacements: edit::writable(&p.text, &hunks) };
        package.replace_exactly(&ps, &[change]).ok()?;
        out.push(patch(&p.part, &before, package.part_str(&p.part).ok()?));
    }
    Some(out)
}

/// What is known about the pages goes into the case.
fn settle(case: &mut Case, unread: &mut Unread, made: Converted, ps: &[Paragraph]) {
    case.review = Review { findings: vec![vec![]; ps.len()], unchecked: made.unclear, ..Review::default() };
    case.reading = reading(ps);
    if let Some(c) = &mut unread.compare {
        c.seen = made.looks.iter().map(|(n, _)| *n).collect();
        (c.starts, c.poor) = (made.starts, made.poor);
    }
    (case.seen, case.looks) = (made.seen, made.looks);
}

impl Worker {
    fn run(mut self, queue: &mpsc::Receiver<(u64, Job)>) {
        loop {
            let (id, job) = match queue.recv_timeout(IDLE) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => {
                    self.mind = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            {
                let p = lock(&self.shared.progress);
                if p.live != Some(id) {
                    // Cancelled before it began.
                    continue;
                }
                self.shared.cancel.store(false, Ordering::Relaxed);
            }
            self.job = id;
            // A failure on one document must not stop the program.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job {
                Job::Read(path) => self.read(&path),
                Job::Resume(id) => self.go_on(&id),
                Job::Turn { id, page, by } => self.turn(&id, page, by),
                Job::Match { data, case } => self.find_case(data, case),
            }));
            let status = match result {
                Ok(Ok(id)) => Status::Ready(id),
                Ok(Err(message)) => Status::Failed(message),
                Err(_) => Status::Failed(texts::CRASHED.into()),
            };
            if self.shared.cancelled() {
                // It may be stuck in an answer nobody waits for, or on a hung graphics card.
                self.mind = None;
            }
            let mut p = lock(&self.shared.progress);
            if p.live == Some(id) {
                *p = Progress { status, live: None, last: p.last };
            }
        }
    }

    fn step(&self, step: &'static str, page: usize, pages: usize) {
        self.shared.tell(self.job, Status::Working { step, page, pages });
    }

    fn awake(&mut self) -> Result<(), String> {
        self.shared.hold();
        if self.mind.as_deref_mut().is_some_and(|m| !m.alive()) {
            self.mind = None;
        }
        if self.mind.is_none() {
            self.step("waking", 0, 0);
            let plain = self.shared.plain();
            let mind = (self.wake)(&self.shared.cancel, plain).map_err(|e| match e {
                FindError::NoMemory => texts::NO_ROOM_IN_MEMORY.to_string(),
                _ => texts::NO_MODEL.to_string(),
            })?;
            // It was meant for the graphics card and started only without it.
            if !plain && !mind.graphics() {
                self.shared.card_failed();
            }
            self.mind = Some(mind);
        }
        Ok(())
    }

    fn read(&mut self, path: &Path) -> Result<String, String> {
        let data = source(path)?;
        // Better now than after a long reading. The file and what is made of it lie side by side for a while.
        let size = data.len().saturating_mul(2);
        guard::disk(&self.shared.data, size).map_err(|_| texts::NO_DISK.to_string())?;
        self.vault.room(size).map_err(|e| unsaved(&e))?;
        let title = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let unread = Unread { print: print(&data), ..Unread::default() };
        // The same file again: go on instead of beginning anew.
        let mut known = self
            .vault
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, c)| c.title == title && c.unread.as_ref().is_some_and(|u| u.print == unread.print));
        if let Some((id, _)) = known.next() {
            return self.go_on(&id);
        }
        let mut case = Case::new(title, Lang::Ru);
        case.unread = Some(unread);
        let id = self.vault.add(&case, &data).map_err(|_| texts::NOT_SAVED.to_string())?;
        drop(data);
        self.go_on(&id)
    }

    /// Reads a document from where it stopped.
    fn go_on(&mut self, id: &str) -> Result<String, String> {
        *lock(&self.shared.reading) = Some(id.to_string());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.reading(id)));
        let result = result.unwrap_or_else(|_| Err(Stop::Later(texts::CRASHED.into())));
        let result = result.map_err(|stop| {
            let (message, useless) = match stop {
                Stop::Useless(message) => (message, true),
                Stop::Later(message) => (message, false),
            };
            let begun = self.vault.case(id).is_ok_and(|c| c.unread.as_ref().is_none_or(started));
            // Pieces that could not be saved belong to this case too.
            if useless || !begun && self.spare.is_empty() {
                let _ = self.vault.delete(id);
            }
            message
        });
        *lock(&self.shared.reading) = None;
        result.map(|()| id.to_string())
    }

    fn reading(&mut self, id: &str) -> Result<(), Stop> {
        let later = |text: &str| Stop::Later(text.to_string());
        let mut case = self.vault.case(id).map_err(|_| later(texts::GONE))?;
        let Some(mut unread) = case.unread.clone() else { return Ok(()) };
        if !unread.converted {
            let data = self.vault.get(id, SOURCE).map_err(|_| later(texts::GONE))?;
            // A PDF becomes a Word document at once; from there the path is the same.
            let pdf = data.starts_with(b"%PDF") || case.title.to_lowercase().ends_with(".pdf");
            let paper = pdf || is_picture(&case.title);
            let made = if paper {
                self.convert(&data, pdf, id, &case, &BTreeMap::new())?
            } else {
                Converted {
                    file: data,
                    seen: vec![],
                    unclear: vec![],
                    looks: vec![],
                    starts: vec![],
                    poor: BTreeSet::new(),
                }
            };
            let ps = Package::read(&made.file).and_then(|p| p.paragraphs()).map_err(not_word)?;
            if ps.iter().all(|p| p.text.trim().is_empty()) {
                return Err(texts::NO_TEXT.into());
            }
            guard::disk(&self.shared.data, made.file.len()).map_err(|_| later(texts::NO_DISK))?;
            self.vault.put(id, DOCUMENT, &made.file).map_err(|e| Stop::Later(unsaved(&e)))?;
            // A poorly read page is not checked until a person has read it: saving waits for that.
            unread = Unread { converted: true, costly: paper, page: 0, pages: 0, ..unread };
            if paper {
                unread.compare = Some(Compare { page: 1, ..Compare::default() });
            }
            settle(&mut case, &mut unread, made, &ps);
            case.unread = Some(unread.clone());
            self.vault.update(id, &case).map_err(|_| later(texts::NOT_SAVED))?;
            if !paper {
                let _ = self.vault.drop_parts(id, |n| n == SOURCE || n.starts_with(PIECE));
            }
        }
        if unread.compare.is_some() {
            // The person looks at the pages first. The source stays: a page may have to be read again.
            return Ok(());
        }
        let data = self.vault.document(id, &case).map_err(|_| later(texts::GONE))?;
        // The marks are made anew; only corrections made in an earlier version still count its paragraphs.
        case.combs |= case.patches.is_empty();
        let mut package = patched(&data, &case.patches).map_err(Stop::Later)?;
        package.apart = !case.combs;
        let ps = package.paragraphs().map_err(not_word)?;
        self.awake().map_err(Stop::Later)?;
        let shared = Arc::clone(&self.shared);
        let vault = Arc::clone(&self.vault);
        let (job, lost) = (self.job, self.spare.len());
        let mut finder = Remembering {
            finder: Steady::new(&mut self.mind, &self.wake, &shared),
            pieces: Pieces { vault: &vault, id, spare: &mut self.spare, data: &shared.data },
        };
        let mut note = case.clone();
        let d = detect::detect(&ps, &mut finder, |page, pages| {
            shared.tell(job, Status::Working { step: "reading", page, pages });
            if !shared.cancelled() && page > 0 {
                note.unread = Some(Unread { page, pages, ..unread.clone() });
                let _ = vault.update(id, &note);
            }
        });
        if shared.cancelled() {
            return Err(Stop::Later(String::new()));
        }
        let all = detect::pages(&ps).len();
        if all > 0 && d.unchecked_pages.len() == all {
            // Not a single page: the model has most likely crashed. Start it afresh next time.
            self.mind = None;
        }
        case.lang = Lang::detect(&ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n"));
        let by_hand = std::mem::take(&mut case.review.by_hand);
        case.review = Review {
            findings: d.findings,
            doubts: d.doubts,
            unchecked: [d.unchecked_pages, std::mem::take(&mut case.review.unchecked)].concat(),
            open: self.shared.open_kinds(),
            ..Review::default()
        };
        for value in &by_hand {
            hide_again(&ps, &mut case.review, value);
        }
        case.reading = reading(&ps);
        case.unread = None;
        self.vault.update(id, &case).map_err(|_| later(texts::NOT_SAVED))?;
        // Everything is in the case now.
        let _ = self.vault.drop_parts(id, |n| n.starts_with(PIECE));
        if self.spare.len() >= lost {
            self.spare.clear();
        }
        Ok(())
    }

    /// Reads the document once more with one page turned. Until that is done the case stays as it was.
    fn turn(&mut self, id: &str, page: usize, by: u8) -> Result<String, String> {
        let gone = || texts::GONE.to_string();
        let mut case = self.vault.case(id).map_err(|_| gone())?;
        let mut unread = case.unread.clone().ok_or_else(gone)?;
        let c = unread.compare.as_mut().ok_or_else(gone)?;
        let quarters = c.turns.entry(page).or_default();
        *quarters = (*quarters + by) % 4;
        c.good.remove(&page);
        c.agreed = false;
        c.page = page;
        let turns = c.turns.clone();
        let source = self.vault.get(id, SOURCE).map_err(|_| gone())?;
        // Now, not between the writes that belong together.
        guard::disk(&self.shared.data, source.len()).map_err(|_| texts::NO_DISK.to_string())?;
        let pdf = source.starts_with(b"%PDF");
        let look = format!("{LOOK}{page}");
        let before = self.vault.get(id, &look);
        let made = self.convert(&source, pdf, id, &case, &turns).map_err(|stop| {
            // The picture is stored while the page is read: it must not stay turned over the old text.
            let _ = before.map(|data| self.vault.put(id, &look, &data));
            match stop {
                Stop::Useless(message) | Stop::Later(message) => message,
            }
        })?;
        let _guard = lock(&self.shared.edit);
        let old = self.vault.document(id, &case).map_err(|_| gone())?;
        let fixed = patched(&old, &case.patches)?;
        let old = Package::read(&old).map_err(not_word)?;
        let patches = repeat(&old, &fixed, &made.file).unwrap_or_default();
        let ps = patched(&made.file, &patches)?.paragraphs().map_err(not_word)?;
        // The document and what belongs to it must not part. After a stop between the two writes the case says that
        // its document is still to be made from the source: nothing about the old one is taken for the new one.
        let settled = unread.clone();
        case.unread = Some(Unread { converted: false, compare: None, page: unread.page.max(1), ..unread });
        case.patches.clear();
        case.combs = true;
        case.reading.clear();
        case.review = Review::default();
        self.vault.update(id, &case).map_err(|_| texts::NOT_SAVED.to_string())?;
        self.vault.put(id, DOCUMENT, &made.file).map_err(|_| texts::NOT_SAVED.to_string())?;
        case.patches = patches;
        unread = settled;
        settle(&mut case, &mut unread, made, &ps);
        case.unread = Some(unread);
        self.vault.update(id, &case).map_err(|_| texts::NOT_SAVED.to_string())?;
        lock(&self.shared.history).retain(|(h, _)| h != id);
        Ok(id.to_string())
    }

    fn convert(
        &mut self,
        data: &[u8],
        pdf: bool,
        id: &str,
        case: &Case,
        turns: &BTreeMap<usize, u8>,
    ) -> Result<Converted, Stop> {
        // Never both in memory: the language model and the models that read pictures.
        self.mind = None;
        let pdfium = self.pdfium.clone();
        let mut eyes = None;
        // One entry per page read from a picture: can a person rely on it?
        let mut clear = Vec::new();
        let (vault, shared, job) = (Arc::clone(&self.vault), Arc::clone(&self.shared), self.job);
        let mut pieces = Pieces { vault: &vault, id, spare: &mut self.spare, data: &shared.data };
        // The page that is being read, and the pages with a stored picture.
        let at = Cell::new(1);
        let mut drawn = Vec::new();
        let mut read = |picture: &ocr::Picture, page: &mut pdf::Page, turned: bool| -> Option<bool> {
            // Load recognition only when a scan turns up.
            let eyes = eyes.get_or_insert_with(|| Eyes::open(pdfium.parent().unwrap_or(Path::new(""))));
            let images = std::mem::take(&mut page.images);
            // The person knows better which side is up.
            eyes.iter_mut().for_each(|e| e.as_given = turned);
            let empty = page.clone();
            let read = std::panic::AssertUnwindSafe(|| eyes.as_mut().and_then(|e| e.read(picture, page)));
            let Ok(sure) = std::panic::catch_unwind(read) else {
                // One page must not cost the whole document: it stays a picture, and a person is told to look at it.
                *eyes = Eyes::open(pdfium.parent().unwrap_or(Path::new("")));
                *page = empty;
                return ocr::keep(picture, page).then_some(false);
            };
            let sure = sure?;
            let ink = picture.data.iter().filter(|&&v| v < 110).count() * 500 > picture.data.len();
            if page.glyphs.is_empty() && ink {
                // Something is there but it is not readable text: leave a visible mark in the document.
                page.images = images;
            }
            Some(if page.glyphs.is_empty() { !ink } else { sure >= ocr::CLEAR })
        };
        let mut see = |picture: &ocr::Picture, page: &mut pdf::Page| {
            let turn = turns.get(&at.get()).copied();
            let mut own = None;
            for _ in 0..turn.unwrap_or(0) {
                own = Some(own.as_ref().unwrap_or(picture).quarter());
                (page.width, page.height) = (page.height, page.width);
            }
            let picture = own.as_ref().unwrap_or(picture);
            let mut name = Pieces::name(&picture.data);
            if turn.is_some() {
                name.push_str("-turned");
            }
            let sure = if let Some((known, sure)) = pieces.get::<(pdf::Page, bool)>(&name) {
                *page = known;
                sure
            } else {
                let Some(sure) = read(picture, page, turn.is_some()) else { return };
                // The page is read to the end only if nobody has stopped it.
                if !shared.cancelled() {
                    pieces.put(&name, &(&*page, sure));
                }
                sure
            };
            clear.push(sure);
            let look = format!("{LOOK}{}", at.get());
            // Without the picture the text is still there, so a failure is not reported.
            if look::page(picture).is_some_and(|small| {
                guard::disk(&shared.data, small.len()).is_ok() && vault.put(id, &look, &small).is_ok()
            }) {
                drawn.push(at.get());
            }
        };
        let mut note = case.clone();
        shared.hold();
        let mut progress = |page: usize, pages: usize| {
            shared.tell(job, Status::Working { step: "pages", page, pages });
            if page < pages {
                shared.hold();
            }
            at.set(page + 1);
            let go = !shared.cancelled();
            if let Some(unread) = note.unread.as_mut().filter(|_| go) {
                (unread.page, unread.pages) = (page, pages);
                let _ = vault.update(id, &note);
            }
            go
        };
        let mut pages = if pdf {
            pdf::read(&self.pdfium, data, see, progress).map_err(|e| match e {
                PdfError::Password => texts::PDF_PASSWORD,
                PdfError::TooLarge => texts::PDF_TOO_LARGE,
                PdfError::NotPdf => texts::PDF_BROKEN,
                PdfError::NoLibrary => texts::PDF_NO_LIBRARY,
            })?
        } else {
            let said = |e| match e {
                ImageError::TooLarge => texts::PICTURE_TOO_LARGE,
                _ => texts::PICTURE_BROKEN,
            };
            let pictures = scan::image_pages(data).map_err(said)?;
            let all = pictures.len();
            self.shared.tell(self.job, Status::Working { step: "pages", page: 0, pages: all });
            let mut pages = Vec::new();
            for picture in pictures {
                let picture = picture.map_err(said)?;
                // Counts as unread until recognition has filled it.
                let mut page = pdf::Page { quality: Quality::Scan, ..pdf::Page::default() };
                see(&picture, &mut page);
                pages.push(page);
                if !progress(pages.len(), all) {
                    break;
                }
            }
            pages
        };
        if self.shared.cancelled() {
            return Err(Stop::Later(String::new()));
        }
        // Scans and screenshots put into an ordinary page. Their text is as doubtful as that of a scanned page.
        let (mut inside, mut poor) = (Vec::new(), Vec::new());
        for (n, page) in pages.iter_mut().enumerate().filter(|(_, p)| p.has_papers()) {
            let name = Pieces::name(&serde_json::to_vec(&*page).unwrap_or_default());
            if let Some(known) = pieces.get::<pdf::Page>(&name) {
                *page = known;
            } else {
                let eyes = eyes.get_or_insert_with(|| Eyes::open(pdfium.parent().unwrap_or(Path::new(""))));
                let Some(eyes) = eyes else { break };
                shared.hold();
                if shared.cancelled() {
                    return Err(Stop::Later(String::new()));
                }
                let whole = page.clone();
                let read = std::panic::AssertUnwindSafe(|| eyes.read_pictures(page));
                if std::panic::catch_unwind(read).is_err() {
                    // The pictures stay pictures.
                    *page = whole;
                    page.papers.clear();
                }
                if self.shared.cancelled() {
                    return Err(Stop::Later(String::new()));
                }
                pieces.put(&name, &*page);
            }
            if page.art.iter().any(|a| !a.text.is_empty()) {
                inside.push(n);
            }
            if page.art.iter().any(|a| !a.text.is_empty() && a.sure.is_none_or(|s| s < ocr::CLEAR)) {
                poor.push(n);
            }
        }
        // Never skip an unreadable page silently: it may contain names.
        let bad: Vec<String> = pages
            .iter()
            .enumerate()
            .filter(|(_, p)| matches!(p.quality, Quality::Scan | Quality::Broken))
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        if !bad.is_empty() {
            return Err(texts::unreadable_pages(&bad).into());
        }
        let seen: Vec<usize> = (0..pages.len()).filter(|&i| pages[i].quality == Quality::Seen).collect();
        let blurred: Vec<usize> = seen.iter().zip(&clear).filter(|(_, clear)| !**clear).map(|(i, _)| *i).collect();
        if blurred.len() == pages.len() && pages.iter().all(|p| p.glyphs.len() < 20) {
            return Err(texts::BLURRED.into());
        }
        let (package, origins) = layout::traced(&pages);
        let paragraphs = package.paragraphs().map_err(|_| Stop::Later(texts::NOT_SAVED.into()))?;
        let lengths: Vec<usize> =
            paragraphs.iter().map(|p| p.text.chars().filter(|c| !c.is_whitespace()).count()).collect();
        let filled: Vec<bool> = lengths.iter().map(|n| *n > 0).collect();
        let begins = |page: usize| -> usize { layout::begins(&origins, page) };
        // Pictures at the top of a page have no letters, but they belong to it.
        let top = |first: usize| lengths[..first].iter().rposition(|n| *n > 0).map_or(0, |i| i + 1);
        let looks = drawn.iter().map(|&n| (n, top(begins(n - 1).min(lengths.len()))));
        let starts = (0..pages.len()).map(|n| top(begins(n).min(lengths.len()))).collect();
        Ok(Converted {
            starts,
            poor: blurred.iter().chain(&poor).map(|n| n + 1).collect(),
            looks: looks.collect(),
            file: package.write().map_err(|_| Stop::Later(texts::NOT_SAVED.into()))?,
            seen: seen.iter().chain(&inside).map(|i| i + 1).collect::<BTreeSet<_>>().into_iter().collect(),
            unclear: layout::doubtful(&origins, &filled, &blurred),
        })
    }

    /// Finds which document this translation belongs to and prepares the table of spellings.
    fn find_case(&mut self, data: Option<Vec<u8>>, chosen: Option<String>) -> Result<String, String> {
        let stored = data.is_none();
        let data = match (data, &chosen) {
            (Some(data), _) => data,
            (None, Some(id)) => self.vault.get(id, TRANSLATION).map_err(|_| texts::PICK_AGAIN.to_string())?,
            (None, None) => return Err(texts::PICK_AGAIN.into()),
        };
        let sent = Package::read(&data).map_err(not_word)?;
        let mut best: Option<(f32, String, Case)> = None;
        for (id, case) in self.vault.list().map_err(|_| texts::GONE.to_string())? {
            if chosen.as_ref().is_some_and(|c| *c != id) {
                continue;
            }
            // The newest file first: an earlier one must fit better to be taken.
            let now = std::iter::once((&case.replacements, case.base.as_ref()));
            let earlier = case.earlier.iter().rev().map(|list| (list, None));
            let frozen = case.frozen.iter().rev().map(|(list, patches)| (list, Some(patches)));
            for (list, base) in now.chain(earlier).chain(frozen) {
                if list.is_empty() {
                    continue;
                }
                let source = Source { package: &sent, paragraphs: &[], replacements: list, lang: case.lang };
                let score = restore::likeness(&source, &sent).unwrap_or(0.0);
                if best.as_ref().is_none_or(|(b, ..)| score > *b) {
                    let mut fitting = case.clone();
                    fitting.replace(list.clone());
                    fitting.base = base.cloned();
                    best = Some((score, id.clone(), fitting));
                }
            }
        }
        let Some((_, id, case)) = best.filter(|(score, ..)| *score >= 0.3) else {
            return Err(texts::STRANGER.into());
        };
        if case.light {
            return Err(texts::EMPTIED.into());
        }
        let to = {
            let patches = case.base.as_ref().unwrap_or(&case.patches);
            let own =
                corrected(&self.vault, &id, &case, patches).and_then(|p| p.paragraphs().map_err(|_| String::new()));
            let own = own.ok().filter(|ps| in_place(&case.replacements, ps)).unwrap_or_default();
            let ps = &own[..];
            let source = Source { package: &sent, paragraphs: ps, replacements: &case.replacements, lang: case.lang };
            restore::language_of(&source, &sent).map_err(not_word)?
        };
        if !stored && !self.shared.cancelled() {
            // From here on closing the program loses nothing.
            let _guard = lock(&self.shared.edit);
            let mut fresh = self.vault.case(&id).map_err(|_| texts::GONE.to_string())?;
            guard::disk(&self.shared.data, data.len()).map_err(|_| texts::NO_DISK.to_string())?;
            self.vault.put(&id, TRANSLATION, &data).map_err(|_| texts::NOT_SAVED.to_string())?;
            fresh.returned = true;
            self.vault.update(&id, &fresh).map_err(|_| texts::NOT_SAVED.to_string())?;
        }
        let known: BTreeSet<(Kind, String)> = case.replacements.iter().map(|r| (r.kind, r.original.clone())).collect();
        let same = case
            .spellings
            .as_ref()
            .is_some_and(|(l, list)| *l == to && list.iter().all(|s| known.contains(&(s.kind, s.original.clone()))));
        // The person has already edited the table for this language: keep the edits.
        let list = if same {
            case.spellings.as_ref().map(|(_, list)| list.clone()).unwrap_or_default()
        } else {
            let phrases = case.replacements.iter().any(|r| {
                r.kind == Kind::Position
                    || !r.original.chars().any(|c| c.is_ascii_digit())
                        && matches!(r.kind, Kind::Date | Kind::Amount | Kind::Number)
            });
            let list = if phrases && case.lang != to && self.awake().is_ok() {
                self.step("matching", 0, 0);
                let mut mind = Steady::new(&mut self.mind, &self.wake, &self.shared);
                restore::spellings(&case.replacements, case.lang, to, &mut mind)
            } else {
                restore::spellings(&case.replacements, case.lang, to, &mut restore::NoPhrases)
            };
            if self.shared.cancelled() {
                // A table made in haste would look like the person's own next time.
                return Err(String::new());
            }
            // The table is made anew because some of the originals changed: what the person wrote for the rest stays.
            let mut list = list;
            if let Some((_, old)) = case.spellings.as_ref().filter(|(l, _)| *l == to) {
                for s in &mut list {
                    if let Some(o) = old.iter().find(|o| (o.kind, &o.original) == (s.kind, &s.original)) {
                        s.clone_from(o);
                    }
                }
            }
            list
        };
        {
            let _guard = lock(&self.shared.edit);
            let mut fresh = self.vault.case(&id).map_err(|_| texts::GONE.to_string())?;
            let known = fresh.earlier.iter().chain(fresh.frozen.iter().map(|(list, _)| list));
            if fresh.replacements != case.replacements && !known.into_iter().any(|list| *list == case.replacements) {
                return Err(texts::REVIEW_CHANGED.into());
            }
            if !same || fresh.replacements != case.replacements {
                fresh.replace(case.replacements.clone());
                fresh.base.clone_from(&case.base);
                fresh.spellings = Some((to, list));
                self.vault.update(&id, &fresh).map_err(|_| texts::NOT_SAVED.to_string())?;
            }
        }
        Ok(id)
    }
}

/// Starts the real model: on the GPU first, on the CPU if that fails.
pub fn wake(binary: PathBuf, model: PathBuf, device: Option<String>) -> Wake {
    Box::new(move |stop, plain| {
        // A model that does not fit makes the whole computer stand still.
        let size = std::fs::metadata(&model).map_or(0, |m| m.len());
        if !guard::memory_for(size) {
            return Err(FindError::NoMemory);
        }
        let threads = speed::now().model_threads();
        let start = |gpu: bool| {
            let device = if gpu { device.as_deref() } else { Some("none") };
            Server::start(&Options { binary: &binary, model: &model, device, gpu, threads, stop: Arc::clone(stop) })
        };
        let server = if plain {
            start(false)?
        } else {
            match start(true) {
                Err(_) if !stop.load(Ordering::Relaxed) => start(false)?,
                other => other?,
            }
        };
        Ok(Box::new(server) as Box<dyn Mind>)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comb;

    /// Found by the test below with many seeds: a letter beside a number was drawn anew and could be the same one.
    #[test]
    fn a_letter_beside_a_number_changes_with_every_seed() {
        let lines = ["№: E 7245", "№: BM H 9562", "№: 9607. B", "№: H 6473 3200 492. 8618"];
        let package = Package::plain(&lines);
        let ps = package.paragraphs().unwrap();
        let mut r = Review { findings: vec![vec![]; ps.len()], ..Review::default() };
        for (i, line) in lines.iter().enumerate() {
            mark(&ps, &mut r, i, 3, line.encode_utf16().count());
        }
        for seed in 0..100 {
            let out = Package::read(&hide::hide(&package, &ps, &r.findings, seed).unwrap().file).unwrap();
            let out: Vec<String> = out.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
            let letter =
                |t: &str| -> Vec<String> { t.split([' ', '.']).filter(|w| w.len() == 1).map(str::to_string).collect() };
            let kept = lines.iter().zip(&out).any(|(a, b)| letter(a) == letter(b));
            assert!(!kept, "seed {seed}: {out:?}");
        }
    }

    /// «Д. Мельников» after «Мельников Дмитрий»: the initial of the real name stays nowhere, however many names there are.
    #[test]
    fn initials_of_a_hidden_person_change() {
        let people = ["Мельников Дмитрий Глебович", "Savchenko Peter", "Гринчук Михаил Петрович", "Rossi Lia"];
        let short = ["Д. Г. Мельников", "Savchenko P.", "М. П. Гринчук", "L. Rossi", "С. Гринчук", "А. Мельников"];
        let package = Package::plain(&[&people[..], &short[..]].concat());
        let ps = package.paragraphs().unwrap();
        let mut r = Review { findings: vec![vec![]; ps.len()], ..Review::default() };
        for (i, p) in ps.iter().enumerate() {
            r.findings[i].push(Finding::new(0..p.text.len(), Kind::Person));
        }
        for seed in 0..50 {
            let h = hide::hide(&package, &ps, &r.findings, seed).unwrap();
            assert!(h.leaks.is_empty() && h.unsure.is_empty(), "seed {seed}");
            let out = Package::read(&h.file).unwrap().paragraphs().unwrap();
            let letters = |t: &str| -> Vec<String> {
                t.split(|c: char| !c.is_alphabetic()).filter(|w| w.chars().count() == 1).map(str::to_string).collect()
            };
            for (old, new) in ps.iter().zip(&out).skip(people.len()) {
                let same = letters(&old.text).into_iter().zip(letters(&new.text)).any(|(a, b)| a == b);
                assert!(!same, "seed {seed}: «{}» in «{}»", old.text, new.text);
            }
        }
    }

    /// When a person hides a place, no word and no number of it stays there, and the file still comes back exactly.
    /// Only prepositions and words of forms may stay. SEEDS and DOCUMENTS make the search longer.
    #[test]
    fn nothing_of_a_value_hidden_by_hand_stays_in_its_place() {
        let languages = [
            ("абвгдежзиклмнопрстуфхыья", "Больной поступил в отделение и получил лечение"),
            ("абвгдеєжзиіїклмнопрстуфья", "Хворий надійшов до відділення та отримав лікування"),
            ("абвгдежзіклмнопрстуўфыья", "Хворы паступіў у аддзяленне і атрымаў лячэнне"),
            ("abcdefghiklmnoprstuvw", "The patient was admitted to the ward and received treatment"),
            ("abcdefghilmnopqrstuvz", "Il paziente è stato ricoverato e ha ricevuto le cure"),
        ];
        let more = |name: &str, usual: u64| std::env::var(name).ok().and_then(|n| n.parse().ok()).unwrap_or(usual);
        let (seeds, documents) = (more("SEEDS", 2), more("DOCUMENTS", 6));
        let tokens = |t: &str| -> Vec<String> {
            t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
        };
        let (mut bad, mut looked, mut refused) = (vec![], 0, 0);
        for (letters, sentence) in languages {
            let letters: Vec<char> = letters.chars().collect();
            for document in 0..documents {
                // The same values every time: a failure can be repeated.
                let mut state = document + 1;
                let mut dice = |n: usize| {
                    state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    (state >> 33) as usize % n
                };
                let values: Vec<String> = (0..8)
                    .map(|_| {
                        let mut value = String::new();
                        for at in 0..1 + dice(5) {
                            if at > 0 {
                                value.push_str([" ", " ", " ", ", ", "-", ". "][dice(6)]);
                            }
                            let word: String = (0..1 + dice(8)).map(|_| letters[dice(letters.len())]).collect();
                            let (first, rest) = word.split_at(word.chars().next().map_or(0, char::len_utf8));
                            value.push_str(&match dice(6) {
                                0 | 1 => word,
                                2 | 3 => first.to_uppercase() + rest,
                                4 => word.to_uppercase(),
                                _ => (1 + dice(9_999)).to_string(),
                            });
                        }
                        value
                    })
                    .collect();
                let lines: Vec<String> =
                    std::iter::once(sentence.to_string()).chain(values.iter().map(|v| format!("№: {v}"))).collect();
                let package = Package::plain(&lines.iter().map(String::as_str).collect::<Vec<_>>());
                let ps = package.paragraphs().unwrap();
                let mut r = Review { findings: vec![vec![]; ps.len()], ..Review::default() };
                for (i, p) in ps.iter().enumerate().skip(1) {
                    mark(&ps, &mut r, i, 3, p.text.encode_utf16().count());
                }
                hide_all(&ps, &mut r);
                for seed in 0..seeds {
                    let h = hide::hide(&package, &ps, &r.findings, seed).unwrap();
                    // The program does not hand this file out.
                    if !h.leaks.is_empty() {
                        refused += 1;
                        continue;
                    }
                    if !h.unsure.is_empty() || h.unchecked {
                        bad.push(format!("document {document}, seed {seed}: {:?} do not come back", h.unsure));
                    }
                    let out = Package::read(&h.file).unwrap().paragraphs().unwrap();
                    for (i, value) in values.iter().enumerate() {
                        // «г У» is one word written with blanks: one letter of it may be met by chance.
                        let solid = |t: &str| if comb::is_loose(value) { comb::solid(t) } else { t.to_string() };
                        let (old, new) = (tokens(&solid(value)), tokens(&solid(&out[i + 1].text)));
                        let lower: Vec<String> = new.iter().map(|w| w.to_lowercase()).collect();
                        for (at, word) in old.iter().enumerate().filter(|(_, w)| !crate::mock::stays(w)) {
                            looked += 1;
                            let word = word.to_lowercase();
                            // One or two characters are met by chance: they are compared only at their own place.
                            let short = word.chars().count() < 3;
                            if if short { old.len() == new.len() && lower[at] == word } else { lower.contains(&word) } {
                                let kinds: Vec<Kind> = r.findings[i + 1].iter().map(|f| f.kind).collect();
                                bad.push(format!(
                                    "document {document}, seed {seed}: «{word}» of «{value}» in {new:?} {kinds:?}"
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} of {looked}:\n{}", bad.len(), bad.join("\n"));
        assert!(looked > 500 && refused * 10 < looked, "{looked} words, {refused} files refused");
        println!("{looked} words, {refused} files refused");
    }

    struct Fake;
    impl Finder for Fake {
        fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
            let known = [(Kind::Person, "Зуев Игорь Павлович"), (Kind::City, "Минск"), (Kind::Position, "нотариус")];
            Ok(known.iter().filter(|(_, t)| page.contains(t)).map(|(k, t)| (*k, t.to_string())).collect())
        }
    }
    impl Mind for Fake {}
    impl Phrases for Fake {
        fn translate(&mut self, text: &str, _: Lang, _: Lang) -> Option<String> {
            (text == "сто двадцать").then(|| "centoventi".to_string())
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
        std::fs::create_dir_all(dir.join("data")).unwrap();
        // Most tests look at the whole way, with nothing left visible.
        Settings { open: Some(BTreeSet::new()), ..Settings::default() }.save(&dir.join("data")).unwrap();
        let desk = Desk::new(
            &dir.join("data"),
            &[dir.join("Ширма")],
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
            for _ in 0..6000 {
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
        "😀 Продавец Зуев Игорь Павлович и его Ромашка заключили договор",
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
        impl Mind for Dead {}
        // Crashes every time on the graphics card, works without it.
        let wake: Wake = Box::new(|_, plain| Ok(if plain { Box::new(Fake) as Box<dyn Mind> } else { Box::new(Dead) }));
        let shared = Shared::default();
        let mut mind = None;
        let mut finder = Steady::new(&mut mind, &wake, &shared);
        assert_eq!(finder.find("Минск").unwrap(), [(Kind::City, "Минск".to_string())]);
        shared.cancel.store(true, Ordering::Relaxed);
        let mut finder = Steady::new(&mut mind, &wake, &shared);
        assert!(finder.find("Минск").is_err(), "Cancel stops the work");
    }

    #[test]
    fn a_word_shared_with_hidden_data_is_asked_about_once() {
        let t = table("asked");
        let id = t.open(&[
            "Ромашка позову: 500 грн",
            "Оцінювач ПП «Точна Ромашка», Мінськ",
            "Ромашка договору та ромашка послуг",
        ]);
        t.ok("keep_all", json!({ "id": id }));
        let first = t.ok("save", json!({ "id": id }));
        assert_eq!((&first["asked"], &first["leaks"]), (&json!(2), &json!([0, 2])), "{first}");
        let review = t.ok("review", json!({ "id": id }));
        assert_eq!(pieces(&review, "Doubt").iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["Ромашка", "Ромашка"]);
        // The same words left as ordinary doubts do not switch the warning off.
        t.desk.change(&id, |_, r| r.warned.clear()).unwrap();
        t.ok("keep_all", json!({ "id": id }));
        assert_eq!(t.ok("save", json!({ "id": id }))["asked"], json!(2));
        // Left as it is after the warning: the program does not ask again.
        t.ok("keep", json!({"id": id, "paragraph": 0, "from": 0}));
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]);
        assert!(out[0].starts_with("Ромашка позову") && !out[1].contains("Точна"), "{out:?}");
        // Changed their mind: hidden everywhere.
        t.ok("hide", json!({"id": id, "paragraph": 0, "from": 0, "to": 7}));
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]);
        assert!(!out.concat().contains("Ромашка"), "{out:?}");
    }

    #[test]
    fn hiding_all_leaves_no_part_of_a_doubt() {
        let ps = Package::plain(&["Банк Лесной Двор и Двор"]).paragraphs().unwrap();
        let at = |w: &str| ps[0].text.find(w).map(|i| i..i + w.len()).unwrap();
        // The short word is marked first and touches the long doubt.
        let mut r = Review {
            findings: vec![vec![]],
            doubts: vec![(0, at("Двор")), (0, at("Лесной Двор"))],
            ..Review::default()
        };
        hide_all(&ps, &mut r);
        let long = at("Лесной Двор");
        assert!(r.doubts.is_empty());
        assert!(r.findings[0].iter().any(|f| f.range.start <= long.start && f.range.end >= long.end), "{r:?}");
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
        for secret in ["Минск", "Зуев", "Ромашка", "187 500"] {
            assert!(!masked.concat().contains(secret), "{secret}: {masked:?}");
        }
        let home = t.ok("home", json!({}));
        assert_eq!((&home["cases"][0]["state"], &home["cases"][0]["from"]), (&json!("waiting"), &json!("ru")));

        // A "translation": ordinary words in Italian, mocks as they are.
        let sent: Vec<String> = masked
            .iter()
            .map(|l| {
                l.replace("Город", "Città di").replace("Продавец", "Il venditore").replace("и его", "e la sua ditta")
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
        assert!(rows.iter().all(|r| r["original"] != "нотариус"), "a post stays readable");
        let person = rows.iter().find(|r| r["kind"] == "Person").unwrap();
        t.ok("spell", json!({"id": id, "index": person["index"], "text": "Zuyeu Ihar Paulavich"}));
        let done = t.ok("finish", json!({ "id": id }));
        let out = lines(&done["path"]);
        assert_eq!(out[0], "Città di Minsk, 14.03.2024", "{done}");
        assert!(out[1].contains("Il venditore Zuyeu Ihar Paulavich e la sua ditta"), "{out:?}");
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
        let id = t.open(&["белая Ромашка", "для Ромашки"]);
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

    fn desk(dir: &Path, folders: &[PathBuf], wake: Wake) -> Desk {
        Desk::new(&dir.join("data"), folders, Path::new("missing.so"), wake).unwrap()
    }

    fn write_doc(path: &Path, lines: &[&str]) {
        std::fs::write(path, Package::plain(lines).write().unwrap()).unwrap();
    }

    #[test]
    fn finished_files_go_to_the_next_folder_when_documents_does_not_work() {
        let mut t = table("folders");
        // A file where the folder should be: as unusable as a missing drive.
        std::fs::write(t.dir.join("busy"), b"").unwrap();
        let folders = [t.dir.join("busy").join("Ширма"), t.dir.join("second")];
        t.desk = desk(&t.dir, &folders, Box::new(|_, _| Ok(Box::new(Fake))));
        let id = t.open(&["Город Минск"]);
        let path = PathBuf::from(t.ok("save", json!({ "id": id }))["path"].as_str().unwrap());
        assert!(path.starts_with(&folders[1]) && path.is_file());
        assert!(t.desk.saved(&path));
        assert_eq!(std::fs::read_dir(&folders[1]).unwrap().count(), 1, "no drafts are left");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&path), mode(&folders[1])), (0o600, 0o700));
        }
        // The folder is another one now: the file is still ours, foreign files are not.
        t.desk = desk(&t.dir, &[t.dir.join("third")], Box::new(|_, _| Ok(Box::new(Fake))));
        assert!(t.desk.saved(&path));
        write_doc(&t.dir.join("чужой.docx"), &["x"]);
        assert!(!t.desk.saved(&t.dir.join("чужой.docx")) && !t.desk.saved(&folders[1].join("../чужой.docx")));
    }

    #[test]
    fn folders_that_a_cloud_copies_are_left_out() {
        let p = |s: &str| Some(PathBuf::from(s));
        let data = Path::new("/u/data");
        let end = |list: &[&str]| list.iter().map(|f| Path::new(f).join(texts::APP)).collect::<Vec<_>>();
        assert_eq!(folders(p("/u/Documents"), p("/u"), data, &[]), end(&["/u/Documents", "/u", "/u/data"]));
        assert_eq!(folders(None, None, data, &[PathBuf::new()]), end(&["/u/data"]));
        for cloud in ["/u/OneDrive/Documents", "/u/OneDrive - Contoso/Документы", "/u/onedrive/x"] {
            assert_eq!(folders(p(cloud), p("/u"), data, &[]), end(&["/u", "/u/data"]), "{cloud}");
        }
        let clouds = [PathBuf::from("/D/Cloud")];
        assert_eq!(folders(p("/d/cloud/Documents"), p("/u"), data, &clouds), end(&["/u", "/u/data"]));
        assert_eq!(folders(p("/d/cloudless"), p("/u"), data, &clouds)[0], end(&["/d/cloudless"])[0]);
    }

    /// The marks may change after a file was sent: its translation must still get everything back.
    #[test]
    fn a_translation_of_a_file_saved_earlier_gets_its_data_back() {
        let t = table("earlier");
        let text = [
            "Паспорт МР 2847561, тел. +375 29 184-73-52, палата 7B, койка 12",
            "Поступил в 21:52, боль с 20:47, аллергия с 1988, страниц 62",
        ];
        let id = t.open(&text);
        t.ok("keep_all", json!({ "id": id }));
        let first = lines(&t.ok("save", json!({ "id": id }))["path"]).join("\n");
        for word in ["Паспорт", "палата"] {
            let from = text[0].find(word).unwrap();
            t.ok("hide", json!({"id": id, "paragraph": 0, "from": from, "to": from + word.len()}));
        }
        let second = lines(&t.ok("save", json!({ "id": id }))["path"]).join("\n");
        assert_ne!(first, second);
        for sent in [&first, &second, &first] {
            t.ok("pasted", json!({"text": sent, "id": id}));
            t.wait();
            let done = t.ok("finish", json!({ "id": id }));
            assert_eq!((&done["missing"], &done["guessed"], &done["real"]), (&json!([]), &json!([]), &json!([])));
            assert_eq!(lines(&done["path"]), text);
        }
        // Marks changed and not saved again: the file already sent still counts.
        t.ok("hide", json!({"id": id, "paragraph": 1, "from": 0, "to": "Поступил".len()}));
        t.ok("pasted", json!({"text": first, "id": id}));
        t.wait();
        assert_eq!(lines(&t.ok("finish", json!({ "id": id }))["path"]), text);
    }

    #[test]
    fn a_translation_with_invented_data_left_is_shown_before_it_is_saved() {
        let t = table("look");
        let id = t.open(&["Город Минск, Зуев Игорь Павлович", "Удостоверил нотариус"]);
        t.ok("keep_all", json!({ "id": id }));
        t.ok("hide", json!({"id": id, "paragraph": 0, "from": 13, "to": 32}));
        let masked = lines(&t.ok("save", json!({ "id": id }))["path"]);
        // The translator has changed the surname beyond recognition.
        let surname = masked[0].split(", ").nth(1).unwrap().split(' ').next().unwrap().to_string();
        let sent = masked.join("\n\n").replace(&surname, "Quentin");
        t.ok("pasted", json!({"text": sent, "id": id}));
        t.wait();
        let look = t.ok("finish", json!({ "id": id }));
        assert!(look["path"].is_null() && !look["missing"].as_array().unwrap().is_empty(), "{look}");
        assert_ne!(t.ok("home", json!({}))["cases"][0]["state"], "ready");
        let done = t.ok("finish", json!({"id": id, "seen": true}));
        assert!(lines(&done["path"])[0].contains("Quentin"));
        assert_eq!(done["missing"], look["missing"]);
    }

    #[test]
    fn whole_lines_are_hidden_with_one_command() {
        let t = table("one-button");
        let id = t.open(&["Город Минск, Зуев Игорь Павлович", "Удостоверил нотариус"]);
        t.ok("keep_all", json!({ "id": id }));
        t.ok("hide_lines", json!({"id": id, "paragraphs": [0, 99]}));
        let saved = t.ok("save", json!({"id": id, "anyway": true}));
        let out = lines(&saved["path"]);
        assert!(!["Минск", "Зуев", "Игорь"].iter().any(|w| out[0].contains(w)), "{out:?}");
        assert_eq!((out[1].as_str(), &saved["unsure"]), ("Удостоверил нотариус", &json!([])));
    }

    #[test]
    fn deleting_a_document_deletes_the_files_made_for_it() {
        let t = table("delete");
        let id = t.open(&["Город Минск, Зуев Игорь Павлович", "Удостоверил нотариус"]);
        t.ok("keep_all", json!({ "id": id }));
        let path = |v: Value| PathBuf::from(v["path"].as_str().unwrap());
        let (first, second) = (path(t.ok("save", json!({ "id": id }))), path(t.ok("save", json!({ "id": id }))));
        let masked = lines(&json!(second)).join("\n");
        t.ok("pasted", json!({"text": masked.replace("Удостоверил", "Autenticato dal"), "id": id}));
        t.wait();
        let (done, edited) = (path(t.ok("finish", json!({ "id": id }))), path(t.ok("finish", json!({ "id": id }))));
        write_doc(&edited, &["исправлено руками"]);
        let foreign = first.with_file_name("чужой.docx");
        write_doc(&foreign, &["x"]);
        // One file cannot be deleted: nothing is.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&done, std::fs::Permissions::from_mode(0o400)).unwrap();
            assert_eq!(t.desk.call("delete", &json!({ "id": id })), Err(texts::MADE_LOCKED.to_string()));
            assert!(first.exists() && second.exists() && done.exists() && t.desk.case(&id).is_ok());
            std::fs::set_permissions(&done, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        // The recorded paths were cleared or overwritten meanwhile, the files are still known.
        t.ok("hide", json!({"id": id, "paragraph": 1, "from": 0, "to": 5}));
        t.ok("undo", json!({ "id": id }));
        assert_eq!(t.desk.case(&id).unwrap().masked, None);
        let home = t.ok("delete", json!({ "id": id }));
        assert_eq!(home["cases"], json!([]));
        let message = home["message"].as_str().unwrap();
        assert!(message.contains(edited.to_str().unwrap()) && !message.contains(first.to_str().unwrap()), "{message}");
        assert!(!first.exists() && !second.exists() && !done.exists() && edited.exists() && foreign.exists());
        // Nothing is left: nothing to say.
        let id = t.open(&["Город Минск"]);
        t.ok("save", json!({ "id": id }));
        assert_eq!(t.ok("delete", json!({ "id": id }))["message"], Value::Null);
        // A case of an earlier version knows only the last file: that one goes, and the person is told about the rest.
        let id = t.open(&["Город Минск"]);
        let file = path(t.ok("save", json!({ "id": id })));
        let mut case = t.desk.case(&id).unwrap();
        (case.made, case.tracked) = (vec![], false);
        t.desk.update(&id, &case).unwrap();
        let again = path(t.ok("save", json!({ "id": id })));
        let home = t.ok("delete", json!({ "id": id }));
        assert!(!file.exists() && !again.exists() && home["message"].as_str().unwrap().contains("прежней версии"));
    }

    #[test]
    fn a_document_that_reads_differently_now_is_never_filled_in() {
        let t = table("reading");
        let id = t.open(&["Город Минск, Зуев Игорь Павлович", "Удостоверил нотариус"]);
        t.ok("keep_all", json!({ "id": id }));
        let masked = lines(&t.ok("save", json!({ "id": id }))["path"]).join("\n");
        t.ok("pasted", json!({"text": masked.replace("Удостоверил", "Autenticato dal"), "id": id}));
        t.wait();
        let good = t.desk.case(&id).unwrap();
        let refused = |change: &dyn Fn(&mut Case)| {
            let mut case = good.clone();
            // As in earlier versions, which did not record how the document was read.
            case.reading.clear();
            change(&mut case);
            t.desk.update(&id, &case).unwrap();
            for command in ["review", "finish", "hide_all"] {
                let answer = t.desk.call(command, &json!({ "id": id }));
                assert_eq!(answer, Err(texts::OTHER_VERSION.to_string()), "{command}");
            }
        };
        refused(&|c| c.replacements[0].paragraph = 1);
        refused(&|c| c.replacements[0].paragraph = 99);
        refused(&|c| c.replacements[0].range = 1..4);
        refused(&|c| c.review.findings.insert(0, vec![]));
        refused(&|c| c.review.doubts.push((0, 1..900)));
        refused(&|c| c.review.unchecked.push(0..3));
        refused(&|c| c.reading = "other".into());
        t.desk.update(&id, &good).unwrap();
        t.ok("finish", json!({ "id": id }));
    }

    #[test]
    fn word_files_of_other_kinds_and_with_a_password() {
        let t = table("kinds");
        for name in ["a.docm", "a.dotx", "A.DOCX"] {
            let path = t.dir.join(name);
            write_doc(&path, &["Город Минск"]);
            t.ok("open", json!({ "path": path }));
            assert_eq!(t.wait()["state"], "ready", "{name}");
        }
        assert_eq!(t.desk.call("open", &json!({"path": "a.txt"})), Err(texts::NOT_OPENED.to_string()));
        assert_eq!(t.desk.call("open", &json!({"path": "a.doc"})), Err(texts::NOT_WORD.to_string()));
        // A picture that is not one.
        let path = t.dir.join("a.JPG");
        std::fs::write(&path, "not a picture").unwrap();
        t.ok("open", json!({ "path": path }));
        assert_eq!(t.wait()["message"], texts::PICTURE_BROKEN);
        assert_eq!(t.ok("home", json!({}))["cases"].as_array().unwrap().len(), 3, "nothing is left of it");
        let path = t.dir.join("secret.docx");
        std::fs::write(&path, [0xD0, 0xCF, 0x11, 0xE0, 0, 0]).unwrap();
        t.ok("open", json!({ "path": path }));
        assert_eq!(t.wait()["message"], texts::WORD_PASSWORD);
        assert_eq!(t.desk.call("translated", &json!({ "path": path })), Err(texts::WORD_PASSWORD.to_string()));
    }

    /// Short names and numbers are the easiest to hit by chance.
    #[test]
    fn saving_never_ends_with_nothing_to_ask() {
        let t = table("stuck");
        for n in 0..12 {
            let names = ["Іва", "Оля", "Рим", "Киев", "Минск", "Львов", "Анна", "Зуев"];
            let text: Vec<String> = (0..12)
                .map(|i| format!("{} {} 1{n}{i}45 сумма {}{i}000 грн", names[i % 8], names[(i * 3 + n) % 8], n + 1))
                .collect();
            let id = t.open(&text.iter().map(String::as_str).collect::<Vec<_>>());
            t.desk
                .change(&id, |ps, r| {
                    r.doubts.clear();
                    r.unchecked.clear();
                    for (list, p) in r.findings.iter_mut().zip(ps) {
                        let kind = |w: &str| match w.chars().next() {
                            Some(c) if c.is_ascii_digit() => Some(Kind::Number),
                            Some(c) if c.is_uppercase() => Some(Kind::Person),
                            _ => None,
                        };
                        let all =
                            p.text.split_whitespace().map(|w| (w.as_ptr() as usize - p.text.as_ptr() as usize, w));
                        *list = all.filter_map(|(at, w)| Some(Finding::new(at..at + w.len(), kind(w)?))).collect();
                    }
                })
                .unwrap();
            let s = t.ok("save", json!({ "id": id }));
            assert!(s["path"].is_string() || s["asked"].as_u64() > Some(0), "{s}");
        }
    }

    #[test]
    fn a_very_long_file_name_does_not_stop_the_translation() {
        let dir = table("long");
        let name = texts::translated_name(&"Щ".repeat(120));
        assert!(place(&dir.dir, &name, b"x").is_ok());
    }

    #[test]
    fn cancel_frees_the_program_at_once_and_a_new_document_follows() {
        struct Slow(Arc<AtomicBool>);
        impl Mind for Slow {}
        impl Finder for Slow {
            fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
                if page.contains("долгий") {
                    // Does not look at Cancel for a while, like recognition of a scan.
                    std::thread::sleep(Duration::from_millis(600));
                    if self.0.load(Ordering::Relaxed) {
                        return Err(FindError::Unavailable);
                    }
                }
                Fake.find(page)
            }
        }
        impl Phrases for Slow {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        let mut t = table("cancel");
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|stop, _| Ok(Box::new(Slow(Arc::clone(stop))))));
        let (slow, fast) = (t.dir.join("slow.docx"), t.dir.join("fast.docx"));
        write_doc(&slow, &["долгий документ, Минск"]);
        write_doc(&fast, &["Город Минск"]);
        t.ok("cancel", json!({}));
        for wait in [0, 100, 0] {
            t.ok("open", json!({ "path": slow }));
            assert!(t.desk.call("open", &json!({ "path": fast })).is_err(), "one document at a time");
            std::thread::sleep(Duration::from_millis(wait));
            t.ok("cancel", json!({}));
            t.ok("cancel", json!({}));
            assert_eq!(t.ok("status", json!({}))["state"], "idle");
        }
        t.ok("open", json!({ "path": fast }));
        let s = t.wait();
        assert_eq!(s["state"], "ready", "{s}");
        let home = t.ok("home", json!({}));
        assert_eq!(home["cases"].as_array().unwrap().len(), 1, "a document cancelled before its first page: {home}");
    }

    #[test]
    fn one_page_that_breaks_the_model_does_not_leave_the_rest_unread() {
        struct Fragile;
        impl Mind for Fragile {}
        impl Finder for Fragile {
            fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
                if page.contains("плохая") { Err(FindError::Unavailable) } else { Fake.find(page) }
            }
        }
        impl Phrases for Fragile {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        let wake: Wake = Box::new(|_, _| Ok(Box::new(Fragile)));
        let (cancel, mut mind) =
            (Shared { data: std::env::temp_dir().join("shirma-nowhere"), ..Shared::default() }, None);
        let mut finder = Steady::new(&mut mind, &wake, &cancel);
        for _ in 0..3 {
            assert!(finder.find("плохая").is_err());
            assert_eq!(finder.find("Минск").unwrap().len(), 1);
        }
    }

    #[test]
    fn a_model_killed_between_steps_still_translates_numbers_in_words() {
        struct Killed;
        impl Mind for Killed {
            fn alive(&mut self) -> bool {
                false
            }
        }
        impl Finder for Killed {
            fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
                Fake.find(page)
            }
        }
        impl Phrases for Killed {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        let mut t = table("killed");
        let starts = std::sync::atomic::AtomicUsize::new(0);
        let wake: Wake = Box::new(move |_, _| {
            Ok(if starts.fetch_add(1, Ordering::Relaxed) == 0 {
                Box::new(Killed) as Box<dyn Mind>
            } else {
                Box::new(Fake)
            })
        });
        t.desk = desk(&t.dir, &[t.dir.join("out")], wake);
        let id = t.open(&["Удостоверил Зуев Игорь Павлович в городе Минск за сто двадцать рублей"]);
        t.ok("keep_all", json!({ "id": id }));
        let masked = lines(&t.ok("save", json!({ "id": id }))["path"]).concat();
        let sent = masked
            .replace("Удостоверил", "Autenticato dal")
            .replace("в городе", "nella città di")
            .replace(" за ", " per il prezzo di ")
            .replace("рублей", "rubli della repubblica, con la firma apposta davanti al notaio del comune");
        t.ok("pasted", json!({"text": sent, "id": id}));
        assert_eq!(t.wait()["state"], "ready");
        let rows = t.ok("spellings", json!({ "id": id }))["rows"].to_string();
        assert!(rows.contains("centoventi"), "{rows}");
    }

    #[test]
    fn a_panic_is_answered_and_the_next_document_works() {
        struct Bomb;
        impl Mind for Bomb {}
        impl Finder for Bomb {
            fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
                assert!(!page.contains("бомба"), "test");
                Fake.find(page)
            }
        }
        impl Phrases for Bomb {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        let mut t = table("panic");
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Bomb))));
        let path = t.dir.join("b.docx");
        write_doc(&path, &["тут бомба Хутора"]);
        t.ok("open", json!({ "path": path }));
        assert_eq!(t.wait()["message"], texts::CRASHED);
        let id = t.open(&["Город Минск"]);
        // A case whose marks do not match the document: the window must still get an answer.
        let mut case = t.desk.case(&id).unwrap();
        case.review.findings.push(vec![]);
        t.desk.update(&id, &case).unwrap();
        assert_eq!(t.desk.call("review", &json!({ "id": id })), Err(texts::OTHER_VERSION.to_string()));
        assert_eq!(guarded(|| panic!("test")), Err(texts::CRASHED.to_string()));
        t.ok("home", json!({}));
    }

    #[test]
    fn commands_in_a_wrong_order_are_refused_in_words() {
        let t = table("order");
        let id = t.open(&["Город Минск, Зуев Игорь Павлович", "Удостоверил нотариус"]);
        for command in ["spellings", "spell", "finish", "translated", "pasted", "nonsense"] {
            assert!(t.desk.call(command, &json!({ "id": id })).is_err(), "{command}");
        }
        for command in ["show", "keep", "hide", "undo", "checked"] {
            t.ok(command, json!({ "id": id }));
        }
        t.ok("keep_all", json!({ "id": id }));
        let masked = lines(&t.ok("save", json!({ "id": id }))["path"]).join("\n");
        t.ok("pasted", json!({"text": masked.replace("Удостоверил", "Autenticato dal"), "id": id}));
        assert_eq!(t.wait()["state"], "ready");
        t.ok("finish", json!({ "id": id }));
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "ready");
        // The marks change after the translation: the old translation must not come out with mocks inside.
        t.ok("show", json!({"id": id, "paragraph": 0, "from": 6}));
        assert_eq!(t.desk.call("finish", &json!({ "id": id })), Err(texts::PICK_AGAIN.to_string()));
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "review", "there is no file to show");
        t.ok("delete", json!({ "id": id }));
        for command in ["review", "save", "finish", "delete", "undo", "keep_all"] {
            assert!(t.desk.call(command, &json!({ "id": id })).is_err(), "{command} after deleting");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_reading_that_could_not_be_saved_is_not_lost() {
        use std::os::unix::fs::PermissionsExt;
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        struct Counting(Arc<std::sync::atomic::AtomicUsize>, PathBuf);
        impl Mind for Counting {}
        impl Finder for Counting {
            fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
                self.0.fetch_add(1, Ordering::Relaxed);
                // The disk becomes unusable during the reading.
                for case in std::fs::read_dir(&self.1).unwrap().flatten() {
                    std::fs::set_permissions(case.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
                }
                Fake.find(page)
            }
        }
        impl Phrases for Counting {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        let mut t = table("unsaved");
        let (count, cases) = (Arc::clone(&reads), t.dir.join("data").join("cases"));
        let held = cases.clone();
        t.desk = desk(
            &t.dir,
            &[t.dir.join("out")],
            Box::new(move |_, _| Ok(Box::new(Counting(Arc::clone(&count), held.clone())))),
        );
        let path = t.dir.join("договор.docx");
        write_doc(&path, &["Рядом был Минск"]);
        t.ok("open", json!({ "path": path }));
        assert_eq!(t.wait()["message"], texts::NOT_SAVED);
        // Still unusable.
        t.ok("open", json!({ "path": path }));
        assert_eq!(t.wait()["message"], texts::NOT_SAVED);
        for case in std::fs::read_dir(&cases).unwrap().flatten() {
            std::fs::set_permissions(case.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        t.ok("open", json!({ "path": path }));
        assert_eq!(t.wait()["state"], "ready");
        assert_eq!(reads.load(Ordering::Relaxed), 1, "read once");
        std::fs::remove_file(&path).unwrap();
        t.ok("open", json!({ "path": path }));
        assert_eq!(t.wait()["message"], texts::SOURCE_GONE);
    }

    fn words_of(review: &Value, kind: &str) -> Vec<String> {
        pieces(review, kind).into_iter().map(|x| x.2).collect()
    }

    #[test]
    fn whole_lines_hidden_by_hand_keep_no_word_and_come_back() {
        let t = table("lines");
        let text = [
            "Покупатель Рябоконь Вера, квартира 14, ключ у соседки Клары Львовны",
            "вторая строка: пароль Барсик2019 и Ольха",
            "Прочее остаётся как есть",
        ];
        let id = t.open(&text);
        let end = |l: &str| l.encode_utf16().count();
        t.ok(
            "hide",
            json!({"id": id, "parts": [
                {"paragraph": 0, "from": 0, "to": end(text[0])},
                {"paragraph": 1, "from": 0, "to": end(text[1])},
            ]}),
        );
        t.ok("hide_all", json!({ "id": id }));
        t.ok("checked", json!({ "id": id }));
        let masked = lines(&t.ok("save", json!({ "id": id }))["path"]);
        for word in ["Рябоконь", "Вера", "соседки", "Клары", "Львовны", "Барсик", "Ольха"]
        {
            assert!(!masked.concat().contains(word), "{word}: {masked:?}");
        }
        assert_eq!(masked[2], text[2]);
        t.ok("pasted", json!({"text": masked.join("\n"), "id": id}));
        t.wait();
        let back = t.ok("finish", json!({ "id": id }));
        assert_eq!(lines(&back["path"]), text, "{back}");
    }

    #[test]
    fn a_selection_over_several_paragraphs_is_one_step() {
        let t = table("selection");
        let id = t.open(&["Город Минск", "снова Минск и Борисов", "Зуев Игорь Павлович", "ещё Борисов"]);
        let parts = json!([{"paragraph": 0, "from": 0, "to": 11}, {"paragraph": 1, "from": 0, "to": 9}, {"paragraph": 2, "from": 5, "to": 7}]);
        let r = t.ok("show", json!({"id": id, "parts": parts}));
        assert!(words_of(&r, "City").is_empty() && words_of(&r, "Person").is_empty(), "{r}");
        let r = t.ok("undo", json!({ "id": id }));
        assert_eq!((words_of(&r, "City").len(), words_of(&r, "Person").len(), &r["undo"]), (2, 1, &json!(false)));
        // «Борисов» is hidden in the selection and everywhere else.
        let parts = json!([{"paragraph": 1, "from": 14, "to": 21}, {"paragraph": 0, "from": 0, "to": 5}]);
        let r = t.ok("hide", json!({"id": id, "parts": parts}));
        assert_eq!(words_of(&r, "Other"), ["Город", "Борисов", "Борисов"]);
        let r = t.ok("undo", json!({ "id": id }));
        assert!(words_of(&r, "Other").is_empty());
        for parts in [json!([]), json!([{}]), json!([{"paragraph": 99, "from": 0, "to": 1}]), json!([5])] {
            t.ok("show", json!({"id": id, "parts": parts}));
            t.ok("hide", json!({"id": id, "parts": parts}));
        }
    }

    #[test]
    fn a_kind_can_stay_visible_and_the_choice_is_remembered() {
        let mut t = table("kinds-off");
        let text =
            ["Город Минск, 14.03.2024, Зуев Игорь Павлович", "снова 14.03.2024 и 15.03.2024, Зуев Игорь Павлович"];
        let id = t.open(&text);
        t.ok("keep_all", json!({ "id": id }));
        let count = |r: &Value, name: &str| {
            let row = r["kinds"].as_array().unwrap().iter().find(|k| k["name"] == name).unwrap().clone();
            (row["count"].as_u64().unwrap(), row["on"].as_bool().unwrap())
        };
        let r = t.ok("kind", json!({"id": id, "name": "Date", "on": true}));
        assert_eq!((count(&r, "Date"), count(&r, "Person"), count(&r, "Address")), ((2, true), (1, true), (1, true)));
        let r = t.ok("kind", json!({"id": id, "name": "Date", "on": false}));
        assert_eq!((count(&r, "Date"), words_of(&r, "Date").len()), ((2, false), 3), "still marked, but lightly");
        assert!(r["paragraphs"][0]["pieces"].to_string().contains("\"open\":true"), "{r}");
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]).concat();
        assert!(out.matches("14.03.2024").count() == 2 && out.contains("15.03.2024") && !out.contains("Зуев"), "{out}");
        // One of the dates is hidden by hand, by a click inside it: it is hidden everywhere, whatever the switch says.
        let r = t.ok("hide", json!({"id": id, "paragraph": 0, "from": 13, "to": 15}));
        assert_eq!(r["paragraphs"].to_string().matches("\"open\":true").count(), 1);
        t.ok("keep_all", json!({ "id": id }));
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]).concat();
        assert!(!out.contains("14.03.2024") && out.contains("15.03.2024"), "{out}");
        // The next document begins with the same choice, also after a restart.
        let next = t.open(&text);
        assert_eq!(count(&t.ok("review", json!({ "id": next })), "Date"), (2, false));
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Fake))));
        assert!(t.desk.shared.open_kinds().contains(&Kind::Date));
        // Undoing a switch takes the choice back too.
        t.ok("kind", json!({"id": next, "name": "Date", "on": true}));
        assert!(!t.desk.shared.open_kinds().contains(&Kind::Date));
        t.ok("undo", json!({ "id": next }));
        assert!(t.desk.shared.open_kinds().contains(&Kind::Date));
        assert!(t.desk.call("kind", &json!({"id": next, "name": "Other", "on": false})).is_err());
        // Nobody has chosen yet: dates, posts and plain numbers stay visible, so the translation makes sense.
        let fresh = desk(&t.dir.join("fresh"), &[], Box::new(|_, _| Ok(Box::new(Fake))));
        assert_eq!(fresh.shared.open_kinds(), [Kind::Date, Kind::Position, Kind::Number].into());
    }

    #[test]
    fn a_click_on_a_letter_means_the_whole_spaced_word() {
        let t = table("spaced");
        let id = t.open(&["Лист первый: Ш Е М Я К А, второй", "а здесь Шемяка пришёл"]);
        // The third letter is clicked.
        t.ok("hide", json!({"id": id, "paragraph": 0, "from": 17, "to": 18}));
        t.ok("hide_all", json!({ "id": id }));
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]);
        assert!(!out[0].contains("Ш Е М Я К А") && out[0].ends_with(", второй"), "{out:?}");
        assert!(!out[1].contains("Шемяка"), "{out:?}");
        assert_eq!(out[0].chars().count(), "Лист первый: Ш Е М Я К А, второй".chars().count());
        // Left visible by a decision: it is saved as it was.
        let id = t.open(&["Лист первый: Ш Е М Я К А, второй"]);
        let r = t.ok("review", json!({ "id": id }));
        assert_eq!(words_of(&r, "Doubt").len() + words_of(&r, "Person").len(), 1, "{r}");
        t.ok("keep_all", json!({ "id": id }));
        t.ok("save", json!({ "id": id }));
    }

    #[test]
    fn a_case_of_an_earlier_version_reads_its_boxes_as_before() {
        let t = table("boxes");
        let mut package = Package::plain(&["Зуев Игорь Павлович", "BOXES", "Конец"]);
        let cell = |c: char| format!("<w:tc><w:p><w:r><w:t>{c}</w:t></w:r></w:p></w:tc>");
        let row: String = "ШЕМЯКА".chars().map(cell).collect();
        let xml = package.part_str("word/document.xml").unwrap().to_string();
        let at = xml.find("BOXES").unwrap();
        let (from, to) = (xml[..at].rfind("<w:p>").unwrap(), at + xml[at..].find("</w:p>").unwrap() + "</w:p>".len());
        let table_xml = format!("<w:tbl><w:tr>{row}</w:tr></w:tbl>");
        package.set("word/document.xml", [&xml[..from], &table_xml, &xml[to..]].concat().into_bytes());
        let path = t.dir.join("бланк.docx");
        std::fs::write(&path, package.write().unwrap()).unwrap();
        t.ok("open", json!({ "path": path }));
        let id = t.wait()["id"].as_str().unwrap().to_string();
        let r = t.ok("review", json!({ "id": id }));
        assert!(r["paragraphs"].to_string().contains("ШЕМЯКА"), "{r}");
        // The record of version 0.4.0 has no such field, and its marks count every box as a paragraph.
        let mut case = t.desk.case(&id).unwrap();
        assert!(case.combs);
        case.combs = false;
        t.desk.update(&id, &case).unwrap();
        let old = t.desk.package(&id, &case, &[]).unwrap().paragraphs().unwrap();
        assert_eq!(old.iter().filter(|p| p.text.chars().count() == 1).count(), 6);
    }

    #[test]
    fn hidden_words_inside_a_visible_kind_stay_hidden() {
        let t = table("inside");
        let id = t.open(&["Зуев Игорь Павлович", "живёт: ул. Зуева, д. 5"]);
        // The street is an address and has the surname of a hidden person: it opens only when both kinds are off.
        t.ok("kind", json!({"id": id, "name": "Address", "on": false}));
        t.ok("keep_all", json!({ "id": id }));
        assert!(!lines(&t.ok("save", json!({ "id": id }))["path"]).concat().contains("Зуев"));
        let r = t.ok("kind", json!({"id": id, "name": "Person", "on": false}));
        assert!(r["paragraphs"].to_string().contains("ул. Зуева, д. 5"), "{r}");
    }

    #[test]
    fn the_text_can_be_corrected_and_the_marks_stay() {
        let t = table("correct");
        let text = ["😀 Зуев Игорь Павлович, г. Минск, тел. +375 29 184-73-5", "Зуев Игорь Павлович и Минск", "Конец"];
        let id = t.open(&text);
        t.ok("keep_all", json!({ "id": id }));
        let marks = |r: &Value| (words_of(r, "Person"), words_of(r, "City"));
        let was = marks(&t.ok("review", json!({ "id": id })));
        let fixed = "Скан: 😀 Зуев Игорь Петрович, г. Минск, тел. +375 29 184-73-52, счёт 88120045571, Минск";
        let r = t.ok("edit", json!({"id": id, "paragraph": 0, "text": fixed}));
        let line: String =
            r["paragraphs"][0]["pieces"].as_array().unwrap().iter().map(|x| x["text"].as_str().unwrap()).collect();
        assert_eq!(line, fixed);
        assert_eq!(words_of(&r, "Person"), ["Зуев Игорь Петрович", "Зуев Игорь Павлович"]);
        assert_eq!(r["paragraphs"][0]["pieces"].to_string().matches("Минск").count(), 2);
        assert_eq!(
            words_of(&r, "City").len() + words_of(&r, "Address").len(),
            3,
            "a hidden word typed anew is hidden: {r}"
        );
        // The corrected document is saved, and its translation gets the corrected data back.
        t.ok("keep_all", json!({ "id": id }));
        let saved = t.ok("save", json!({ "id": id }));
        let masked = lines(&saved["path"]).join("\n");
        for secret in ["Зуев", "Петрович", "Минск", "184-73-52", "88120045571"] {
            assert!(!masked.contains(secret), "{secret}: {masked}");
        }
        t.ok("pasted", json!({"text": masked, "id": id}));
        assert_eq!(t.wait()["state"], "ready");
        let done = t.ok("finish", json!({ "id": id }));
        assert_eq!(lines(&done["path"]), [fixed, text[1], text[2]]);
        // A correction after sending: the old translation still gets everything back, in the new spelling.
        t.ok("edit", json!({"id": id, "paragraph": 1, "text": "Вот Зуев Игорь Львович и Минск"}));
        t.ok("pasted", json!({"text": masked, "id": id}));
        assert_eq!(t.wait()["state"], "ready");
        let out = lines(&t.ok("finish", json!({ "id": id }))["path"]);
        assert!(out[1].contains("Зуев Игорь Львович") && out[1].contains("Минск"), "{out:?}");
        // A word that has been sent is deleted: the file sent earlier comes back to the text it was made from.
        t.ok("edit", json!({"id": id, "paragraph": 1, "text": "Вот и Минск"}));
        for _ in 0..2 {
            t.ok("pasted", json!({"text": masked, "id": id}));
            assert_eq!(t.wait()["state"], "ready");
            let out = lines(&t.ok("finish", json!({ "id": id }))["path"]);
            assert_eq!(out[1], "Зуев Игорь Львович и Минск");
            assert_eq!(t.ok("review", json!({ "id": id }))["paragraphs"].as_array().unwrap().len(), 3);
        }
        // Step by step back to the text as it was read.
        while t.ok("review", json!({ "id": id }))["undo"] == true {
            t.ok("undo", json!({ "id": id }));
        }
        let r = t.ok("review", json!({ "id": id }));
        assert_eq!(marks(&r), was);
        assert!(t.desk.case(&id).unwrap().patches.is_empty());
        t.ok("keep_all", json!({ "id": id }));
        t.ok("pasted", json!({"text": masked, "id": id}));
        t.wait();
        let out = lines(&t.ok("finish", json!({ "id": id }))["path"]);
        assert!(out[1].contains("Зуев Игорь Павлович"), "{out:?}");
    }

    #[test]
    fn corrections_survive_a_restart_and_strange_ones_are_refused() {
        let mut t = table("corrections");
        let id = t.open(&["Город Минск <&>", "а\tб", "Конец"]);
        t.ok("edit", json!({"id": id, "paragraph": 0, "text": "Град Минск <&> \"да\"\u{7}"}));
        t.ok("edit", json!({"id": id, "paragraph": 1, "text": "аб\tбв"}));
        assert_eq!(
            t.desk.call("edit", &json!({"id": id, "paragraph": 1, "text": "аб бв"})),
            Err(texts::LINES_CHANGED.to_string())
        );
        assert!(t.desk.call("edit", &json!({"id": id, "paragraph": 99, "text": "x"})).is_err());
        // Nothing changed: nothing to undo.
        let steps = lock(&t.desk.shared.history).len();
        t.ok("edit", json!({"id": id, "paragraph": 2, "text": "Конец"}));
        assert_eq!(lock(&t.desk.shared.history).len(), steps);
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Fake))));
        let r = t.ok("review", json!({ "id": id }));
        assert_eq!(words_of(&r, "City"), ["Минск"]);
        t.ok("keep_all", json!({ "id": id }));
        let out = lines(&t.ok("save", json!({ "id": id }))["path"]);
        assert!(out[0].starts_with("Град ") && out[0].ends_with(" <&> \"да\"") && out[1] == "аб\tбв", "{out:?}");
        // Everything can be deleted from a paragraph and brought back.
        let r = t.ok("edit", json!({"id": id, "paragraph": 2, "text": ""}));
        assert_eq!(r["paragraphs"].as_array().unwrap().len(), 2);
        assert_eq!(t.ok("undo", json!({ "id": id }))["paragraphs"].as_array().unwrap().len(), 3);
        // The stored document is not the one that was corrected.
        let mut case = t.desk.case(&id).unwrap();
        case.patches[0].old = "другое".into();
        t.desk.update(&id, &case).unwrap();
        assert_eq!(t.desk.call("review", &json!({ "id": id })), Err(texts::OTHER_VERSION.to_string()));
    }

    #[test]
    fn pictures_stand_at_their_place() {
        let t = table("pictures");
        let mut package = Package::plain(&["Город Минск", "ПОДПИСЬ", "Конец"]);
        let xml = package.part_str("word/document.xml").unwrap().replace(
            "<w:t xml:space=\"preserve\">ПОДПИСЬ</w:t>",
            "<w:drawing><a:blip xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:embed=\"rId9\"/></w:drawing>",
        );
        package.set("word/document.xml", xml.into_bytes());
        package.add("word/_rels/document.xml.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#.to_vec());
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(9, 5).write_to(&mut png, image::ImageFormat::Png).unwrap();
        package.add("word/media/image1.png", png.into_inner());
        let path = t.dir.join("p.docx");
        std::fs::write(&path, package.write().unwrap()).unwrap();
        t.ok("open", json!({ "path": path }));
        let id = t.wait()["id"].as_str().unwrap().to_string();
        let r = t.ok("review", json!({ "id": id }));
        assert_eq!((&r["paragraphs"][1]["i"], &r["paragraphs"][1]["pictures"]), (&json!(1), &json!([true])), "{r}");
        let picture = t.ok("picture", json!({"id": id, "paragraph": 1, "index": 0}));
        assert!(picture.as_str().unwrap().starts_with("data:image/png;base64,"));
        assert!(t.desk.call("picture", &json!({"id": id, "paragraph": 0, "index": 0})).is_err());
        assert!(t.desk.call("look", &json!({"id": id, "page": 1})).is_err());
    }

    /// Answers slowly enough to be stopped in the middle, and counts the questions.
    struct Patient(Arc<AtomicUsize>, u64);
    impl Mind for Patient {}
    impl Finder for Patient {
        fn find(&mut self, page: &str) -> Result<Vec<(Kind, String)>, FindError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(self.1));
            // The place of this page, which no rule knows.
            let words = page.split(|c: char| !c.is_alphabetic()).filter(|w| w.ends_with("товка"));
            Ok(words.map(|w| (Kind::City, w.to_string())).collect())
        }
    }
    impl Phrases for Patient {
        fn translate(&mut self, text: &str, from: Lang, to: Lang) -> Option<String> {
            Fake.translate(text, from, to)
        }
    }

    fn patient(dir: &Path, pause: u64) -> (Desk, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let asked = Arc::clone(&count);
        (desk(dir, &[dir.join("out")], Box::new(move |_, _| Ok(Box::new(Patient(Arc::clone(&asked), pause))))), count)
    }

    /// Twelve pages, each with a name of its own place.
    fn long_text() -> Vec<String> {
        const PLACES: [&str; 12] = ["Ал", "Бер", "Вин", "Гор", "Дуб", "Ерм", "Жар", "Зел", "Кал", "Лип", "Мар", "Нив"];
        PLACES.iter().map(|p| format!("Рядом была {p}товка. {}", "слово ".repeat(400))).collect()
    }

    /// The program itself, for [`killing_the_program_loses_nothing`]: this test does nothing in an ordinary run.
    #[test]
    fn the_program_that_gets_killed() {
        let Some(dir) = std::env::var_os("SHIRMA_TEST_KILL").map(PathBuf::from) else { return };
        let (desk, _) = patient(&dir, 60);
        desk.call("open", &json!({ "path": dir.join("long.docx") })).unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn killing_the_program_loses_nothing() {
        let t = table("kill");
        let text = long_text();
        write_doc(&t.dir.join("long.docx"), &text.iter().map(String::as_str).collect::<Vec<_>>());
        // The whole reading without interruption, to compare with.
        let (desk, asked) = patient(&t.dir, 0);
        let t = Table { desk, dir: t.dir.clone() };
        let whole = t.open(&text.iter().map(String::as_str).collect::<Vec<_>>());
        let expected = t.desk.case(&whole).unwrap().review;
        assert_eq!(asked.load(Ordering::Relaxed), 12, "every page is asked about");
        t.ok("delete", json!({ "id": whole }));
        let page = || {
            let v = Vault::open(&t.dir.join("data")).unwrap();
            v.list().unwrap().first().map(|(id, c)| (id.clone(), c.unread.clone().unwrap_or_default().page))
        };
        let mut reached = 0;
        for stop in [2, 5, 9] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["desk::tests::the_program_that_gets_killed", "--exact"])
                .env("SHIRMA_TEST_KILL", &t.dir)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            for _ in 0..1000 {
                if page().is_some_and(|(_, n)| n >= stop) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            // SIGKILL: the program gets no chance to save anything.
            child.kill().unwrap();
            child.wait().unwrap();
            reached = page().unwrap().1;
            assert!(reached >= stop, "{reached} of {stop}");
        }
        assert_eq!(Vault::open(&t.dir.join("data")).unwrap().list().unwrap().len(), 1, "the same document went on");
        let (desk, asked) = patient(&t.dir, 0);
        let t = Table { desk, dir: t.dir.clone() };
        let home = t.ok("home", json!({}));
        let id = home["cases"][0]["id"].clone();
        assert_eq!((&home["last"], &home["cases"][0]["state"]), (&id, &json!("reading")), "{home}");
        assert_eq!(home["cases"][0]["pages"], 12);
        assert_eq!(t.desk.call("review", &json!({ "id": id })), Err(texts::NOT_READ.to_string()));
        assert_eq!(t.ok("resume", json!({ "id": id }))["step"], "reading");
        assert_eq!(t.wait()["id"], id);
        assert!(asked.load(Ordering::Relaxed) <= 12 - reached, "read again: {asked:?} after {reached}");
        assert_eq!(t.desk.case(id.as_str().unwrap()).unwrap().review, expected);
        let parts = t.desk.vault.parts(id.as_str().unwrap()).unwrap();
        assert_eq!(parts.len(), 2, "the case and the document: {parts:?}");
    }

    #[test]
    fn pages_are_compared_before_the_search() {
        let mut t = table("compare");
        // As it stands after a PDF of three pages has been read.
        let texts = ["Первая страница", "Город Минск, Зуев Игорь Павлвич", "Третья страница"];
        let mut case = Case::new("скан.pdf".into(), Lang::Ru);
        let compare = Compare { page: 1, starts: vec![0, 1, 2], seen: BTreeSet::from([2]), ..Compare::default() };
        case.unread = Some(Unread { converted: true, costly: true, compare: Some(compare), ..Unread::default() });
        case.review.findings = vec![vec![]; 3];
        let id = t.desk.vault.add(&case, b"%PDF-").unwrap();
        let mut package = Package::plain(&texts);
        let links = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#;
        package.add("word/_rels/document.xml.rels", links.into());
        package.add("word/media/image1.png", b"stamp".to_vec());
        t.desk.vault.put(&id, DOCUMENT, &package.write().unwrap()).unwrap();
        t.desk.vault.put(&id, &format!("{PIECE}1-x"), b"{}").unwrap();
        let state = |t: &Table| {
            let home = t.ok("home", json!({}));
            (home["last"].clone(), home["cases"][0]["state"].clone(), home["cases"][0]["page"].clone())
        };
        assert_eq!(state(&t), (json!(id), json!("compare"), json!(1)));
        assert_eq!(t.ok("resume", json!({ "id": id }))["step"], "compare");
        assert_eq!(t.ok("review", json!({ "id": id }))["compare"], true);
        t.ok("compare_page", json!({"id": id, "page": 1, "good": true}));
        t.ok("compare_page", json!({"id": id, "page": 2}));
        assert!(t.desk.call("compare_page", &json!({"id": id, "page": 4})).is_err());
        let fixed = "Город Минск, Зуев Игорь Павлович";
        for text in ["Город", fixed] {
            t.ok("edit", json!({"id": id, "paragraph": 1, "text": text}));
        }
        // The Word file for the person: real data, the correction and the picture; the document does not move on.
        t.ok("compare_agreed", json!({ "id": id }));
        assert_eq!(t.ok("review", json!({ "id": id }))["agreed"], true);
        let path = PathBuf::from(t.ok("word", json!({ "id": id }))["path"].as_str().unwrap());
        assert_eq!(path.file_stem().unwrap().to_str().unwrap(), texts::word_name("скан"));
        assert_ne!(texts::word_name("скан"), texts::MASKED_NAME);
        let word = Package::read(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(word.paragraphs().unwrap()[1].text, fixed);
        assert_eq!(look::find(&word, "word/document.xml", "rId1"), Some(&b"stamp"[..]), "pictures are there");
        assert_eq!(t.ok("word", json!({ "id": id }))["path"], json!(path), "pressed twice, one file");
        assert!(t.desk.saved(&path));
        let home = t.ok("home", json!({}))["cases"][0].clone();
        assert_eq!((&home["state"], &home["agreed"], &home["paper"]), (&json!("compare"), &json!(true), &json!(true)));
        // Back to the pages: they are looked at again.
        t.ok("compare_page", json!({"id": id, "page": 2}));
        assert_eq!(t.ok("review", json!({ "id": id }))["agreed"], false);
        // Nothing else leaves the program before the search, and only a page read from a picture can be turned.
        for command in ["save", "hide_all", "checked"] {
            assert_eq!(t.desk.call(command, &json!({ "id": id })), Err(texts::NOT_READ.to_string()), "{command}");
        }
        assert!(t.desk.call("turn", &json!({"id": id, "page": 1, "by": 1})).is_err());

        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Fake))));
        assert_eq!(state(&t), (json!(id), json!("compare"), json!(2)), "the same page after a restart");
        let view = t.ok("compare", json!({ "id": id }));
        assert_eq!((&view["good"], &view["pages"], &view["seen"]), (&json!([1]), &json!(3), &json!([2])));
        assert_eq!(
            view["lines"][1],
            json!({"i": 1, "part": "word/document.xml", "n": 1, "text": fixed, "fixed": false})
        );
        assert!(view["parts"]["word/document.xml"].as_str().unwrap().contains(fixed));
        assert!(view["parts"]["word/styles.xml"].is_null(), "only what is drawn");

        // Turning was cut off between the two writes: nothing can be agreed to, the source stays, reading goes on.
        let whole = t.desk.case(&id).unwrap();
        let mut torn = whole.clone();
        let half = torn.unread.as_mut().unwrap();
        (half.converted, half.compare, half.page) = (false, None, 1);
        t.desk.vault.update(&id, &torn).unwrap();
        for command in ["compared", "save"] {
            assert!(t.desk.call(command, &json!({ "id": id })).is_err(), "{command}");
        }
        assert!(t.desk.vault.get(&id, SOURCE).is_ok() && started(torn.unread.as_ref().unwrap()));
        assert_eq!(state(&t).1, "reading");
        t.desk.vault.update(&id, &whole).unwrap();

        t.ok("compared", json!({ "id": id }));
        assert_eq!(t.wait()["id"], json!(id));
        assert_eq!(state(&t).1, "review");
        let case = t.desk.case(&id).unwrap();
        assert!(case.unread.is_none() && !case.review.findings[1].is_empty(), "the corrected text was searched");
        assert_eq!(t.desk.vault.parts(&id).unwrap().len(), 2, "the source and the pieces are gone");
        assert!(t.desk.call("compare", &json!({ "id": id })).is_err());

        // Later as well, and the file may be opened as anything: the program answers in words and goes on.
        let later = t.ok("word", json!({ "id": id }))["path"].clone();
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "review");
        for args in [json!({ "path": later }), json!({"path": later, "id": id})] {
            if t.desk.call("translated", &args).is_ok() {
                let s = t.wait();
                assert!(s["state"] == "ready" || s["message"].as_str().is_some_and(|m| m != texts::CRASHED), "{s}");
            }
        }
        t.ok("open", json!({ "path": later }));
        let new = t.wait()["id"].clone();
        assert!(
            new != json!(id) && t.ok("review", json!({ "id": new }))["compare"].is_null(),
            "a Word document like any other"
        );
        assert_eq!(t.desk.document(&id, &t.desk.case(&id).unwrap()).unwrap().1[1].text, fixed);
        t.ok("delete", json!({ "id": id }));
        assert!(!Path::new(later.as_str().unwrap()).exists(), "deleted with its document");
    }

    /// As it stands after a PDF of three pages has been read; the second one is in doubt.
    #[allow(clippy::single_range_in_vec_init)]
    fn paper(t: &Table, texts: &[&str]) -> String {
        let mut case = Case::new("скан.pdf".into(), Lang::Ru);
        let compare = Compare { page: 1, starts: vec![0, 1, 2], seen: BTreeSet::from([2]), ..Compare::default() };
        case.unread = Some(Unread { converted: true, costly: true, compare: Some(compare), ..Unread::default() });
        case.review = Review { findings: vec![vec![]; texts.len()], unchecked: [1..2].into(), ..Review::default() };
        case.looks = vec![(2, 1)];
        let id = t.desk.vault.add(&case, b"%PDF-").unwrap();
        t.desk.vault.put(&id, DOCUMENT, &Package::plain(texts).write().unwrap()).unwrap();
        id
    }

    /// What Word does with the copy, and the window until the core says that the file can be taken.
    fn in_word(t: &Table, id: &str, change: impl FnOnce(&Path)) -> Vec<Value> {
        let path = PathBuf::from(t.ok("rework", json!({ "id": id }))["path"].as_str().unwrap());
        change(&path);
        (0..3).map(|_| t.ok("reworked", json!({ "id": id }))["state"].clone()).collect()
    }

    #[test]
    fn pages_are_changed_in_word_before_the_search() {
        let mut t = table("rework");
        let id = &paper(&t, &["Первая страница", "Город Минск, Зуев Игорь Павлвич", "Третья страница"]);
        let args = json!({ "id": id });
        let fixed = "Город Минск, Зуев Игорь Павлович";
        t.ok("edit", json!({"id": id, "paragraph": 1, "text": fixed}));
        assert!(t.desk.call("reworked", &args).is_err() && t.desk.call("rework_take", &args).is_err(), "not begun");
        let refused = |t: &Table, why: &str| {
            assert_eq!(t.desk.call("rework_take", &args), Err(why.to_string()));
            let case = t.desk.case(id).unwrap();
            assert!(
                case.own.is_none() && case.rework.is_some() && case.patches.len() == 1,
                "nothing has changed: {why}"
            );
        };

        let begun = t.ok("rework", args.clone());
        let path = PathBuf::from(begun["path"].as_str().unwrap());
        assert_eq!(path.file_stem().unwrap().to_str().unwrap(), texts::rework_name("скан"));
        assert!(path.starts_with(t.dir.join("data")) && t.desk.saved(&path), "private, and the window may open it");
        assert_eq!(begun["searched"], false);
        assert_eq!(lines(&begun["path"])[1], fixed, "corrections made here are in the copy");
        assert_eq!(t.ok("rework", args.clone()), begun, "pressed twice, one copy");
        refused(&t, texts::REWORK_SAME);
        // Meanwhile nothing else happens to the document.
        for command in ["compared", "word", "edit", "turn", "undo", "save", "compare"] {
            assert_eq!(t.desk.call(command, &args), Err(texts::REWORK.to_string()), "{command}");
        }
        // Damaged, half-written, emptied, gone.
        let good = std::fs::read(&path).unwrap();
        for (data, why) in [
            (b"PK".to_vec(), texts::REWORK_BROKEN),
            (good[..good.len() / 2].to_vec(), texts::REWORK_BROKEN),
            (vec![], texts::REWORK_BROKEN),
            (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec(), texts::REWORK_PASSWORD),
            (Package::plain(&["", " "]).write().unwrap(), texts::REWORK_EMPTY),
        ] {
            std::fs::write(&path, data).unwrap();
            refused(&t, why);
        }
        std::fs::remove_file(&path).unwrap();
        assert_eq!(t.ok("reworked", args.clone())["state"], "gone");
        refused(&t, texts::REWORK_GONE);
        assert_eq!(lines(&t.ok("rework", args.clone())["path"])[1], fixed, "a new copy of the good document");

        // The step goes on after a restart.
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Fake))));
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "rework");
        assert_eq!(t.ok("resume", args.clone())["step"], "rework");
        assert_eq!(t.ok("review", args.clone())["path"], begun["path"]);

        // Cancelled: as if nothing had been opened.
        in_word(&t, id, |p| write_doc(p, &["Чужое"]));
        t.ok("rework_cancel", args.clone());
        assert!(!path.exists() && t.ok("review", args.clone())["compare"] == true);
        assert_eq!(t.ok("compare", args.clone())["lines"][1]["text"], fixed);

        // Saved in Word: a line above, a macro, and the file is taken only when Word has let it go.
        t.ok("compare_agreed", args.clone());
        let changed = ["Первая страница", "Новая строка", fixed, "Третья страница. Ромашкин Олег Ильич"];
        let lock = path.with_file_name(format!(
            "~${}",
            path.file_name().unwrap().to_str().unwrap().chars().skip(2).collect::<String>()
        ));
        let states = in_word(&t, id, |p| {
            let mut package = Package::plain(&changed);
            package.add("word/vbaProject.bin", b"macro".to_vec());
            std::fs::write(p, package.write().unwrap()).unwrap();
            std::fs::write(&lock, b"owner").unwrap();
        });
        assert_eq!(states, ["open", "open", "open"]);
        std::fs::remove_file(&lock).unwrap();
        let states: Vec<Value> = (0..3).map(|_| t.ok("reworked", args.clone())["state"].clone()).collect();
        assert_eq!(states, ["open", "ready", "ready"], "seen twice without a change");
        assert_eq!(t.ok("rework_take", args.clone())["step"], "compare");
        assert!(!path.parent().unwrap().exists(), "no readable copy is left");
        let view = t.ok("compare", args.clone());
        assert_eq!((&view["own"], &view["starts"], &view["pages"]), (&json!(true), &json!([0, 2, 3]), &json!(3)));
        assert_eq!(view["unclear"], json!([[2, 3]]), "the doubt moved with its paragraph");
        assert_eq!(t.ok("review", args.clone())["agreed"], false, "the pages are looked at again");
        assert_eq!(t.desk.case(id).unwrap().looks, [(2, 2)]);
        assert_eq!(t.desk.call("turn", &json!({"id": id, "page": 2, "by": 1})), Err(texts::REWORK_TURN.to_string()));
        let word = t.ok("word", args.clone())["path"].clone();
        assert_eq!(lines(&word), changed, "the file for the person is the changed one");
        assert!(!String::from_utf8_lossy(&std::fs::read(word.as_str().unwrap()).unwrap()).contains("vbaProject"));

        // Word on Windows keeps an open document to itself, whatever other files say.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let path = PathBuf::from(t.ok("rework", args.clone())["path"].as_str().unwrap());
            write_doc(&path, &["Открыто"]);
            let held = std::fs::OpenOptions::new().read(true).write(true).share_mode(1).open(&path).unwrap();
            assert_eq!(t.ok("reworked", args.clone())["state"], "open");
            for command in ["rework_take", "rework_cancel"] {
                assert_eq!(t.desk.call(command, &args), Err(texts::REWORK_OPEN.to_string()), "{command}");
            }
            assert_eq!(t.desk.call("delete", &args), Err(texts::MADE_LOCKED.to_string()));
            drop(held);
            t.ok("rework_cancel", args.clone());
        }

        // Changed once more, then all the way back to what was read from the paper.
        in_word(&t, id, |p| write_doc(p, &["Совсем другое"]));
        t.ok("rework_take", args.clone());
        assert_eq!(t.ok("compare", args.clone())["starts"], json!([0, 1, 1]));
        t.ok("rework_back", args.clone());
        let view = t.ok("compare", args.clone());
        assert_eq!((&view["own"], &view["starts"]), (&json!(false), &json!([0, 1, 2])));
        assert_eq!((&view["lines"][1]["text"], &view["unclear"]), (&json!(fixed), &json!([[1, 2]])));
        assert!(t.desk.call("rework_back", &args).is_err());
        assert_eq!(t.desk.vault.parts(id).unwrap().len(), 3, "the case, the document and the source");

        // The search and everything after it work on the changed file.
        in_word(&t, id, |p| write_doc(p, &changed));
        t.ok("rework_take", args.clone());
        t.ok("compared", args.clone());
        assert_eq!(t.wait()["id"], json!(id));
        assert!(t.desk.call("rework_back", &args).is_err(), "approved");
        assert_eq!(t.desk.vault.parts(id).unwrap().len(), 2, "one document");
        let review = t.ok("review", args.clone());
        assert!(pieces(&review, "Person").iter().any(|(i, _, text)| *i == 3 && text.contains("Ромашкин")), "{review}");
        assert_eq!(review["unchecked"], true);
        t.ok("checked", args.clone());
        t.ok("hide_all", args.clone());
        let saved = lines(&t.ok("save", args.clone())["path"]);
        assert_eq!(saved[1], changed[1]);
        assert!(saved.len() == 4 && !saved.concat().contains("Ромашкин"), "{saved:?}");
    }

    #[test]
    fn a_searched_document_is_changed_in_word_and_searched_anew() {
        let mut t = table("rework-word");
        let id = &t.open(&["Город Минск", "Кодовое слово василёк", "Василёк у дома", "Конец"]);
        let args = json!({ "id": id });
        t.ok("hide", json!({"id": id, "paragraph": 1, "from": 14, "to": 21, "end": 1}));
        let hidden = |t: &Table| pieces(&t.ok("review", args.clone()), "Other").len();
        assert!(hidden(&t) >= 1, "{}", t.ok("review", args.clone()));
        t.ok("hide_all", args.clone());
        t.ok("save", args.clone());
        let begun = t.ok("rework", args.clone());
        assert_eq!(begun["searched"], true);
        t.ok("rework_cancel", args.clone());
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "waiting", "nothing has changed");

        let changed = ["Новое начало", "Город Минск", "Кодовое слово василёк", "Конец"];
        in_word(&t, id, |p| write_doc(p, &changed));
        assert_eq!(t.ok("rework_take", args.clone())["step"], "reading");
        assert_eq!(t.wait()["id"], json!(id));
        assert!(hidden(&t) >= 1, "hidden by hand stays hidden: {}", t.ok("review", args.clone()));
        let case = t.desk.case(id).unwrap();
        assert!(case.masked.is_none() && case.replacements.is_empty() && case.earlier.is_empty());
        t.ok("hide_all", args.clone());
        let saved = lines(&t.ok("save", args.clone())["path"]);
        assert!(!saved.concat().contains("василёк") && !saved.concat().contains("Минск"), "{saved:?}");

        // Stopped before the first page was searched: the changes stay, the search goes on after a restart.
        in_word(&t, id, |p| write_doc(p, &["Другой город Минск", "Конец"]));
        let mut case = t.desk.case(id).unwrap();
        t.ok("rework_take", args.clone());
        t.wait();
        case = Case { own: t.desk.case(id).unwrap().own, rework: None, reading: String::new(), ..case };
        case.review = Review::default();
        (case.replacements, case.earlier, case.masked) = (vec![], vec![], None);
        case.unread = Some(Unread { converted: true, costly: true, ..Unread::default() });
        t.desk.vault.update(id, &case).unwrap();
        // A copy that nobody works on any more is removed at the start.
        let stray = t.desk.vault.outside(id).unwrap();
        std::fs::create_dir_all(&stray).unwrap();
        std::fs::write(stray.join("x.docx"), b"x").unwrap();
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Fake))));
        assert_eq!(t.ok("resume", args.clone())["step"], "reading");
        assert_eq!(t.wait()["id"], json!(id));
        assert!(!stray.exists());
        assert_eq!(t.ok("review", args.clone())["paragraphs"].as_array().unwrap().len(), 2);

        // Deleting takes the copy along.
        let path = PathBuf::from(t.ok("rework", args.clone())["path"].as_str().unwrap());
        t.ok("delete", args.clone());
        assert!(!path.exists());
    }

    #[test]
    fn news_stay_until_they_are_read() {
        let dir = std::env::temp_dir().join(format!("shirma-desk-{}-news", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = dir.join("data");
        // The installer puts the model there before the first start.
        std::fs::create_dir_all(data.join("models")).unwrap();
        let start = || desk(&dir, &[], Box::new(|_, _| Ok(Box::new(Fake))));
        let since = |d: &Desk| d.call("news", &json!({})).unwrap()["since"].clone();
        let settings = data.join("settings.json");
        assert_eq!(since(&start()), Value::Null, "a fresh installation");
        assert_eq!(since(&start()), Value::Null, "and its second start");
        // 0.3.1 left settings and a key, and said nothing about news. Without settings the key is enough.
        for old in [Some(r#"{"speed":"cool","open":null}"#), None, Some("{damaged"), Some(r#"{"news":7}"#)] {
            let _ = std::fs::remove_file(&settings);
            if let Some(old) = old {
                std::fs::write(&settings, old).unwrap();
            }
            assert_eq!(since(&start()), "0.3.1", "{old:?}");
            assert_eq!(since(&start()), "0.3.1", "a restart does not take it away");
        }
        // Several versions missed.
        std::fs::write(&settings, r#"{"speed":"cool","news":"0.2.0"}"#).unwrap();
        let d = start();
        assert_eq!(since(&d), "0.2.0");
        d.call("news_read", &json!({})).unwrap();
        assert_eq!(since(&d), Value::Null);
        let d = start();
        assert_eq!(since(&d), Value::Null, "read once and for all");
        assert_eq!(d.call("settings", &json!({})).unwrap()["speed"], "cool", "other settings stay");
        drop(d);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_word_document_is_not_compared_and_old_cases_open() {
        let t = table("compare-word");
        let id = t.open(&["Город Минск"]);
        assert!(t.ok("review", json!({ "id": id }))["compare"].is_null());
        let old: Unread =
            serde_json::from_str(r#"{"print":"","page":1,"pages":2,"converted":true,"costly":true}"#).unwrap();
        assert!(old.compare.is_none());
    }

    #[test]
    fn corrections_are_repeated_after_a_page_was_read_again() {
        let old = Package::plain(&["а", "Зуев Игр", "б"]);
        let fixed = Package::plain(&["а", "Зуев Игорь", "бб"]);
        // The page above has become longer, and the last line reads differently now.
        let new = Package::plain(&["новое", "а", "Зуев Игр", "в"]).write().unwrap();
        let patches = repeat(&old, &fixed, &new).unwrap();
        let ps = patched(&new, &patches).unwrap().paragraphs().unwrap();
        assert_eq!(ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["новое", "а", "Зуев Игорь", "в"]);
    }

    #[test]
    fn a_cancelled_reading_can_go_on() {
        let mut t = table("go-on");
        let (slow, asked) = patient(&t.dir, 30);
        t.desk = slow;
        let path = t.dir.join("long.docx");
        write_doc(&path, &long_text().iter().map(String::as_str).collect::<Vec<_>>());
        t.ok("open", json!({ "path": path }));
        while t.ok("status", json!({}))["page"].as_u64() < Some(4) {
            std::thread::sleep(Duration::from_millis(5));
        }
        t.ok("cancel", json!({}));
        let id = t.ok("home", json!({}))["last"].clone();
        // Chosen again, it goes on as well.
        t.ok("open", json!({ "path": path }));
        assert_eq!(t.wait()["id"], id);
        assert!((12..=13).contains(&asked.load(Ordering::Relaxed)), "{asked:?}");
        assert_eq!(t.ok("home", json!({}))["cases"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_loaded_translation_and_its_spellings_survive_a_restart() {
        let mut t = table("translation");
        let id = t.open(&["Город Минск, Зуев Игорь Павлович", "Удостоверил нотариус"]);
        t.ok("keep_all", json!({ "id": id }));
        let masked = lines(&t.ok("save", json!({ "id": id }))["path"]).join("\n");
        t.ok("pasted", json!({"text": masked.replace("Город", "Comune di").replace("Удостоверил", "Autenticato dal")}));
        t.wait();
        let rows = t.ok("spellings", json!({ "id": id }))["rows"].clone();
        let person = rows.as_array().unwrap().iter().find(|r| r["kind"] == "Person").unwrap()["index"].clone();
        t.ok("spell", json!({"id": id, "index": person, "text": "Zuyeu Ihar"}));
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Err(FindError::Unavailable)));
        let home = t.ok("home", json!({}));
        assert_eq!((&home["last"], &home["cases"][0]["state"]), (&json!(id), &json!("returned")));
        assert_eq!(t.ok("resume", json!({ "id": id }))["step"], "matching");
        assert_eq!(t.wait()["state"], "ready");
        let out = lines(&t.ok("finish", json!({ "id": id }))["path"]);
        assert!(out[0].contains("Zuyeu Ihar"), "{out:?}");
        let home = t.ok("home", json!({}));
        assert_eq!((&home["last"], &home["cases"][0]["state"]), (&Value::Null, &json!("ready")));
        // Another mark: the translation of the earlier file is not offered any more, but it still fits when chosen.
        t.ok("show", json!({"id": id, "paragraph": 0, "from": 6}));
        assert_eq!(t.ok("resume", json!({ "id": id }))["step"], Value::Null);
    }

    #[test]
    fn old_finished_documents_give_space_back() {
        let t = table("tidy");
        let finished = |text: &str| {
            let id = t.open(&["Город Минск", text]);
            t.ok("keep_all", json!({ "id": id }));
            let masked = lines(&t.ok("save", json!({ "id": id }))["path"]).join("\n");
            t.ok("pasted", json!({"text": masked, "id": id}));
            t.wait();
            t.ok("finish", json!({ "id": id }));
            t.desk.vault.put(&id, "look-1", &[7; 50_000]).unwrap();
            let mut case = t.desk.case(&id).unwrap();
            case.looks = vec![(1, 0)];
            t.desk.update(&id, &case).unwrap();
            id
        };
        let age = |id: &str, days: u64| {
            let file =
                std::fs::File::options().write(true).open(t.dir.join("data/cases").join(id).join("case")).unwrap();
            file.set_modified(std::time::SystemTime::now() - Duration::from_secs(days * 24 * 3600)).unwrap();
        };
        let (old, fresh) = (finished("первый договор"), finished("второй договор"));
        let working = t.open(&["Город Минск"]);
        let names = |id: &str| {
            let mut n: Vec<String> = t.desk.vault.parts(id).unwrap().into_iter().map(|(n, _)| n).collect();
            n.sort();
            n
        };
        t.desk.vault.put(&working, "piece-1", b"x").unwrap();
        age(&old, 20);
        age(&fresh, 10);
        tidy(&t.desk.vault, &t.desk.shared, LIMIT);
        assert_eq!(names(&old), ["case", "document", "look-1", "translation"]);
        assert_eq!(names(&working), ["case", "document"], "leftovers of the reading go");
        age(&old, 40);
        tidy(&t.desk.vault, &t.desk.shared, LIMIT);
        assert_eq!((names(&old).len(), names(&fresh).len()), (3, 4), "only the page pictures, only after a month");
        // Over the limit: pictures first, then the text of the oldest.
        age(&old, 40);
        age(&fresh, 10);
        let limit = size(&t.desk.vault) - 50_500;
        tidy(&t.desk.vault, &t.desk.shared, limit);
        assert_eq!((names(&old), names(&fresh).len()), (vec!["case".to_string()], 3));
        assert_eq!(t.desk.call("review", &json!({ "id": old })), Err(texts::EMPTIED.to_string()));
        // The finished translation is not in its place: this is the only copy, so it stays.
        std::fs::remove_file(t.desk.case(&fresh).unwrap().finished.unwrap()).unwrap();
        tidy(&t.desk.vault, &t.desk.shared, 1);
        assert_eq!((names(&fresh).len(), names(&working).len()), (3, 2));
        let home = t.ok("home", json!({}));
        assert_eq!(home["cases"].as_array().unwrap().iter().filter(|c| c["light"] == true).count(), 1);
        t.ok("delete", json!({ "id": old }));
    }

    /// On a low battery the work waits and goes on by itself, or when the person says so. Cancel works meanwhile.
    #[test]
    fn a_low_battery_stops_the_work_until_a_charger_or_a_press() {
        static LOW: AtomicBool = AtomicBool::new(true);
        let mut shared = Shared::default();
        shared.battery.low = || LOW.load(Ordering::Relaxed);
        let shared = Arc::new(shared);
        let begin = || {
            let shared = Arc::clone(&shared);
            let work = std::thread::spawn(move || shared.hold());
            std::thread::sleep(Duration::from_millis(200));
            work
        };
        let waiting = || shared.battery.waiting.load(Ordering::Relaxed);
        let work = begin();
        assert!(waiting() && !work.is_finished());
        LOW.store(false, Ordering::Relaxed);
        work.join().unwrap();
        assert!(!waiting());
        LOW.store(true, Ordering::Relaxed);
        let work = begin();
        assert!(waiting());
        shared.battery.ignored.store(true, Ordering::Relaxed);
        work.join().unwrap();
        shared.hold();
        assert!(!waiting(), "the choice holds for the next pages");
        // A charger was connected in between: next time the question is asked again.
        LOW.store(false, Ordering::Relaxed);
        shared.hold();
        LOW.store(true, Ordering::Relaxed);
        let work = begin();
        assert!(waiting());
        shared.cancel.store(true, Ordering::Relaxed);
        work.join().unwrap();
    }

    /// A graphics card that fails again and again is left alone, also after a restart; there is never a second model.
    #[test]
    fn a_failing_graphics_card_is_given_up_and_remembered() {
        static ALIVE: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        struct Model(bool);
        impl Model {
            fn start(plain: bool) -> Self {
                MOST.fetch_max(ALIVE.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
                Self(!plain)
            }
        }
        impl Drop for Model {
            fn drop(&mut self) {
                ALIVE.fetch_sub(1, Ordering::Relaxed);
            }
        }
        impl Finder for Model {
            fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
                if self.0 { Err(FindError::Unavailable) } else { Ok(vec![]) }
            }
        }
        impl Mind for Model {
            fn graphics(&self) -> bool {
                self.0
            }
        }
        impl Phrases for Model {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        let mut t = table("card");
        let tries = Arc::new(AtomicUsize::new(0));
        let fresh = |dir: &Path| {
            let tries = Arc::clone(&tries);
            let wake: Wake = Box::new(move |_, plain| {
                tries.fetch_add(usize::from(!plain), Ordering::Relaxed);
                Ok(Box::new(Model::start(plain)))
            });
            desk(dir, &[dir.join("Ширма")], wake)
        };
        t.desk = fresh(&t.dir);
        for n in 0..4 {
            let id = t.open(&[&format!("Договор о ремонте крыши, часть {}", "а".repeat(n + 1))]);
            assert_eq!(t.ok("review", json!({ "id": id }))["unchecked"], false);
            // The model without the card would stay for the next document: begin with a new one, as after a pause.
            t.desk = fresh(&t.dir);
        }
        assert!(tries.load(Ordering::Relaxed) <= 8, "two tries for a document at most");
        let shared = Shared { data: t.dir.join("data"), ..Shared::default() };
        shared.card_failed();
        shared.card_failed();
        assert!(!shared.plain());
        (0..RECOVERED).for_each(|_| shared.card_worked());
        shared.card_failed();
        shared.card_failed();
        assert!(!shared.plain(), "earlier failures were forgotten");
        shared.card_failed();
        assert!(shared.plain());
        t.desk = fresh(&t.dir);
        let before = tries.load(Ordering::Relaxed);
        t.open(&["Договор о покраске забора"]);
        assert_eq!(tries.load(Ordering::Relaxed), before, "the card is not touched any more");
        assert_eq!(MOST.load(Ordering::Relaxed), 1);
    }

    /// A model that dies on every request is not loaded again for every page of a long document.
    #[test]
    fn a_dying_model_is_not_loaded_for_every_page() {
        struct Dead;
        impl Finder for Dead {
            fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
                Err(FindError::Unavailable)
            }
        }
        impl Mind for Dead {}
        impl Phrases for Dead {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        let shared = Shared { data: std::env::temp_dir().join("shirma-nowhere"), ..Shared::default() };
        let loads = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&loads);
        let wake: Wake = Box::new(move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(Dead))
        });
        let mut mind: Option<Box<dyn Mind>> = Some(Box::new(Dead));
        let mut steady = Steady::new(&mut mind, &wake, &shared);
        for _ in 0..300 {
            assert_eq!(steady.find("x"), Err(FindError::Unavailable));
        }
        assert_eq!(loads.load(Ordering::Relaxed), 2 * MISSES);
        assert!(mind.is_none());
    }

    #[test]
    fn a_model_that_does_not_fit_is_not_started_and_the_document_stays() {
        let mut t = table("memory");
        t.desk = desk(&t.dir, &[t.dir.join("Ширма")], Box::new(|_, _| Err(FindError::NoMemory)));
        let path = t.dir.join("договор.docx");
        std::fs::write(&path, Package::plain(&["Договор аренды"]).write().unwrap()).unwrap();
        t.ok("open", json!({ "path": path }));
        let s = t.wait();
        assert_eq!((&s["state"], &s["message"]), (&json!("failed"), &json!(texts::NO_ROOM_IN_MEMORY)));
    }

    #[test]
    fn the_speed_is_remembered() {
        let mut t = table("speed");
        assert!(t.desk.call("set_speed", &json!({"speed": "warp"})).is_err());
        assert_eq!(t.ok("set_speed", json!({"speed": "cool"}))["speed"], "cool");
        t.desk = desk(&t.dir, &[], Box::new(|_, _| Ok(Box::new(Fake))));
        assert_eq!(Settings::load(&t.dir.join("data")).speed.as_deref(), Some("cool"));
        t.ok("set_speed", json!({"speed": "balanced"}));
        assert_eq!(t.ok("settings", json!({}))["speed"], "balanced");
    }

    /// `cargo test -- --ignored large`: how long the window waits on a big document.
    #[test]
    #[ignore = "measurement"]
    fn large_document() {
        let t = table("large");
        let text: Vec<String> = (0..20_000)
            .map(|i| {
                format!("Пункт {i}. Продавец Зуев Игорь Павлович и фирма Ромашка{i} из города Минск, счёт {i}48172")
            })
            .collect();
        let path = t.dir.join("large.docx");
        write_doc(&path, &text.iter().map(String::as_str).collect::<Vec<_>>());
        let clock = std::time::Instant::now();
        t.ok("open", json!({ "path": path }));
        while t.ok("status", json!({}))["state"] == "working" {
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("open {:?}", clock.elapsed());
        let id = t.ok("home", json!({}))["cases"][0]["id"].clone();
        for command in ["review", "hide_all", "undo", "keep_all", "save"] {
            let clock = std::time::Instant::now();
            t.ok(command, json!({ "id": id }));
            eprintln!("{command} {:?}", clock.elapsed());
        }
    }
}
