//! The whole user journey without a window: commands in, ready-to-show data out.
//!
//! The window decides nothing itself, so tests cover the whole journey.

mod finished;
mod returning;

pub use returning::Hand;

use crate::blocks::Origin;
use crate::comb::View;
use crate::detect::{self, FindError, Finder, is_capitalised, locate, stem, words};
use crate::docx::{DocxError, Package, Paragraph, ParagraphEdit};
use crate::edit::{self, Hunk};
use crate::guard;
use crate::hide;
use crate::hide::Replacement;
use crate::lang::{Lang, Take};
use crate::layout;
use crate::llm::{Options, Server};
use crate::look;
use crate::named;
use crate::ocr::{self, Eyes};
use crate::orphan;
use crate::pdf::{self, PdfError, Quality};
use crate::restore::{self, Mode, Phrases, Source};
use crate::rework::{self, Places};
use crate::rules::{self, Finding, Kind, overlaps};
use crate::sanitize;
use crate::scan::{self, ImageError};
use crate::settings::Settings;
use crate::shape::{self, Act, Gone, Item, ShapeError};
use crate::speed::{self, Speed};
use crate::texts;
use crate::vault::{
    Back, Case, Change, Compare, DOCUMENT, First, Form, Known, LOOK, Languages, Left, LeftOut, Made, OWN, PIECE, Patch,
    Review, Rework, SECOND, SOURCE, TRANSLATION, Trail, Unread, Vault, VaultError, Version, create_private_dir,
    private,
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
    /// The last search in a translation.
    returned: Mutex<Option<Arc<returning::Searched>>>,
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
    shape: Option<Shape>,
}

/// A change of more than words: how many patches it has made, and where the pages began before it.
#[derive(Clone)]
struct Shape {
    patches: usize,
    looks: Vec<(usize, usize)>,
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
    /// The opened file is the translation of this document.
    Returned(String),
    /// A Word file while translations are awaited: only the person knows what it is. The document it may belong to.
    Unsure(PathBuf, Option<String>),
    Failed(String),
}

enum Job {
    /// Whether it is surely a new document.
    Read(PathBuf, bool),
    /// Go on with a document whose reading was interrupted.
    Resume(String),
    Seek(String),
    /// Turn a page and read it again.
    Turn {
        id: String,
        page: usize,
        by: u8,
    },
    /// Make the document in its other form from the pages that have been read.
    Form {
        id: String,
        form: Form,
        take: Take,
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
        let mut answer = guarded(|| self.answer(command, args))?;
        // The window has these pages already.
        if args["known"].is_string()
            && args["known"] == answer["state"]
            && let Some(view) = answer.as_object_mut()
        {
            for k in ["parts", "lines", "gone"] {
                view.remove(k);
            }
        }
        Ok(answer)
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
            "open" => self.open(&PathBuf::from(text("path")), args["new"].as_bool().unwrap_or(false)),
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
            "compare_change" => self.compare_change(&text("id"), args),
            "compare_undo" => self.compare_step(&text("id"), false),
            "compare_redo" => self.compare_step(&text("id"), true),
            "compare_form" => {
                let form = serde_json::from_value(args["form"].clone()).map_err(|_| texts::UNKNOWN_COMMAND)?;
                self.compare_form(&text("id"), form)
            }
            "compare_language" => {
                let take = match text("take").as_str() {
                    "both" => Take::Both,
                    code => Take::Only(Lang::from_code(code).ok_or(texts::UNKNOWN_COMMAND)?),
                };
                self.compare_language(&text("id"), take)
            }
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
            "other" => self.change(&text("id"), |ps, r| other(ps, r, number("paragraph"), number("from"))),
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
            "returning_page" => self.returning_page(&text("id")),
            "returned_edit" => self.returned_edit(&text("id"), number("paragraph"), &text("text")),
            "returned_change" => self.returned_change(&text("id"), args),
            "returned_undo" => self.returned_undo(&text("id")),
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
            "returning" => self.returning(&text("id")),
            "returning_text" => self.returning_text(&text("id")),
            "returning_change" => self.returning_change(&text("id"), &text("row"), &text("result")),
            // `with`: other forms of the same name, agreed to in the same step.
            "returning_accept" => {
                let with = args["with"].as_array().into_iter().flatten().filter_map(Value::as_str);
                let row = text("row");
                self.returning_accept(&text("id"), &std::iter::once(row.as_str()).chain(with).collect::<Vec<_>>())
            }
            "returning_put" => {
                self.returning_put(&text("id"), &text("row"), number("paragraph"), number("from"), number("to"))
            }
            "returning_take" => self.returning_take(&text("id"), &text("row"), number("paragraph"), number("from")),
            "returning_undo" => self.returning_undo(&text("id")),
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

    /// The document as a file, with everything the person has changed. What they have deleted is not in it.
    fn changed(&self, id: &str, case: &Case) -> Result<Vec<u8>, String> {
        self.leaving(id, case, &case.patches)?.write().map_err(|_| texts::NOT_SAVED.to_string())
    }

    /// The document for a file that leaves the program: without the marks and the pictures of what was removed.
    fn leaving(&self, id: &str, case: &Case, patches: &[Patch]) -> Result<Package, String> {
        without_marks(self.package(id, case, patches)?, &case.gone, || self.package(id, case, &[]))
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

    /// `new`: the person has said that it is a new document, not a translation.
    fn open(&self, path: &Path, new: bool) -> Answer {
        let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match extension.as_str() {
            "docx" | "docm" | "dotx" => self.start("reading", Job::Read(path.to_path_buf(), new)),
            e if e == "pdf" || OPENED[4..].contains(&e) => self.start("reading", Job::Read(path.to_path_buf(), true)),
            "doc" | "rtf" | "odt" => Err(texts::NOT_WORD.into()),
            _ => Err(texts::NOT_OPENED.into()),
        }
    }

    /// The model reads what was changed after the search.
    fn seek(&self, id: &str) -> Answer {
        self.start("reading", Job::Seek(id.to_string()))?;
        Ok(json!({"step": "reading"}))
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
            Status::Returned(id) => json!({"state": "returned", "id": id}),
            Status::Unsure(path, id) => json!({"state": "unsure", "path": path, "id": id}),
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
        self.view(id, &case, &package, &ps)
    }

    // ------------------------------------------------------------ comparing with the original

    /// Everything the window needs to draw the Word document page by page. Pictures are asked for one by one.
    fn compare(&self, id: &str) -> Answer {
        let case = self.case(id)?;
        let c = case.unread.as_ref().and_then(|u| u.compare.as_ref()).ok_or(texts::GONE)?;
        let (package, ps) = self.document(id, &case)?;
        let mut view = drawn(&case, &package, &ps)?;
        let more = json!({
            "page": c.page, "pages": c.starts.len(), "good": c.good, "poor": c.poor,
            "own": case.own.is_some(), "seen": c.seen, "starts": c.starts, "stamps": c.stamps,
            "written": stamp_lines(&case, &package).into_iter().map(|(k, _, state)| (k.to_string(), json!(state))).collect::<serde_json::Map<_, _>>(),
            "languages": c.languages.as_ref().map(|l| json!({
                "found": l.found.iter().map(|x| x.code()).collect::<Vec<_>>(), "taken": l.taken.map(Lang::code),
            })),
            "undo": !case.trail.done.is_empty(), "redo": !case.trail.undone.is_empty(),
            "form": case.unread.as_ref().map(|u| u.form), "reshaped": reshaped(&case.trail),
            "other": case.others.iter().any(|o| !o.trail.done.is_empty() || o.own.is_some()),
            "unclear": case.review.unchecked.iter().map(|u| [u.start, u.end]).collect::<Vec<_>>(),
        });
        merge(&mut view, more);
        view["id"] = json!(id);
        Ok(view)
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

    /// Does something with the chosen things of the document, or brings removed ones back: see [`crate::shape`].
    /// Before the search it is a step of the trail; after it the marks go with their paragraphs.
    fn compare_change(&self, id: &str, args: &Value) -> Answer {
        let _guard = lock(&self.shared.edit);
        if lock(&self.shared.progress).live.is_some() {
            return Err(texts::BUSY.into());
        }
        let mut case = self.case(id)?;
        let compare = case.unread.as_ref().and_then(|u| u.compare.as_ref()).map(|c| c.page);
        if compare.is_none() && case.unread.is_some() {
            return Err(texts::GONE.into());
        }
        let (mut package, old) = self.document(id, &case)?;
        // The numbers are those of the document that the window has drawn.
        if args["state"].as_str() != Some(state(&package).as_str()) {
            return Err(texts::SHAPE_STALE.into());
        }
        let act = asked(args, &case, &package, case.gone.iter().map(|g| g.id).max().unwrap_or(0) + 1)?;
        let items = act.items(args)?;
        let back = act.back(&case.gone);
        let mut before = known(&case);
        if compare.is_none() {
            // The pages are known by their pictures only.
            before.starts = before.looks.iter().map(|(_, at)| *at).collect();
        }
        let Reshaped { patches, from, ps: new, starts, gone, items } =
            reshape(&mut package, &old, &act, (&items, &back), &before.starts)?;
        let looks = before.looks.iter().enumerate().map(|(k, (page, at))| {
            let start = if compare.is_some() { page.checked_sub(1).and_then(|n| starts.get(n)) } else { starts.get(k) };
            (*page, start.map_or(*at, |s| *s).min(new.len().saturating_sub(1)))
        });
        let after = Known { unchecked: moved(&before.unchecked, &from, &new), looks: looks.collect(), starts };
        guard::disk(&self.data, 0).map_err(|_| texts::NO_DISK.to_string())?;
        case.gone.extend(gone);
        let mut view = if let Some(page) = compare {
            case.patches.extend(patches.iter().cloned());
            case.trail.done.push(Change { page, patches, words: false, before, after: after.clone() });
            case.trail.undone.clear();
            learn(&mut case, after, page, &new);
            self.update(id, &case)?;
            self.compare(id)?
        } else {
            let step = Step {
                review: case.review.clone(),
                text: None,
                shape: Some(Shape { patches: patches.len(), looks: std::mem::replace(&mut case.looks, after.looks) }),
            };
            self.unsave(id, &mut case);
            // Files sent before keep the text they were made from.
            freeze(&mut case);
            case.patches.extend(patches);
            case.reading = reading(&new);
            follow_shape(&mut case.review, &from, &new);
            self.update(id, &case)?;
            lock(&self.shared.history).push((id.to_string(), step));
            self.view(id, &case, &package, &new)?
        };
        view["items"] = json!(items);
        Ok(view)
    }

    /// Takes the last step on the pages back, or does it again.
    fn compare_step(&self, id: &str, again: bool) -> Answer {
        let _guard = lock(&self.shared.edit);
        if lock(&self.shared.progress).live.is_some() {
            return Err(texts::BUSY.into());
        }
        let mut case = self.case(id)?;
        let Some(change) = (if again { case.trail.undone.pop() } else { case.trail.done.pop() }) else {
            return self.compare(id);
        };
        let known = if again {
            case.patches.extend(change.patches.iter().cloned());
            change.after.clone()
        } else {
            let rest = case.patches.len().checked_sub(change.patches.len()).ok_or(texts::GONE)?;
            case.patches.truncate(rest);
            change.before.clone()
        };
        let ps = self.package(id, &case, &case.patches)?.paragraphs().map_err(|_| texts::GONE.to_string())?;
        let page = change.page;
        if again { &mut case.trail.done } else { &mut case.trail.undone }.push(change);
        learn(&mut case, known, page, &ps);
        self.update(id, &case)?;
        self.compare(id)
    }

    /// Shows the document in its other form. Each form keeps what the person has changed in it.
    fn compare_form(&self, id: &str, form: Form) -> Answer {
        let guard = lock(&self.shared.edit);
        if lock(&self.shared.progress).live.is_some() {
            return Err(texts::BUSY.into());
        }
        let case = self.case(id)?;
        let now = case.unread.as_ref().filter(|u| u.compare.is_some()).ok_or(texts::GONE)?.form;
        {
            let mut settings = lock(&self.shared.settings);
            settings.form = Some(form);
            // Not saved: the next document begins in the form of the last time, which is no reason for a message.
            let _ = settings.save(&self.data);
        }
        if now == form {
            return Ok(json!({"step": "compare"}));
        }
        let at = case.others.iter().rposition(|o| o.form == form);
        self.turn_to(guard, id, case, at, form, Take::Auto)
    }

    /// Takes the other language of a paper that says the same in two, or both.
    fn compare_language(&self, id: &str, take: Take) -> Answer {
        let guard = lock(&self.shared.edit);
        if lock(&self.shared.progress).live.is_some() {
            return Err(texts::BUSY.into());
        }
        let case = self.case(id)?;
        let unread = case.unread.as_ref().ok_or(texts::GONE)?;
        let languages = unread.compare.as_ref().ok_or(texts::GONE)?.languages.as_ref().ok_or(texts::GONE)?;
        if matches!(take, Take::Only(l) if !languages.found.contains(&l)) {
            return Err(texts::UNKNOWN_COMMAND.into());
        }
        if unread.take == take {
            return Ok(json!({"step": "compare"}));
        }
        let form = unread.form;
        let at = case.others.iter().rposition(|o| o.form == form && o.take == take);
        self.turn_to(guard, id, case, at, form, take)
    }

    /// Shows a version of the document that is there already, with everything the person did in it, or makes it.
    fn turn_to(
        &self,
        guard: MutexGuard<'_, ()>,
        id: &str,
        mut case: Case,
        at: Option<usize>,
        form: Form,
        take: Take,
    ) -> Answer {
        if let Some(at) = at {
            let other = case.others.remove(at);
            case.swap(other);
            self.update(id, &case)?;
            return Ok(json!({"step": "compare"}));
        }
        drop(guard);
        self.start("pages", Job::Form { id: id.to_string(), form, take })?;
        Ok(json!({"step": "reading"}))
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
        let data = self.changed(id, &case)?;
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
            // From here on the document is the one that was approved. What was removed lies beside it: only what has its
            // mark in this text can still come back, or what lies in such a thing.
            let compared = case.unread.as_ref().is_some_and(|u| u.compare.is_some());
            let package = if compared { Some(self.package(id, &case, &case.patches)?) } else { None };
            if let Some(package) = &package {
                case.gone = waiting(package, &case.gone).1;
            }
            if let Some(package) = package.filter(|_| !case.patches.is_empty()) {
                let data = if case.gone.is_empty() {
                    self.changed(id, &case)?
                } else {
                    package.write().map_err(|_| texts::NOT_SAVED.to_string())?
                };
                guard::disk(&self.data, data.len()).map_err(|_| texts::NO_DISK.to_string())?;
                let part = format!("{OWN}{}", print(&data));
                self.vault.put(id, &part, &data).map_err(|e| unsaved(&e))?;
                case.own = Some(part);
                case.patches.clear();
            }
            // Without a finished document there is nothing to agree to, and the source is still needed.
            let unread = case.unread.as_mut().filter(|u| u.converted).ok_or(texts::GONE)?;
            unread.compare = None;
            (case.first, case.others, case.trail) = (None, vec![], Trail::default());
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
        let data = self.changed(id, &case)?;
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
                    trail: std::mem::take(&mut case.trail),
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
            // Word got a copy without the marks of removed things.
            case.gone.clear();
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
        case.trail = Trail::default();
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
        case.trail = first.trail;
        self.update(id, &case)?;
        lock(&self.shared.history).retain(|(h, _)| h != id);
        clear_out(&self.vault, id, &case);
        Ok(Value::Null)
    }

    fn view(&self, id: &str, case: &Case, package: &Package, ps: &[Paragraph]) -> Answer {
        let r = &case.review;
        let mut doubts: BTreeMap<usize, Vec<Range<usize>>> = BTreeMap::new();
        for (i, d) in &r.doubts {
            doubts.entry(*i).or_default().push(d.clone());
        }
        // What stands in the file for the translator. After a change it is still true of the values it knows.
        let last = Some(&case.replacements).filter(|l| !l.is_empty());
        let last = last.or(case.earlier.last()).or(case.frozen.last().map(|(l, _)| l));
        let (mut mocks, mut places) = (BTreeMap::<&str, &str>::new(), BTreeMap::<(usize, usize), &str>::new());
        for x in last.into_iter().flatten() {
            let key = x.mock.strip_prefix('X').is_some_and(|n| n.len() >= 4 && n.bytes().all(|b| b.is_ascii_digit()));
            // Until the file is saved again nobody knows what will stand there.
            if case.masked.is_none() && r.keyed.contains(&hide::identity(x.kind, &x.original)) != key {
                continue;
            }
            if case.masked.is_some() {
                places.insert((x.paragraph, x.range.start), &x.mock);
            }
            mocks.entry(&x.original).or_insert(&x.mock);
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
                        Some((kind, false)) => {
                            let mut piece = json!({"text": text, "from": utf16(&p.text, range.start), "kind": kind});
                            let stand_in = places.get(&(i, range.start)).or_else(|| mocks.get(text));
                            if let Some(mock) = stand_in {
                                piece["mock"] = json!(mock);
                            }
                            piece
                        }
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
            if r.fresh.contains(&i) {
                line["fresh"] = json!(true);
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
        let mut view = drawn(case, package, ps)?;
        merge(
            &mut view,
            json!({
                "id": id, "paragraphs": paragraphs, "undo": undo, "fresh": r.fresh.len(),
                "sent": case.masked,
            // A file for the translator was saved and does not hold the last changes.
            "old": case.masked.is_none() && !(case.earlier.is_empty() && case.frozen.is_empty()),
                "doubts": r.doubts.len(), "unchecked": !r.unchecked.is_empty(), "seen": case.seen, "kinds": kinds(ps, r),
                "looks": case.looks.iter().map(|(page, _)| page).collect::<Vec<_>>(),
                "starts": case.looks.iter().map(|(_, at)| at).collect::<Vec<_>>(),
            }),
        );
        Ok(view)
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
            lock(&self.shared.history).push((id.to_string(), Step { review: before, text: None, shape: None }));
        }
        self.view(id, &case, &package, &ps)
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
        if self.case(id)?.unread.is_some_and(|u| u.compare.is_some()) {
            return self.compare_step(id, false);
        }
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
            if let Some(shape) = step.shape {
                freeze(&mut case);
                let rest = case.patches.len().checked_sub(shape.patches).ok_or(texts::GONE)?;
                case.patches.truncate(rest);
                thaw(&mut case);
                case.looks = shape.looks;
                case.reading = reading(&self.package(id, &case, &case.patches)?.paragraphs().map_err(not_word)?);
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
        (case.hand, case.back) = (Hand::default(), Back::default());
        // The file itself is still where the person took it from.
        let _ = self.vault.drop_parts(id, |n| n == TRANSLATION);
    }

    /// Puts the text of one paragraph right, for example after a scan was read with a mistake.
    fn correct(&self, id: &str, paragraph: usize, text: &str) -> Answer {
        let _guard = lock(&self.shared.edit);
        let mut case = self.case(id)?;
        let (mut package, ps) = self.document(id, &case)?;
        let p = ps.get(paragraph).ok_or(texts::GONE)?;
        let Some(Rewritten { hunks, wanted, ps: now, patch: change }) = rewrite(&mut package, &ps, paragraph, text)?
        else {
            return if case.unread.is_some() { self.compare(id) } else { self.view(id, &case, &package, &ps) };
        };
        let before = case.review.clone();
        self.unsave(id, &mut case);
        let mut sent = Vec::new();
        case.carry(|list| {
            let after = carry(list, paragraph, &hunks, &wanted);
            sent.push((list.clone(), after.clone()));
            after
        });
        case.patches.push(change.clone());
        case.reading = reading(&now);
        follow(&mut case.review, paragraph, &hunks, &p.text, &now);
        if let Some(c) = case.unread.as_mut().and_then(|u| u.compare.as_mut()) {
            let page = c.page;
            c.good.remove(&page);
            let known = known(&case);
            let step = Change { page, patches: vec![change], words: true, before: known.clone(), after: known };
            case.trail.done.push(step);
            case.trail.undone.clear();
            self.update(id, &case)?;
            return self.compare(id);
        }
        self.update(id, &case)?;
        let back = edit::inverse(&p.text, &hunks);
        let step = Step { review: before, text: Some(Correction { paragraph, back, sent }), shape: None };
        lock(&self.shared.history).push((id.to_string(), step));
        self.view(id, &case, &package, &now)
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
        if case.unread.is_some() {
            return Err(texts::NOT_READ.into());
        }
        if !case.review.unchecked.is_empty() {
            return Err(texts::UNCHECKED_LEFT.into());
        }
        if !case.review.doubts.is_empty() {
            return Err(texts::DOUBTS_LEFT.into());
        }
        if !case.review.fresh.is_empty() {
            return self.seek(id);
        }
        self.document(id, &case)?;
        // The same texts as in the document; only their places in the file differ, as the marks are gone.
        let package = self.leaving(id, &case, &case.patches)?;
        let ps = package.paragraphs().map_err(|_| texts::GONE.to_string())?;
        let seed = u64::from_str_radix(id, 16).unwrap_or(0);
        // What the person has left visible is not hidden, and it is not a secret to look for either.
        let findings = chosen(&ps, &case.review);
        let left = (&case.review.allowed, &case.review.keyed);
        let mut h = hide::hide_with(&package, &ps, &findings, seed, left).map_err(|_| texts::NOT_HIDDEN.to_string())?;
        // There is nothing to ask when a mock itself looks like real data: other mocks help.
        for n in 1..=OTHER_MOCKS {
            if h.leaks.iter().all(|i| *i == usize::MAX)
                || !hide::exposed(&ps, &findings, &case.review.allowed).is_empty()
            {
                break;
            }
            h = hide::hide_with(&package, &ps, &findings, seed.wrapping_add(n), left)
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
        let pair = self.pair(id, &case)?;
        let ps = &pair.ps;
        let (_, list) = case.spellings.clone().ok_or(texts::GONE)?;
        if case.replacements.is_empty() {
            return Err(texts::REVIEW_CHANGED.into());
        }
        let found = self.searched(id, &case, &pair, &tell)?;
        let r = &found.restored;
        let places = |of: &[usize]| -> Vec<Value> {
            of.iter()
            .map(|i| {
                let x = &case.replacements[*i];
                let text = list.iter().find(|s| s.kind == x.kind && s.original == x.original).map_or(&x.original, |s| &s.text);
                json!({"kind": name(x.kind), "text": text, "mock": x.mock, "near": near(&ps[x.paragraph].text, &x.range)})
            })
            .collect()
        };
        let tight: Vec<Value> = r.tight.iter().map(|t| json!({"page": t.page, "text": t.text})).collect();
        let mut answer = json!({"path": null, "missing": places(&r.missing), "guessed": places(&r.guessed), "real": places(&r.real), "leftovers": r.leftovers, "untranslated": r.untranslated, "added": r.added, "tight": tight, "frame": r.mode == Mode::Frame, "count": case.replacements.len()});
        // Invented data may still stand in the text, and in a finished translation it looks like real data.
        // Rows that nobody has looked at do not forbid saving, but the person hears of them once.
        if !seen {
            let table = self.table(id, &case, &pair)?;
            if table["can_save"] != true || table["counts"]["check"] != 0 {
                answer["returning"] = table;
                return Ok(answer);
            }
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

/// The removed things that have their mark in this text, in the order of their places, and with them those that lie in
/// one of them.
fn waiting(package: &Package, gone: &[Gone]) -> (Vec<Gone>, Vec<Gone>) {
    let find = |part: &str, text: &str| -> Vec<Gone> {
        let list = shape::removed(text);
        list.iter().filter_map(|id| gone.iter().find(|g| g.id == *id && g.part == part)).cloned().collect()
    };
    let parts = package.entries.iter().map(|e| e.name.as_str()).filter(|n| is_page_part(n));
    let here: Vec<Gone> =
        parts.flat_map(|n| package.part_str(n).map(|text| find(n, text)).unwrap_or_default()).collect();
    let mut all = here.clone();
    let mut at = 0;
    while let Some(g) = all.get(at) {
        let inside = find(&g.part, &g.xml);
        all.extend(inside.into_iter().filter(|g| !here.contains(g)));
        at += 1;
    }
    (here, all)
}

/// Marks in the text where the lines for the stamps would go: after the row that a stamp lies on. Says which of the
/// stamps have corners: a round one is about as wide as it is high.
fn mark_stamps(package: &mut Package, pages: &[pdf::Page], origins: &[Origin], stamps: &[LeftOut]) -> BTreeSet<usize> {
    let mut corners = BTreeSet::new();
    let Ok(ps) = package.paragraphs() else { return corners };
    let (Some(main), Ok(numbers)) = (ps.first().map(|p| p.part.clone()), places(package)) else { return corners };
    let mut list = Vec::new();
    for (k, s) in stamps.iter().enumerate().filter(|(_, s)| s.kind == Left::Stamp) {
        let Some((n, page)) = s.page.checked_sub(1).and_then(|n| Some((n, pages.get(n)?))) else { continue };
        let own = || (0..ps.len()).filter(|&i| origins.get(i).and_then(|o| o.pages).is_some_and(|p| p.1 == n));
        let mut after = own().next_back();
        if let Some([left, top, right, bottom]) = s.place {
            let middle = (top + bottom) / 2.0 * page.height;
            // The lowest row that begins above the middle of the stamp; of equal ones the last.
            let above = own().filter_map(|i| Some((i, origins[i].at?))).filter(|(_, at)| f32::from(at[1]) <= middle);
            after = above.max_by_key(|(i, at)| (at[1], *i)).map(|(i, _)| i).or_else(|| own().next()).or(after);
            if (right - left) * page.width > 1.4 * (bottom - top) * page.height {
                corners.insert(k);
            }
        }
        list.extend(after.and_then(|i| numbers[i]).map(|place| (k, place)));
    }
    // Without the marks the stamps can still be written in by hand.
    if let Ok(text) = package.part_str(&main).map_err(|_| ShapeError::Gone).and_then(|x| shape::mark_stamps(x, &list)) {
        package.set(&main, text.into_bytes());
    }
    corners
}

/// A document as it leaves the program: without the marks of what the person has removed and without its pictures.
/// `first` is the document as it was stored.
fn without_marks(
    mut package: Package,
    gone: &[Gone],
    first: impl FnOnce() -> Result<Package, String>,
) -> Result<Package, String> {
    let refused = |_| texts::NOT_SAVED.to_string();
    let mut before = first()?;
    let names: Vec<String> = package.entries.iter().map(|e| e.name.clone()).filter(|n| is_page_part(n)).collect();
    if names.iter().all(|n| package.get(n) == before.get(n) && !package.part_str(n).is_ok_and(shape::is_marked)) {
        return Ok(package);
    }
    // Removed before the search: the stored text does not use these pictures any more.
    for g in gone {
        let text = format!("{}{}", before.part_str(&g.part).map_err(refused)?, g.xml);
        before.set(&g.part, text.into_bytes());
    }
    for name in names {
        let text = package.part_str(&name).map_err(refused)?;
        if shape::is_marked(text) {
            let text = shape::cleaned(text);
            package.set(&name, text.into_bytes());
        }
    }
    sanitize::drop_deleted(&mut package, &before).map_err(refused)?;
    Ok(package)
}

/// Another text of one paragraph.
struct Rewritten {
    hunks: Vec<Hunk>,
    wanted: String,
    ps: Vec<Paragraph>,
    patch: Patch,
}

/// Writes the text into the paragraph. Nothing if it is the same text.
fn rewrite(package: &mut Package, ps: &[Paragraph], paragraph: usize, text: &str) -> Result<Option<Rewritten>, String> {
    let refused = |_| texts::NOT_EDITED.to_string();
    let p = ps.get(paragraph).ok_or(texts::GONE)?;
    if !p.codes().is_empty() || p.text.is_empty() {
        return Err(texts::NOT_EDITED.into());
    }
    let hunks = edit::difference(&p.text, text).ok_or(texts::LINES_CHANGED)?;
    if hunks.is_empty() {
        return Ok(None);
    }
    let old = package.part_str(&p.part).map_err(refused)?.to_string();
    let change = ParagraphEdit { paragraph, replacements: edit::writable(&p.text, &hunks) };
    package.replace_exactly(ps, &[change]).map_err(refused)?;
    let now = package.paragraphs().map_err(refused)?;
    // Exactly this paragraph got exactly this text, and nothing else has moved.
    let wanted = crate::xml::splice(&p.text, hunks.clone());
    let same =
        |(i, (n, o)): (usize, (&Paragraph, &Paragraph))| n.text == *if i == paragraph { &wanted } else { &o.text };
    if now.len() != ps.len() || !now.iter().zip(ps).enumerate().all(same) {
        return Err(texts::NOT_EDITED.into());
    }
    let patch = patch(&p.part, &old, package.part_str(&p.part).map_err(refused)?);
    Ok(Some(Rewritten { hunks, wanted, ps: now, patch }))
}

/// Tells one state of the pages from another: the numbers of the things in it are good for this one only.
fn state(package: &Package) -> String {
    let parts = package.entries.iter().filter(|e| is_page_part(&e.name));
    print(&parts.flat_map(|e| e.data.iter().copied().chain([0xff])).collect::<Vec<u8>>())
}

/// The number of every paragraph in its part. Text outside paragraphs has none.
fn places(package: &Package) -> Result<Vec<Option<usize>>, String> {
    let gone = |_| texts::GONE.to_string();
    let mut known: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut out = Vec::new();
    for (p, place) in package.placed_paragraphs().map_err(gone)? {
        if !known.contains_key(&p.part) {
            known.insert(p.part.clone(), shape::lines(package.part_str(&p.part).map_err(gone)?));
        }
        let here = (!place.whole.is_empty()).then_some(place.whole.start);
        out.push(here.and_then(|at| known.get(&p.part)?.binary_search(&at).ok()));
    }
    Ok(out)
}

/// Everything the window needs to draw the document page by page. Pictures are asked for one by one.
fn drawn(case: &Case, package: &Package, ps: &[Paragraph]) -> Answer {
    sheets(package, ps, &case.gone, case.own.is_some() || !is_paper(&case.title), &case.title)
}

fn sheets(package: &Package, ps: &[Paragraph], gone: &[Gone], styled: bool, title: &str) -> Answer {
    let mut parts = serde_json::Map::new();
    for name in package.entries.iter().map(|e| e.name.as_str()).filter(|n| {
        // What Word saves relies on its styles and lists; what the program makes says everything in its place.
        is_page_part(n) || styled && ["word/styles.xml", "word/numbering.xml"].contains(n)
    }) {
        parts.insert(name.to_string(), json!(package.part_str(name).map_err(|_| texts::GONE.to_string())?));
    }
    let mut lines = Vec::new();
    for (i, (p, place)) in ps.iter().zip(places(package)?).enumerate() {
        // The number of the paragraph in its part: the window counts them in the same order.
        lines.push(json!({"i": i, "part": p.part, "n": place, "text": p.text, "fixed": !p.codes().is_empty()}));
    }
    let gone = waiting(package, gone).0;
    let gone: Vec<Value> = gone
        .iter()
        .map(|g| json!({"id": g.id, "part": g.part, "kind": g.kind, "away": g.away, "xml": g.xml}))
        .collect();
    Ok(json!({"title": title, "parts": parts, "lines": lines, "state": state(package), "gone": gone}))
}

/// Adds the fields of one answer to another.
fn merge(view: &mut Value, more: Value) {
    if let (Some(view), Value::Object(more)) = (view.as_object_mut(), more) {
        view.extend(more);
    }
}

fn known(case: &Case) -> Known {
    let starts = case.unread.as_ref().and_then(|u| u.compare.as_ref()).map(|c| c.starts.clone());
    Known { unchecked: case.review.unchecked.clone(), starts: starts.unwrap_or_default(), looks: case.looks.clone() }
}

/// The document has changed on this page, and this is known about its paragraphs now.
fn learn(case: &mut Case, known: Known, page: usize, ps: &[Paragraph]) {
    case.review =
        Review { findings: vec![vec![]; ps.len()], unchecked: known.unchecked, ..std::mem::take(&mut case.review) };
    case.looks = known.looks;
    case.reading = reading(ps);
    if let Some(c) = case.unread.as_mut().and_then(|u| u.compare.as_mut()) {
        (c.starts, c.page, c.agreed) = (known.starts, page, false);
        c.good.remove(&page);
    }
}

/// What the window asks to do with the things of the document.
enum Asked {
    Do(Act),
    Back(Vec<usize>),
    /// Lines for stamps of the original that are not in the document, with their words, and the way back.
    Stamps(Vec<(usize, String)>),
    NoStamps(Vec<usize>),
}

/// What came of a change of the pages.
struct Reshaped {
    patches: Vec<Patch>,
    /// The paragraph from which each one comes.
    from: Vec<Option<usize>>,
    ps: Vec<Paragraph>,
    starts: Vec<usize>,
    gone: Vec<Gone>,
    items: Vec<Item>,
}

/// Removes, moves, adds or brings back things of a document. `starts` are the paragraphs where its pages begin.
fn reshape(
    package: &mut Package,
    old: &[Paragraph],
    act: &Asked,
    (items, back): (&[Item], &[&Gone]),
    starts: &[usize],
) -> Result<Reshaped, String> {
    let refused = |_| texts::SHAPE_REFUSED.to_string();
    let (was, main) = (places(package)?, old.first().map(|p| p.part.clone()).unwrap_or_default());
    let number = |i: &usize| was.get(*i).copied().flatten().unwrap_or(usize::MAX);
    let parts: BTreeSet<String> =
        items.iter().map(|i| i.part.clone()).chain(back.iter().map(|g| g.part.clone())).collect();
    let parts = if parts.is_empty() { BTreeSet::from([main.clone()]) } else { parts };
    let texts_of = |package: &Package| -> Result<Vec<String>, String> {
        parts.iter().map(|p| Ok(package.part_str(p).map_err(refused)?.to_string())).collect()
    };
    let xml = texts_of(package)?;
    let numbers: Vec<usize> = starts.iter().map(number).collect();
    let done = match &act {
        Asked::Do(act) => shape::change(package, &main, items, act, &numbers),
        Asked::Back(_) => shape::restore(package, &main, back, &numbers),
        Asked::Stamps(list) => shape::write_stamps(package, &main, list, &numbers),
        Asked::NoStamps(list) => shape::clear_stamps(package, &main, list, &numbers),
    }
    .map_err(|e| match e {
        ShapeError::Gone => texts::SHAPE_STALE,
        ShapeError::Refused => texts::SHAPE_REFUSED,
        ShapeError::Edge => texts::SHAPE_EDGE,
        ShapeError::Joined => texts::SHAPE_JOINED,
    })?;
    let new = package.paragraphs().map_err(refused)?;
    if new.iter().all(|p| p.text.trim().is_empty()) {
        return Err(texts::SHAPE_EMPTY.into());
    }
    let now = places(package)?;
    let index: BTreeMap<(&str, usize), usize> =
        old.iter().zip(&was).enumerate().filter_map(|(i, (p, n))| Some(((p.part.as_str(), (*n)?), i))).collect();
    let from: Vec<Option<usize>> = new
        .iter()
        .zip(&now)
        .map(|(p, n)| {
            let n = (*n)?;
            let n = done.from.get(&p.part).map_or(Some(n), |list| list.get(n).copied().flatten())?;
            index.get(&(p.part.as_str(), n)).copied()
        })
        .collect();
    // No word may change in any paragraph; one that had to stay for its page may only be empty.
    let same =
        |(p, from): (&Paragraph, &Option<usize>)| from.is_none_or(|o| p.text == old[o].text || p.text.is_empty());
    if !new.iter().zip(&from).all(same) {
        return Err(texts::SHAPE_REFUSED.into());
    }
    let place = |n: usize| new.iter().zip(&now).position(|(p, k)| p.part == main && *k == Some(n)).unwrap_or(new.len());
    let starts: Vec<usize> = done.starts.iter().map(|&n| place(n)).collect();
    let patches: Vec<Patch> = parts
        .iter()
        .zip(xml.iter().zip(&texts_of(package)?))
        .filter(|(_, (old, new))| old != new)
        .map(|(part, (old, new))| patch(part, old, new))
        .collect();
    Ok(Reshaped { patches, from, ps: new, starts, gone: done.gone, items: done.items })
}

impl Asked {
    fn items(&self, args: &Value) -> Result<Vec<Item>, String> {
        match self {
            Self::Do(_) => serde_json::from_value(args["items"].clone()).map_err(|_| texts::UNKNOWN_COMMAND.into()),
            _ => Ok(vec![]),
        }
    }

    fn back<'a>(&self, gone: &'a [Gone]) -> Vec<&'a Gone> {
        match self {
            Self::Back(ids) => gone.iter().filter(|g| ids.contains(&g.id)).collect(),
            _ => vec![],
        }
    }
}

/// What the line for each stamp says, in the language of the document, and what is there now.
fn stamp_lines(case: &Case, package: &Package) -> Vec<(usize, String, &'static str)> {
    let Some(c) = case.unread.as_ref().and_then(|u| u.compare.as_ref()) else { return vec![] };
    let ps = package.paragraphs().unwrap_or_default();
    let Some(Ok(text)) = ps.first().map(|p| package.part_str(&p.part)) else { return vec![] };
    let lang = Lang::detect(&ps.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n"));
    let (without, lines) = shape::stamps(text);
    let say = |k: usize| named::stamp(c.corners.contains(&k), lang);
    let without = without.into_iter().map(|k| (k, say(k), "out"));
    let lines = lines.into_iter().map(|(k, words)| (k, say(k), if words == say(k) { "in" } else { "own" }));
    without.chain(lines).collect()
}

/// `first`: the number for the next removed thing.
fn asked(args: &Value, case: &Case, package: &Package, first: usize) -> Result<Asked, String> {
    let one = args["stamp"].as_u64().and_then(|n| usize::try_from(n).ok());
    let stamps = |states: &[&str]| {
        let all = stamp_lines(case, package).into_iter();
        all.filter(|(k, _, state)| states.contains(state) && one.is_none_or(|o| o == *k)).collect::<Vec<_>>()
    };
    let points = |k: &str| args[k].as_f64().filter(|v| v.is_finite()).unwrap_or_default() as f32;
    Ok(Asked::Do(match args["act"].as_str().unwrap_or_default() {
        "delete" => Act::Delete { first },
        "back" => {
            let ids = serde_json::from_value(args["ids"].clone()).map_err(|_| texts::UNKNOWN_COMMAND)?;
            return Ok(Asked::Back(ids));
        }
        "stamps" => return Ok(Asked::Stamps(stamps(&["out"]).into_iter().map(|(k, words, _)| (k, words)).collect())),
        // A line that the person has corrected goes only when they have said so.
        "no_stamps" => {
            let states: &[&str] = if args["all"] == true { &["in", "own"] } else { &["in"] };
            return Ok(Asked::NoStamps(stamps(states).into_iter().map(|(k, ..)| k).collect()));
        }
        "up" => Act::Up,
        "down" => Act::Down,
        "move" => Act::Move { dx: points("dx"), dy: points("dy") },
        "add" => Act::Add {
            text: args["text"].as_str().unwrap_or_default().to_string(),
            at: args["x"].is_number().then(|| [points("x"), points("y"), points("width")]),
        },
        _ => return Err(texts::UNKNOWN_COMMAND.into()),
    }))
}

/// Ranges of paragraphs after a change. `from`: the paragraph from which each one comes.
fn moved(ranges: &[Range<usize>], from: &[Option<usize>], new: &[Paragraph]) -> Vec<Range<usize>> {
    let inside =
        |i: usize| !new[i].text.trim().is_empty() && from[i].is_some_and(|o| ranges.iter().any(|u| u.contains(&o)));
    let mut out: Vec<Range<usize>> = Vec::new();
    for i in (0..new.len()).filter(|&i| inside(i)) {
        match out.last_mut() {
            Some(last) if last.end == i => last.end += 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// The marks go with their paragraphs. A new paragraph, or one that has come back, is looked through at once by the
/// rules and by what is hidden elsewhere, and by the model before the file is saved.
fn follow_shape(r: &mut Review, from: &[Option<usize>], new: &[Paragraph]) {
    let old = std::mem::take(&mut r.findings);
    let whole = |i: usize| from[i].filter(|_| !new[i].text.is_empty());
    r.findings = (0..new.len()).map(|i| whole(i).map_or(vec![], |o| old[o].clone())).collect();
    let to: BTreeMap<usize, usize> = (0..new.len()).filter_map(|i| Some((whole(i)?, i))).collect();
    for places in [&mut r.doubts, &mut r.warned] {
        *places = std::mem::take(places).into_iter().filter_map(|(o, d)| Some((*to.get(&o)?, d))).collect();
        places.sort_by_key(|(i, d)| (*i, d.start));
    }
    r.unchecked = moved(&r.unchecked, from, new);
    r.fresh = r.fresh.iter().filter_map(|o| to.get(o).copied()).collect();
    for i in (0..new.len()).filter(|&i| from[i].is_none() && !new[i].text.trim().is_empty()) {
        seek(r, i, std::slice::from_ref(&(0..new[i].text.len())), new);
        r.fresh.insert(i);
    }
}

/// Files sent before the text changes in a way that their places cannot follow keep the text of their time.
fn freeze(case: &mut Case) {
    let patches = case.patches.clone();
    case.frozen.extend(std::mem::take(&mut case.earlier).into_iter().map(|list| (list, patches.clone())));
}

/// Files made of exactly the text that is there now fit it again.
fn thaw(case: &mut Case) {
    let (now, other) = std::mem::take(&mut case.frozen).into_iter().partition(|(_, p)| *p == case.patches);
    case.frozen = other;
    let now: Vec<(Vec<Replacement>, Vec<Patch>)> = now;
    case.earlier.extend(now.into_iter().map(|(list, _)| list));
}

/// Whether more than words has changed: this cannot be repeated when a page is read again.
fn reshaped(trail: &Trail) -> bool {
    trail.done.iter().any(|c| !c.words)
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
    let needed = case.needed();
    let _ =
        vault.drop_parts(id, |n| (n.starts_with(OWN) || n == DOCUMENT || n.starts_with(SECOND)) && !needed.contains(n));
}

/// The case first: it must never promise a file that is gone.
fn lighten(vault: &Vault, id: &str, case: &mut Case, whole: bool) {
    case.looks.clear();
    case.gone.clear();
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
/// A key in place of made-up words for this value, or made-up words again.
fn other(ps: &[Paragraph], r: &mut Review, paragraph: usize, from: usize) {
    let Some(text) = ps.get(paragraph).map(|p| &p.text) else { return };
    let Some(f) = r.findings[paragraph].iter().find(|f| utf16(text, f.range.start) == from) else { return };
    let name = hide::identity(f.kind, &text[f.range.clone()]);
    if !r.keyed.remove(&name) {
        r.keyed.insert(name);
    }
}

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
        // The space beside a word that was taken away is not a part of the value.
        let (start, value) = (range.start, &text[range]);
        let lead = value.len() - value.trim_start().len();
        let range = start + lead..start + lead + value.trim().len();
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
    r.findings[paragraph] = list;
    let fresh: Vec<Range<usize>> = edit::inverse(old, hunks).into_iter().map(|(at, _)| at).collect();
    seek(r, paragraph, &fresh, ps);
    r.fresh.insert(paragraph);
    for places in [&mut r.doubts, &mut r.warned] {
        for (_, d) in places.iter_mut().filter(|(i, _)| *i == paragraph) {
            *d = edit::moved(d, hunks);
        }
        places.retain(|(i, d)| *i != paragraph || solid(d));
        places.dedup();
    }
}

/// Looks through new words of a paragraph: by the rules, and for what is hidden elsewhere.
fn seek(r: &mut Review, paragraph: usize, fresh: &[Range<usize>], ps: &[Paragraph]) {
    let text = &ps[paragraph].text;
    let mut list = std::mem::take(&mut r.findings[paragraph]);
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
    r.left.extend(values.iter().cloned());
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
            // Found by the search as well: it stays hidden even if this kind of data is switched off later.
            let same = r.findings[i].iter().filter(|f| overlaps(&f.range, &p));
            r.by_hand.extend(same.map(|f| text[f.range.clone()].to_lowercase()).collect::<Vec<_>>());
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
    /// When the first name was asked about.
    names: Option<std::time::Instant>,
}

/// The rules have written every name already, so a second opinion is worth only a short wait: without a graphics card
/// one name takes seconds.
const NAMES: Duration = Duration::from_secs(20);

/// After so many unread pages in a row the rest of the document is left for a person instead of loading the model
/// again for every page.
const MISSES: usize = 3;

impl<'a> Steady<'a> {
    fn new(mind: &'a mut Option<Box<dyn Mind>>, wake: &'a Wake, shared: &'a Shared) -> Self {
        Self { mind, wake, shared, plain: false, lost: false, misses: 0, names: None }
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
        self.ask(|mind| mind.translate(text, from, to))
    }

    fn name(&mut self, text: &str, from: Lang, to: Lang) -> Option<String> {
        let start = *self.names.get_or_insert_with(std::time::Instant::now);
        if start.elapsed() > NAMES { None } else { self.ask(|mind| mind.name(text, from, to)) }
    }
}

impl Steady<'_> {
    fn ask(&mut self, question: impl Fn(&mut dyn Mind) -> Option<String>) -> Option<String> {
        self.shared.hold();
        for restarts in 0..3 {
            if self.cancelled() || restarts > 0 && !self.restart(restarts == 2) {
                return None;
            }
            let Some(mind) = self.mind.as_deref_mut() else { continue };
            let found = question(mind);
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
    stamps: Vec<LeftOut>,
    corners: BTreeSet<usize>,
    languages: Option<Languages>,
}

/// Applies the corrections of the person to the stored document.
fn patched(data: &[u8], patches: &[Patch]) -> Result<Package, String> {
    apply(Package::read(data).map_err(|_| texts::GONE.to_string())?, patches)
}

fn apply(mut package: Package, patches: &[Patch]) -> Result<Package, String> {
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
        (c.starts, c.poor, c.stamps, c.languages) = (made.starts, made.poor, made.stamps, made.languages);
        c.corners = made.corners;
        // From now on the case names the language itself, so the same version is found again.
        unread.take = c.languages.as_ref().map_or(Take::Auto, |l| l.taken.map_or(Take::Both, Take::Only));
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
                Job::Read(path, new) => self.read(&path, new),
                Job::Resume(id) => self.go_on(&id).map(Status::Ready),
                Job::Seek(id) => self.seek(&id).map(Status::Ready),
                Job::Turn { id, page, by } => self.turn(&id, page, by).map(Status::Ready),
                Job::Form { id, form, take } => self.reshape(&id, form, take).map(Status::Ready),
                Job::Match { data, case } => self.find_case(data, case).map(Status::Ready),
            }));
            let status = match result {
                Ok(Ok(status)) => status,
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

    fn read(&mut self, path: &Path, new: bool) -> Result<Status, String> {
        let data = source(path)?;
        if !new && let Some(status) = self.translation(path, &data)? {
            return Ok(status);
        }
        // Better now than after a long reading. The file and what is made of it lie side by side for a while.
        let size = data.len().saturating_mul(2);
        guard::disk(&self.shared.data, size).map_err(|_| texts::NO_DISK.to_string())?;
        self.vault.room(size).map_err(|e| unsaved(&e))?;
        let title = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let form = lock(&self.shared.settings).form.unwrap_or_default();
        let unread = Unread { print: print(&data), form, ..Unread::default() };
        // The same file again: go on instead of beginning anew.
        let mut known = self
            .vault
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, c)| c.title == title && c.unread.as_ref().is_some_and(|u| u.print == unread.print));
        if let Some((id, _)) = known.next() {
            return self.go_on(&id).map(Status::Ready);
        }
        let mut case = Case::new(title, Lang::Ru);
        case.unread = Some(unread);
        let id = self.vault.add(&case, &data).map_err(|_| texts::NOT_SAVED.to_string())?;
        drop(data);
        self.go_on(&id).map(Status::Ready)
    }

    /// Whether the opened file is a translation that has come back. Nothing for a new document.
    fn translation(&mut self, path: &Path, data: &[u8]) -> Result<Option<Status>, String> {
        /// With fewer hidden values than this a new document may hold them all by chance.
        const SURE: usize = 3;
        let cases = self.vault.list().map_err(|_| texts::GONE.to_string())?;
        let begun = |c: &Case| c.unread.as_ref().is_some_and(|u| u.print == print(data));
        if cases.iter().any(|(_, c)| begun(c)) {
            return Ok(None);
        }
        let sent = Package::read(data).map_err(not_word)?;
        let Some((id, fitting)) = self.belongs(&sent, None)? else {
            let awaited = cases.iter().any(|(_, c)| c.masked.is_some() && c.finished.is_none() && !c.returned);
            return Ok(awaited.then(|| Status::Unsure(path.to_path_buf(), None)));
        };
        let values: BTreeSet<&str> = fitting.replacements.iter().map(|r| r.mock.as_str()).collect();
        if values.len() < SURE {
            return Ok(Some(Status::Unsure(path.to_path_buf(), Some(id))));
        }
        self.step("matching", 0, 0);
        self.find_case(Some(data.to_vec()), Some(id)).map(|id| Some(Status::Returned(id)))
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
                self.convert(&data, pdf, id, &case, &BTreeMap::new(), (unread.form, unread.take))?
            } else {
                Converted {
                    file: data,
                    seen: vec![],
                    unclear: vec![],
                    looks: vec![],
                    starts: vec![],
                    poor: BTreeSet::new(),
                    stamps: vec![],
                    corners: BTreeSet::new(),
                    languages: None,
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
            case.part = None;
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

    /// Reads the paragraphs that were changed after the search, with their neighbours. What it finds is added to the
    /// marks; what the person has left visible stays so.
    fn seek(&mut self, id: &str) -> Result<String, String> {
        const AROUND: usize = 2;
        let case = self.vault.case(id).map_err(|_| texts::GONE.to_string())?;
        let ps = corrected(&self.vault, id, &case, &case.patches)?.paragraphs().map_err(not_word)?;
        let fresh = &case.review.fresh;
        let near = |i: &usize| fresh.iter().any(|f| f.abs_diff(*i) <= AROUND);
        let list: Vec<usize> = (0..ps.len()).filter(near).collect();
        let part: Vec<Paragraph> = list.iter().map(|&i| ps[i].clone()).collect();
        self.awake()?;
        let shared = Arc::clone(&self.shared);
        let job = self.job;
        let mut finder = Steady::new(&mut self.mind, &self.wake, &shared);
        let d = detect::detect(&part, &mut finder, |page, pages| {
            shared.tell(job, Status::Working { step: "reading", page, pages });
        });
        if shared.cancelled() {
            return Err(String::new());
        }
        let _guard = lock(&shared.edit);
        let mut now = self.vault.case(id).map_err(|_| texts::GONE.to_string())?;
        if now.review != case.review || now.patches != case.patches {
            // Changed meanwhile: it is read again at the next saving.
            return Ok(id.to_string());
        }
        let r = &mut now.review;
        for (k, &i) in list.iter().enumerate().filter(|(_, i)| case.review.fresh.contains(i)) {
            let text = &ps[i].text;
            for f in &d.findings[k] {
                let known = r.findings[i].iter().any(|x| overlaps(&x.range, &f.range));
                if !known && !r.left.contains(&text[f.range.clone()].to_lowercase()) {
                    r.findings[i].push(f.clone());
                }
            }
            r.findings[i].sort_by_key(|f| f.range.start);
            for (_, x) in d.doubts.iter().filter(|(n, _)| *n == k) {
                let known = r.findings[i].iter().any(|f| overlaps(&f.range, x));
                let asked = r.doubts.iter().any(|(n, y)| *n == i && overlaps(x, y));
                if !known && !asked && !r.left.contains(&text[x.clone()].to_lowercase()) {
                    r.doubts.push((i, x.clone()));
                }
            }
            if d.unchecked_pages.iter().any(|u| u.contains(&k)) && !r.unchecked.iter().any(|u| u.contains(&i)) {
                r.unchecked.push(i..i + 1);
            }
        }
        r.doubts.sort_by_key(|(i, d)| (*i, d.start));
        r.fresh.clear();
        self.vault.update(id, &now).map_err(|_| texts::NOT_SAVED.to_string())?;
        Ok(id.to_string())
    }

    /// Makes the document in its other form. The pages are not read again.
    fn reshape(&mut self, id: &str, form: Form, take: Take) -> Result<String, String> {
        let gone = || texts::GONE.to_string();
        let mut case = self.vault.case(id).map_err(|_| gone())?;
        let mut unread = case.unread.clone().ok_or_else(gone)?;
        let c = unread.compare.clone().ok_or_else(gone)?;
        let source = self.vault.get(id, SOURCE).map_err(|_| gone())?;
        guard::disk(&self.shared.data, source.len()).map_err(|_| texts::NO_DISK.to_string())?;
        let pdf = source.starts_with(b"%PDF");
        let made = self.convert(&source, pdf, id, &case, &c.turns, (form, take)).map_err(|stop| match stop {
            Stop::Useless(message) | Stop::Later(message) => message,
        })?;
        let _guard = lock(&self.shared.edit);
        let ps = Package::read(&made.file).and_then(|p| p.paragraphs()).map_err(not_word)?;
        let part = case.spare_part();
        self.vault.put(id, part.as_deref().unwrap_or(DOCUMENT), &made.file).map_err(|e| unsaved(&e))?;
        let mut fresh = case.clone();
        unread.compare = Some(Compare { page: c.page, turns: c.turns, ..Compare::default() });
        settle(&mut fresh, &mut unread, made, &ps);
        case.swap(Version {
            form,
            take: unread.take,
            part,
            own: None,
            first: None,
            patches: vec![],
            review: fresh.review,
            reading: fresh.reading,
            seen: fresh.seen,
            looks: fresh.looks,
            compare: unread.compare.unwrap_or_default(),
            combs: true,
            trail: Trail::default(),
        });
        self.vault.update(id, &case).map_err(|_| texts::NOT_SAVED.to_string())?;
        Ok(id.to_string())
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
        let made = self.convert(&source, pdf, id, &case, &turns, (unread.form, unread.take)).map_err(|stop| {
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
        // Where paragraphs were moved, nobody can say which old text a new one was: the window has warned about this.
        let patches = if reshaped(&case.trail) { None } else { repeat(&old, &fixed, &made.file) }.unwrap_or_default();
        let ps = patched(&made.file, &patches)?.paragraphs().map_err(not_word)?;
        // The document and what belongs to it must not part. After a stop between the two writes the case says that
        // its document is still to be made from the source: nothing about the old one is taken for the new one.
        let settled = unread.clone();
        case.unread = Some(Unread { converted: false, compare: None, page: unread.page.max(1), ..unread });
        case.patches.clear();
        // The other form is made anew from the new page when it is asked for.
        (case.trail, case.others) = (Trail::default(), vec![]);
        case.combs = true;
        case.reading.clear();
        case.review = Review::default();
        self.vault.update(id, &case).map_err(|_| texts::NOT_SAVED.to_string())?;
        self.vault.put(id, case.base(), &made.file).map_err(|_| texts::NOT_SAVED.to_string())?;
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
        (form, take): (Form, Take),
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
        let (mut package, origins, stamps, languages) = layout::traced_as(&pages, form, take);
        let corners = mark_stamps(&mut package, &pages, &origins, &stamps);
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
            stamps,
            corners,
            languages,
            starts,
            poor: blurred.iter().chain(&poor).map(|n| n + 1).collect(),
            looks: looks.collect(),
            file: package.write().map_err(|_| Stop::Later(texts::NOT_SAVED.into()))?,
            seen: seen.iter().chain(&inside).map(|i| i + 1).collect::<BTreeSet<_>>().into_iter().collect(),
            unclear: layout::doubtful(&origins, &filled, &blurred),
        })
    }

    /// The document this translation belongs to, with the replacements of the very file that was translated.
    fn belongs(&self, sent: &Package, chosen: Option<&str>) -> Result<Option<(String, Case)>, String> {
        let mut best: Option<(f32, String, Case)> = None;
        for (id, case) in self.vault.list().map_err(|_| texts::GONE.to_string())? {
            if chosen.is_some_and(|c| c != id) {
                continue;
            }
            // The newest file first: an earlier one must fit better to be taken.
            let now = std::iter::once((&case.replacements, case.base.as_ref()));
            let earlier = case.earlier.iter().rev().map(|list| (list, None));
            let frozen = case.frozen.iter().rev().map(|(list, patches)| (list, Some(patches)));
            // Files of one document share stand-ins. All of a short list found says less than nearly all of a long one:
            // otherwise the data that only the long one knows would not come back.
            let mut own: Option<(f32, f32, Case)> = None;
            for (list, base) in now.chain(earlier).chain(frozen) {
                if list.is_empty() {
                    continue;
                }
                let source = Source { package: sent, paragraphs: &[], replacements: list, lang: case.lang };
                let score = restore::likeness(&source, sent).unwrap_or(0.0);
                let weight = score * score * list.len() as f32;
                if own.as_ref().is_none_or(|(w, ..)| weight > *w) {
                    let mut fitting = case.clone();
                    fitting.replace(list.clone());
                    fitting.base = base.cloned();
                    own = Some((weight, score, fitting));
                }
            }
            if let Some((_, score, fitting)) = own.filter(|(_, s, _)| best.as_ref().is_none_or(|(b, ..)| s > b)) {
                best = Some((score, id, fitting));
            }
        }
        Ok(best.filter(|(score, ..)| *score >= 0.3).map(|(_, id, case)| (id, case)))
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
        let (id, case) = self.belongs(&sent, chosen.as_deref())?.ok_or(texts::STRANGER)?;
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
            if self.vault.get(&id, TRANSLATION).ok().is_none_or(|old| old != data) {
                // What was said about places and what was changed belongs to the file that came before. It goes first:
                // it must never meet the new file.
                (fresh.hand, fresh.back) = (Hand::default(), Back::default());
                self.vault.update(&id, &fresh).map_err(|_| texts::NOT_SAVED.to_string())?;
                self.vault.put(&id, TRANSLATION, &data).map_err(|_| texts::NOT_SAVED.to_string())?;
            }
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
                    || restore::is_foreign_name(r, case.lang, to)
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

    /// No new number is a real one from another place, whatever the kinds are.
    #[test]
    fn a_new_number_is_never_another_hidden_one() {
        let values = [
            (Kind::Other, "По словам соседа, ", "мхов 123 456 789 912 234"),
            (Kind::Address, "Заявитель живёт по адресу ", "ул. Садовая, д. 345, кв. 678"),
            (Kind::Address, "Работает по адресу ", "ул. Лесная, д. 543"),
            (Kind::DocNumber, "Справка выдана за ", "517"),
            (Kind::DocNumber, "Договор аренды ", "4014"),
            (Kind::Number, "Ящик в архиве ", "862"),
            (Kind::Amount, "Оплачено рублей: ", "9 125"),
            (Kind::Phone, "Звонить вечером ", "29 614"),
            (Kind::Org, "Работу выполнило ", "ООО «Ромашка 777»"),
        ];
        let package =
            Package::plain(&values.map(|(_, before, v)| format!("{before}{v}")).each_ref().map(String::as_str));
        let ps = package.paragraphs().unwrap();
        let place = |(p, (kind, before, _)): (&Paragraph, (Kind, &str, &str))| {
            vec![Finding::new(before.len()..p.text.len(), kind)]
        };
        let findings: Vec<Vec<Finding>> = ps.iter().zip(values).map(place).collect();
        let real =
            ["123", "456", "789", "912", "234", "345", "678", "543", "517", "4014", "862", "9125", "29614", "777"];
        let mut keys = 0;
        for seed in 0..500 {
            let h = hide::hide(&package, &ps, &findings, seed).unwrap();
            assert!(h.leaks.is_empty() && h.unsure.is_empty(), "seed {seed}");
            for r in &h.replacements {
                let whole: String = r.mock.chars().filter(char::is_ascii_digit).collect();
                let mut runs = r.mock.split(|c: char| !c.is_ascii_digit());
                assert!(!real.contains(&whole.as_str()), "seed {seed}: «{}» → «{}»", r.original, r.mock);
                assert!(!runs.any(|n| real.contains(&n)), "seed {seed}: «{}» → «{}»", r.original, r.mock);
                keys += usize::from(r.mock.starts_with('X'));
            }
        }
        // A key instead of a plausible number is the last way out.
        assert!(keys * 50 < 500 * values.len(), "{keys} keys");
    }

    /// A long table of sums leaves no short number free, and still no sum becomes a key.
    #[test]
    fn a_long_table_of_sums_keeps_plausible_numbers() {
        let sums: Vec<String> =
            (0..900).map(|n| format!("{} {:03},{:02}", 1 + n % 97, (n * 37) % 1000, n % 100)).collect();
        let package = Package::plain(&sums.iter().map(String::as_str).collect::<Vec<_>>());
        let ps = package.paragraphs().unwrap();
        let findings: Vec<Vec<Finding>> =
            ps.iter().map(|p| vec![Finding::new(0..p.text.len(), Kind::Amount)]).collect();
        let h = hide::hide(&package, &ps, &findings, 1).unwrap();
        let real: BTreeSet<&str> = sums.iter().map(String::as_str).collect();
        let keys = h.replacements.iter().filter(|r| r.mock.starts_with('X')).count();
        let shown = h.replacements.iter().filter(|r| real.contains(r.mock.as_str())).count();
        assert_eq!((keys, shown), (0, 0));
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
                    let long = |t: &str| -> Vec<String> {
                        let runs = t.split(|c: char| !c.is_ascii_digit()).filter(|n| n.len() > 2);
                        runs.map(str::to_string).collect()
                    };
                    let real: BTreeSet<String> = values.iter().flat_map(|v| long(v)).collect();
                    for p in out.iter().skip(1) {
                        if let Some(n) = long(&p.text).iter().find(|n| real.contains(*n)) {
                            bad.push(format!("document {document}, seed {seed}: real number {n} in «{}»", p.text));
                        }
                    }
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
            let known = [
                (Kind::Person, "Зуев Игорь Павлович"),
                (Kind::City, "Минск"),
                (Kind::Position, "нотариус"),
                (Kind::Org, "Лютик"),
            ];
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
            let answer = self.desk.call(command, &args).unwrap_or_else(|e| panic!("{command}: {e}"));
            if command == "save" && answer["step"] == "reading" {
                // What was changed after the search is read first.
                assert_eq!(self.wait()["state"], "ready");
                return self.ok(command, args);
            }
            answer
        }
        /// Does something with the things of the document that is shown now.
        fn shape(&self, view: &str, id: &str, act: &str, more: Value) -> Value {
            let mut args = json!({"id": id, "state": self.ok(view, json!({ "id": id }))["state"], "act": act});
            merge(&mut args, more);
            self.ok("compare_change", args)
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
            let mut answer = self.wait();
            if answer["state"] == "unsure" {
                // Another one is with the translator.
                self.ok("open", json!({"path": path, "new": true}));
                answer = self.wait();
            }
            answer["id"].as_str().expect("document processed").to_string()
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
        let done = t.ok("finish", json!({"id": id, "seen": true}));
        let out = lines(&done["path"]);
        assert_eq!(out[0], "Città di Minsk, 14.03.2024", "{done}");
        assert!(out[1].contains("Il venditore Zuyeu Ihar Paulavich e la sua ditta"), "{out:?}");
        assert!(out[2].contains("187 500 rubli"), "{out:?}");
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "ready");
        // Saving again does not overwrite the previous file.
        assert_ne!(t.ok("finish", json!({"id": id, "seen": true}))["path"], done["path"]);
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
        let (done, edited) = (
            path(t.ok("finish", json!({"id": id, "seen": true}))),
            path(t.ok("finish", json!({"id": id, "seen": true}))),
        );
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
        t.ok("finish", json!({"id": id, "seen": true}));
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
        t.ok("open", json!({"path": later, "new": true}));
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

    /// Everything on the pages is changed in the program itself; each step can be taken back, after a restart too.
    #[test]
    fn pages_are_changed_in_the_window() {
        let mut t = table("shape");
        let id = &paper(&t, &["Первая страница", "Город Минск, Зуев Игорь Павлвич", "Третья страница"]);
        let args = json!({ "id": id });
        let part = "word/document.xml";
        let change = |t: &Table, act: &str, n: usize, text: &str| {
            let state = t.ok("compare", json!({ "id": id }))["state"].clone();
            let items = json!([{"part": part, "kind": "p", "n": n}]);
            t.desk.call("compare_change", &json!({"id": id, "state": state, "act": act, "items": items, "text": text}))
        };
        let words = |view: &Value| -> Vec<String> {
            view["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap().to_string()).collect()
        };
        let first = t.ok("compare", args.clone());
        assert_eq!((&first["undo"], &first["redo"], &first["form"]), (&json!(false), &json!(false), &json!("text")));
        t.ok("compare_page", json!({"id": id, "page": 2, "good": true}));
        let fixed = "Город Минск, Ромашкин Олег Ильич";
        t.ok("edit", json!({"id": id, "paragraph": 1, "text": fixed}));
        assert_eq!(t.ok("compare", args.clone())["good"], json!([]), "a changed page is looked at again");
        let view = change(&t, "add", 0, "Новая строка").unwrap();
        assert_eq!(view["items"], json!([{"part": part, "kind": "p", "n": 1}]));
        assert_eq!((&view["starts"], &view["unclear"]), (&json!([0, 2, 3]), &json!([[2, 3]])), "{view}");
        assert_eq!(t.desk.case(id).unwrap().looks, [(2, 2)]);
        let view = change(&t, "up", 2, "").unwrap();
        assert_eq!(words(&view), ["Первая страница", fixed, "Новая строка", "Третья страница"]);
        assert_eq!(view["unclear"], json!([[1, 2]]), "the doubt goes with its line");
        let view = change(&t, "delete", 3, "").unwrap();
        assert_eq!((&view["starts"], &view["pages"]), (&json!([0, 3, 3]), &json!(3)), "a page may become empty");
        for (act, n, why) in
            [("delete", 9, texts::SHAPE_STALE), ("up", 0, texts::SHAPE_EDGE), ("move", 0, texts::SHAPE_REFUSED)]
        {
            assert_eq!(change(&t, act, n, ""), Err(why.to_string()));
        }
        let mut stale = json!({"id": id, "state": first["state"], "act": "delete"});
        stale["items"] = json!([{"part": part, "kind": "p", "n": 0}]);
        assert_eq!(t.desk.call("compare_change", &stale), Err(texts::SHAPE_STALE.to_string()));

        // All the way back and forth, with restarts between.
        let last = t.ok("compare", args.clone());
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Fake))));
        let steps: Vec<Value> = (0..4).map(|_| t.ok("compare_undo", args.clone())).collect();
        for k in ["state", "starts", "unclear"] {
            assert_eq!(steps[3][k], first[k], "{k}");
        }
        assert_eq!((&steps[3]["undo"], &steps[3]["redo"]), (&json!(false), &json!(true)));
        assert_eq!(t.ok("compare_undo", args.clone())["state"], first["state"], "nothing more to take back");
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Fake))));
        for _ in 0..4 {
            t.ok("compare_redo", args.clone());
        }
        let again = t.ok("compare", args.clone());
        for k in ["state", "starts", "unclear", "lines"] {
            assert_eq!(again[k], last[k], "{k}");
        }
        // Word has the last say for a while, and then everything from before is back with its steps.
        in_word(&t, id, |p| write_doc(p, &["Другое"]));
        t.ok("rework_take", args.clone());
        assert_eq!(t.ok("compare", args.clone())["undo"], false);
        t.ok("rework_back", args.clone());
        let back = t.ok("compare", args.clone());
        assert_eq!((&back["state"], &back["undo"]), (&last["state"], &json!(true)));

        // The search sees the changed text: the corrected name is hidden, and it comes back in the translation.
        t.ok("compared", args.clone());
        assert_eq!(t.wait()["id"], json!(id));
        let review = t.ok("review", args.clone());
        assert!(pieces(&review, "Person").iter().any(|(_, _, text)| text.contains("Ромашкин")), "{review}");
        t.ok("checked", args.clone());
        t.ok("hide_all", args.clone());
        let saved = t.ok("save", args.clone())["path"].clone();
        let sent = lines(&saved);
        assert_eq!((sent[0].as_str(), sent.len()), ("Первая страница", 3), "{sent:?}");
        assert!(!sent.concat().contains("Ромашкин"), "{sent:?}");
        t.ok("translated", json!({"id": id, "path": saved}));
        assert_eq!(t.wait()["id"], json!(id));
        let done = lines(&t.ok("finish", args.clone())["path"]);
        assert!(done.concat().contains("Ромашкин"), "{done:?}");
    }

    /// What was deleted on the page is in no file that leaves the program: not the words, not the picture, not the mark.
    #[test]
    fn what_was_deleted_is_nowhere() {
        let t = table("nowhere");
        let id = &paper(&t, &["Первая страница", "Тайный Кузьма", "Третья страница, Минск"]);
        let args = json!({ "id": id });
        let mut package = Package::plain(&["Первая страница", "Тайный Кузьма", "Третья страница, Минск"]);
        let drawing = |n: usize| {
            format!(
                "<w:r><w:drawing xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                 xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:anchor>\
                 <a:blip xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" r:embed=\"rId{n}\"/></wp:anchor></w:drawing></w:r>"
            )
        };
        let body = package.part_str("word/document.xml").unwrap();
        let body = body.replacen("<w:p>", &format!("<w:p>{}{}", drawing(1), drawing(2)), 1);
        package.set("word/document.xml", body.into_bytes());
        let link = |n: usize| {
            format!(
                "<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" \
                 Target=\"media/image{n}.png\"/>"
            )
        };
        let links = format!(
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{}{}</Relationships>",
            link(1),
            link(2)
        );
        package.add("word/_rels/document.xml.rels", links.into_bytes());
        package.add("word/media/image1.png", b"deleted-stamp".to_vec());
        package.add("word/media/image2.png", b"other-stamp".to_vec());
        t.desk.vault.put(id, DOCUMENT, &package.write().unwrap()).unwrap();
        let change = |kind: &str, n: usize| {
            let state = t.ok("compare", args.clone())["state"].clone();
            let items = json!([{"part": "word/document.xml", "kind": kind, "n": n}]);
            t.ok("compare_change", json!({"id": id, "state": state, "act": "delete", "items": items}));
        };
        change("p", 1);
        change("d", 0);
        let holds = |data: &[u8]| {
            let p = Package::read(data).unwrap();
            let all: Vec<u8> = p.entries.iter().flat_map(|e| e.data.iter().copied()).collect();
            let has = |what: &str| all.windows(what.len()).any(|w| w == what.as_bytes());
            (has("Кузьма") || has("deleted-stamp") || has("sh-"), has("other-stamp"))
        };
        let word = t.ok("word", args.clone())["path"].clone();
        let word = std::fs::read(word.as_str().unwrap()).unwrap();
        assert_eq!(holds(&word), (false, true), "the file for the person");
        let word = Package::read(&word).unwrap();
        assert!(word.get("word/media/image1.png").is_none());
        assert!(!word.part_str("word/_rels/document.xml.rels").unwrap().contains("image1.png"));
        t.ok("compare_undo", args.clone());
        let back = t.ok("word", args.clone())["path"].clone();
        assert!(holds(&std::fs::read(back.as_str().unwrap()).unwrap()).0, "until then everything can come back");
        t.ok("compare_redo", args.clone());
        t.ok("compared", args.clone());
        assert_eq!(t.wait()["id"], json!(id));
        let case = t.desk.case(id).unwrap();
        assert_eq!(case.gone.len(), 2, "what was removed lies in the case and can come back");
        assert_eq!(case.review.findings.len(), 2, "and nobody has searched it");
        assert!(t.desk.vault.get(id, DOCUMENT).is_err() && t.desk.vault.parts(id).unwrap().len() == 2);
        t.ok("checked", args.clone());
        t.ok("hide_all", args.clone());
        let sent = PathBuf::from(t.ok("save", args.clone())["path"].as_str().unwrap());
        assert_eq!(holds(&std::fs::read(&sent).unwrap()), (false, false), "the translator gets no picture at all");
        t.ok("translated", json!({"id": id, "path": sent}));
        assert_eq!(t.wait()["id"], json!(id));
        let done = t.ok("finish", args.clone())["path"].clone();
        assert_eq!(holds(&std::fs::read(done.as_str().unwrap()).unwrap()), (false, true), "the other picture is back");
    }

    /// After the search the document changes as well: marks go with their paragraphs, new words are searched, files sent
    /// before still get their data back, and what was removed at any step can return.
    #[test]
    fn the_document_changes_after_the_search_too() {
        let mut t = table("later");
        let person = "Зуев Игорь Павлович";
        let id = &paper(&t, &["Первая страница", "Продавец Зуев Игорь Павлович", "Город Минск", "Третья страница"]);
        let args = json!({ "id": id });
        let item = |n: usize| json!({"items": [{"part": "word/document.xml", "kind": "p", "n": n}]});
        // One line goes before the search, so nobody has looked for data in it.
        t.shape("compare", id, "delete", item(2));
        t.ok("compared", args.clone());
        t.wait();
        t.ok("checked", args.clone());
        let view = t.ok("review", args.clone());
        assert_eq!(pieces(&view, "Person"), [(1, 9, person.to_string())]);
        assert!(pieces(&view, "City").is_empty() && view["parts"]["word/document.xml"].is_string());
        assert_eq!(view["gone"].as_array().unwrap().len(), 1);
        let first = PathBuf::from(t.ok("save", args.clone())["path"].as_str().unwrap());

        // The marks go with the line.
        let view = t.shape("review", id, "up", item(1));
        assert_eq!(pieces(&view, "Person"), [(0, 9, person.to_string())]);
        assert_eq!(t.ok("home", json!({}))["cases"][0]["state"], "review", "the saved file is old");
        // A new line: the rules at once, the model before the file is saved.
        let mut new = item(0);
        new["text"] = json!("Телефон +375 29 123-45-67, Лютик");
        let view = t.shape("review", id, "add", new);
        assert_eq!((pieces(&view, "Phone").len(), pieces(&view, "Org").len()), (1, 0));
        let answer = t.desk.call("save", &args).unwrap();
        assert_eq!(answer["step"], "reading", "nothing is written yet");
        t.wait();
        let view = t.ok("review", args.clone());
        assert_eq!((view["fresh"].as_u64(), pieces(&view, "Org").len()), (Some(0), 1));

        // The removed line comes back after a restart, and it is searched.
        t.desk = desk(&t.dir, &[t.dir.join("Ширма")], Box::new(|_, _| Ok(Box::new(Fake))));
        let gone = t.ok("review", args.clone())["gone"][0]["id"].clone();
        let view = t.shape("review", id, "back", json!({"ids": [gone]}));
        assert!(view["gone"].as_array().unwrap().is_empty() && view["fresh"] == 1);
        let second = PathBuf::from(t.ok("save", args.clone())["path"].as_str().unwrap());
        let city = pieces(&t.ok("review", args.clone()), "City");
        assert_eq!(city.len(), 1, "{city:?}");
        let sent = lines(&json!(second)).concat();
        for secret in ["Зуев", "Минск", "123-45-67", "Лютик"] {
            assert!(!sent.contains(secret), "{secret}");
        }
        for path in [&first, &second] {
            let all = std::fs::read(path).unwrap();
            let p = Package::read(&all).unwrap();
            assert!(p.entries.iter().all(|e| !e.data.windows(3).any(|w| w == b"sh-")));
        }
        // Undo of a shape after the search, with a file saved in between.
        let before = t.ok("review", args.clone());
        t.shape("review", id, "delete", item(0));
        let undone = t.ok("undo", args.clone());
        for k in ["paragraphs", "state", "starts"] {
            assert_eq!(undone[k], before[k], "{k}");
        }
        // Both files find their document and get their data back.
        for (path, line) in [(&first, "Третья страница"), (&second, "Лютик")] {
            t.ok("translated", json!({ "path": path }));
            assert_eq!(t.wait()["id"], json!(id));
            let done = lines(&t.ok("finish", args.clone())["path"]).concat();
            assert!(done.contains(person) && done.contains(line), "{done}");
            assert_eq!(done.contains("Минск"), path == &second, "{done}");
        }
    }

    /// A Word file that is opened may be a translation: the program finds out, or asks.
    #[test]
    fn an_opened_translation_goes_to_its_document() {
        let t = table("recognised");
        let id = t.open(&DOC);
        let args = json!({ "id": id });
        let new = t.dir.join("новый.docx");
        write_doc(&new, &["Совсем другой документ"]);
        t.ok("open", json!({ "path": new }));
        assert_eq!(t.wait()["state"], "ready", "nothing is awaited, so it is a new document");
        t.ok("hide_all", args.clone());
        let sent = t.ok("save", args.clone())["path"].clone();
        t.ok("open", json!({ "path": sent }));
        assert_eq!(t.wait(), json!({"state": "returned", "id": id}));
        assert_eq!(t.ok("home", json!({}))["cases"].as_array().unwrap().len(), 2, "no new document is made of it");
        t.ok("undo", args.clone());
        t.ok("hide_all", args.clone());
        t.ok("save", args.clone());
        let other = t.dir.join("ещё.docx");
        write_doc(&other, &["Ещё один документ"]);
        t.ok("open", json!({ "path": other }));
        assert_eq!(t.wait(), json!({"state": "unsure", "path": other, "id": null}));
        t.ok("open", json!({"path": other, "new": true}));
        assert_eq!(t.wait()["state"], "ready");
        // One hidden value may stand in a new document by chance.
        let short = t.dir.join("короткий.docx");
        write_doc(&short, &["Город Минск"]);
        t.ok("open", json!({"path": short, "new": true}));
        let id = t.wait()["id"].clone();
        t.ok("hide_all", json!({ "id": id }));
        let sent = t.ok("save", json!({ "id": id }))["path"].clone();
        t.ok("open", json!({ "path": sent }));
        assert_eq!(t.wait(), json!({"state": "unsure", "path": sent, "id": id}));
    }

    /// Stamps are not in the text; one press writes a line for each and takes exactly these out again.
    #[test]
    fn lines_for_stamps_are_written_on_request() {
        let mut t = table("stamps");
        let id = &paper(&t, &["Город Минск", "Вторая строка", "Третья строка"]);
        let args = json!({ "id": id });
        let mut case = t.desk.case(id).unwrap();
        let c = case.unread.as_mut().unwrap().compare.as_mut().unwrap();
        c.stamps = vec![LeftOut { kind: Left::Stamp, page: 1, place: None }; 2];
        c.corners = BTreeSet::from([1]);
        t.desk.update(id, &case).unwrap();
        let mut package = Package::plain(&["Город Минск", "Вторая строка", "Третья строка"]);
        let marked = shape::mark_stamps(package.part_str("word/document.xml").unwrap(), &[(0, 0), (1, 2)]).unwrap();
        package.set("word/document.xml", marked.into_bytes());
        t.desk.vault.put(id, DOCUMENT, &package.write().unwrap()).unwrap();
        let words = |v: &Value| -> Vec<String> {
            v["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap().to_string()).collect()
        };
        let plain = ["Город Минск", "Вторая строка", "Третья строка"];
        let written = ["Город Минск", "[печать]", "Вторая строка", "Третья строка", "[штамп]"];
        let view = t.ok("compare", args.clone());
        assert_eq!(
            (words(&view), &view["written"]),
            (plain.map(String::from).to_vec(), &json!({"0": "out", "1": "out"}))
        );
        let view = t.shape("compare", id, "stamps", json!({}));
        assert_eq!(
            (words(&view), &view["written"]),
            (written.map(String::from).to_vec(), &json!({"0": "in", "1": "in"}))
        );
        assert_eq!(words(&t.ok("compare_undo", args.clone())), plain);
        assert_eq!(words(&t.ok("compare_redo", args.clone())), written);
        assert_eq!(words(&t.shape("compare", id, "no_stamps", json!({}))), plain);
        assert_eq!(words(&t.shape("compare", id, "stamps", json!({"stamp": 1}))).last().unwrap(), "[штамп]");
        // After a restart; a line with words of the person stays unless they say otherwise.
        t.desk = desk(&t.dir, &[t.dir.join("out")], Box::new(|_, _| Ok(Box::new(Fake))));
        t.ok("edit", json!({"id": id, "paragraph": 3, "text": "[штамп] Архив"}));
        let view = t.shape("compare", id, "stamps", json!({}));
        assert_eq!(view["written"], json!({"0": "in", "1": "own"}));
        let view = t.shape("compare", id, "no_stamps", json!({}));
        assert_eq!((words(&view).len(), &view["written"]), (4, &json!({"0": "out", "1": "own"})));
        assert_eq!(words(&t.shape("compare", id, "no_stamps", json!({"all": true}))), plain);
        t.shape("compare", id, "stamps", json!({}));
        t.ok("compared", args.clone());
        t.wait();
        t.ok("checked", args.clone());
        let sent = t.ok("save", args.clone())["path"].clone();
        assert!(lines(&sent).concat().contains("[печать]") && !lines(&sent).concat().contains("Минск"));
        let data = std::fs::read(sent.as_str().unwrap()).unwrap();
        let all = Package::read(&data).unwrap();
        assert!(all.entries.iter().all(|e| !e.data.windows(3).any(|w| w == b"sh-")));
        t.ok("translated", json!({ "path": sent }));
        t.wait();
        assert_eq!(lines(&t.ok("finish", args.clone())["path"]), written);
    }

    /// The page as the translator gets it: every hidden value with what stands there, or with a key if the person asks.
    #[test]
    fn stand_ins_are_shown_and_can_be_keys() {
        let t = table("standins");
        let id = t.open(&["Продавец Зуев Игорь Павлович", "Зуев Игорь Павлович и Минск"]);
        let args = json!({ "id": id });
        assert!(t.ok("review", args.clone())["paragraphs"][0]["pieces"][1]["mock"].is_null());
        let shown = |v: &Value| -> Vec<String> {
            let all = v["paragraphs"].as_array().unwrap().iter().flat_map(|p| p["pieces"].as_array().unwrap());
            all.map(|x| x["mock"].as_str().or(x["text"].as_str()).unwrap().to_string()).collect()
        };
        let sent = lines(&t.ok("save", args.clone())["path"]).concat();
        let view = t.ok("review", args.clone());
        assert_eq!(shown(&view).concat(), sent, "exactly what stands in the file");
        let name = view["paragraphs"][0]["pieces"][1]["mock"].as_str().unwrap().to_string();
        let view = t.ok("other", json!({"id": id, "paragraph": 0, "from": 9}));
        assert!(view["old"] == true && view["paragraphs"][0]["pieces"][1]["mock"].is_null());
        assert!(view["paragraphs"][1].to_string().contains("mock"), "the town is as it was");
        let second = lines(&t.ok("save", args.clone())["path"]).concat();
        assert!(!second.contains(&name) && !second.contains("Зуев"), "{second}");
        assert_eq!(shown(&t.ok("review", args.clone())).concat(), second);
        let view = t.ok("undo", args.clone());
        assert!(view["paragraphs"][0]["pieces"][1]["mock"].is_null(), "made-up words again, not known yet");
        assert_eq!(lines(&t.ok("save", args)["path"]).concat(), sent);
    }

    /// The translation is put right in the program as well: words, lines, order, each step with a way back.
    #[test]
    fn the_translation_is_changed_in_the_window() {
        let mut t = table("translation");
        let id = t.open(&["Город Минск", "Продавец Зуев Игорь Павлович", "Лишняя строка", "Конец"]);
        let args = json!({ "id": id });
        let sent = t.ok("save", args.clone())["path"].clone();
        t.ok("translated", json!({"id": id, "path": sent}));
        t.wait();
        let words = |v: &Value| -> Vec<String> {
            v["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap().to_string()).collect()
        };
        let first = t.ok("returning_page", args.clone());
        assert_eq!((words(&first), &first["undo"]), (lines(&sent), &json!(false)));
        let change = |t: &Table, act: &str, n: usize, more: Value| {
            let state = t.ok("returning_page", args.clone())["state"].clone();
            let mut all = json!({"id": id, "state": state, "act": act, "items": [{"part": "word/document.xml", "kind": "p", "n": n}]});
            merge(&mut all, more);
            t.ok("returned_change", all)
        };
        t.ok("returned_edit", json!({"id": id, "paragraph": 3, "text": "Самый конец"}));
        let view = change(&t, "delete", 2, json!({}));
        assert_eq!((words(&view).len(), view["gone"].as_array().unwrap().len()), (3, 1));
        t.desk = desk(&t.dir, &[t.dir.join("Ширма")], Box::new(|_, _| Ok(Box::new(Fake))));
        let done = t.ok("finish", json!({"id": id, "seen": true}))["path"].clone();
        assert_eq!(lines(&done), ["Город Минск", "Продавец Зуев Игорь Павлович", "Самый конец"]);
        let all = Package::read(&std::fs::read(done.as_str().unwrap()).unwrap()).unwrap();
        assert!(all.entries.iter().all(|e| !e.data.windows(3).any(|w| w == b"sh-")));
        let gone = t.ok("returning_page", args.clone())["gone"][0]["id"].clone();
        assert_eq!(words(&change(&t, "back", 0, json!({"ids": [gone]}))).len(), 4);
        for _ in 0..3 {
            t.ok("returned_undo", args.clone());
        }
        assert_eq!(words(&t.ok("returned_undo", args.clone())), lines(&sent));
        // The same translation taken again keeps what was done with it, another one begins anew.
        t.ok("returned_edit", json!({"id": id, "paragraph": 3, "text": "Самый конец"}));
        t.ok("translated", json!({"id": id, "path": sent}));
        t.wait();
        assert_eq!(words(&t.ok("returning_page", args.clone()))[3], "Самый конец");
        let other = t.dir.join("другой.docx");
        let mut list = lines(&sent);
        list[2] = "Another line".into();
        write_doc(&other, &list.iter().map(String::as_str).collect::<Vec<_>>());
        t.ok("translated", json!({"id": id, "path": other}));
        t.wait();
        assert_eq!(words(&t.ok("returning_page", args)), list);
    }

    /// The boxes of a hard page leave as plain lines. At the return the page is the one that will be saved, and every
    /// place of the table is known on it.
    #[test]
    fn a_hard_page_is_seen_as_it_will_be_saved() {
        let t = table("hard-return");
        let own = t.dir.join("Плакат.docx");
        let texts = ["Продавец Зуев Игорь Павлович продаёт дом", "Город и год", "Покупатель платит деньги"];
        std::fs::write(&own, crate::grown::tests::placed(&texts).write().unwrap()).unwrap();
        t.ok("open", json!({ "path": own }));
        let id = t.wait()["id"].as_str().unwrap().to_string();
        let args = json!({ "id": id });
        let sent = t.ok("save", args.clone())["path"].clone();
        t.ok("translated", json!({"id": id, "path": sent}));
        t.wait();
        let page = |t: &Table| t.ok("returning_page", args.clone());
        let line = |v: &Value, word: &str| {
            let of = |l: &&Value| l["text"].as_str().unwrap().contains(word);
            v["lines"].as_array().unwrap().iter().find(of).cloned().unwrap_or_default()
        };
        let place = |v: &Value| -> (usize, usize, usize) {
            let p = &v["rows"][0]["places"][0];
            let n = |k: &str| p[k].as_u64().unwrap_or_else(|| panic!("{v}")) as usize;
            (n("paragraph"), n("from"), n("to"))
        };
        let first = page(&t);
        assert_eq!(first["firm"], true);
        let seller = line(&first, "Продавец");
        assert_eq!(seller["text"], texts[0], "the real words");
        assert!(!seller["own"]["text"].as_str().unwrap().contains("Зуев"), "the translator's words behind them");
        let (paragraph, from, to) = place(&t.ok("returning", args.clone()));
        assert_eq!((json!(paragraph), from, to), (seller["i"].clone(), 9, 28));
        // The value is taken away and put to another word of the page, then written in another way.
        let row = t.ok("returning", args.clone())["rows"][0]["id"].clone();
        t.ok("returning_take", json!({"id": id, "row": row, "paragraph": paragraph, "from": from}));
        let buyer = line(&page(&t), "Покупатель")["i"].clone();
        let put = t.ok("returning_put", json!({"id": id, "row": row, "paragraph": buyer, "from": 3, "to": 3}));
        assert_eq!(json!(place(&put).0), buyer, "{:?}", t.desk.case(&id).unwrap().hand);
        let moved = t.ok("returning_change", json!({"id": id, "row": row, "result": "Зуеў Ігар"}));
        assert_eq!((json!(place(&moved).0), place(&moved).1, place(&moved).2), (buyer, 0, 9));
        assert_eq!(line(&page(&t), "платит")["text"], "Зуеў Ігар платит деньги");
        // Words are corrected in the translation, wherever they stand in the finished file.
        let city = line(&page(&t), "Город")["own"]["i"].clone();
        let after = t.ok("returned_edit", json!({"id": id, "paragraph": city, "text": "Горад Гродна і год"}));
        assert_eq!(line(&after, "Гродна")["text"], "Горад Гродна і год");
        let last = page(&t);
        let done = t.ok("finish", json!({"id": id, "seen": true}))["path"].clone();
        let file = Package::read(&std::fs::read(done.as_str().unwrap()).unwrap()).unwrap();
        for (name, text) in last["parts"].as_object().unwrap() {
            assert_eq!(text, file.part_str(name).unwrap(), "{name}: the page is the file");
        }
        // A document without such boxes is shown as it came.
        let plain = t.open(&["Продавец Зуев Игорь Павлович"]);
        let sent = t.ok("save", json!({ "id": plain }))["path"].clone();
        t.ok("translated", json!({"id": plain, "path": sent}));
        t.wait();
        assert!(t.ok("returning_page", json!({ "id": plain }))["firm"].is_null());
    }

    /// A value that was put somewhere stays on its word whatever happens to the text around it, and it is written there.
    #[test]
    fn what_was_put_by_hand_follows_the_text() {
        let t = table("put");
        let id = t.open(&["Лишняя строка", "Город Минск", "Продавец Зуев Игорь Павлович продаёт", "Конец"]);
        let mut list = lines(&t.ok("save", json!({ "id": id }))["path"]);
        list[2] = "The seller SOMEBODY sells".into();
        let back = t.dir.join("перевод.docx");
        write_doc(&back, &list.iter().map(String::as_str).collect::<Vec<_>>());
        t.ok("translated", json!({"id": id, "path": back}));
        t.wait();
        let args = json!({ "id": id });
        let table = t.ok("returning", args.clone());
        assert_eq!(
            (&table["counts"]["missing"], &table["rows"][0]["state"]),
            (&json!(1), &json!("missing")),
            "{table}"
        );
        let row = &table["rows"][0]["id"];
        let place = |v: &Value| {
            let rows = v["rows"].as_array().unwrap();
            let own = rows.iter().find(|r| r["id"] == *row).unwrap();
            let p = &own["places"][0];
            (p["paragraph"].clone(), p["found"].clone(), p["before"].clone())
        };
        let put = t.ok("returning_put", json!({"id": id, "row": row, "paragraph": 2, "from": 13, "to": 13}));
        assert_eq!(place(&put), (json!(2), json!("SOMEBODY"), json!("The seller ")));
        t.ok("returned_edit", json!({"id": id, "paragraph": 2, "text": "Today the honest seller SOMEBODY sells"}));
        let moved = place(&t.ok("returning", args.clone()));
        assert_eq!(moved, (json!(2), json!("SOMEBODY"), json!("Today the honest seller ")));
        let change = |act: &str, n: usize, more: Value| {
            let state = t.ok("returning_page", args.clone())["state"].clone();
            let mut all = json!({"id": id, "state": state, "act": act, "items": [{"part": "word/document.xml", "kind": "p", "n": n}]});
            merge(&mut all, more);
            t.ok("returned_change", all)
        };
        change("delete", 0, json!({}));
        assert_eq!(place(&t.ok("returning", args.clone())).0, 1);
        let written = |v: &Value| lines(&v["path"]).into_iter().find(|l| l.contains("honest")).unwrap();
        let done = t.ok("finish", json!({"id": id, "seen": true}));
        let line = written(&done);
        assert!(line.starts_with("Today the honest seller ") && line.ends_with(" sells"), "{line}");
        assert!(!line.contains("SOMEBODY") && line.chars().count() > 35, "{line}");
        assert_eq!(lines(&done["path"]).len(), 3);
        // The paragraph itself goes: the value has no place any more. Undone, it is there again.
        change("delete", 1, json!({}));
        assert_eq!(t.ok("returning", args.clone())["counts"]["missing"], 1);
        t.ok("returned_undo", args.clone());
        assert_eq!(place(&t.ok("returning", args)).1, "SOMEBODY");
    }

    /// Typing beside a hidden value or in it: the mark stays on the value and on nothing else.
    #[test]
    fn marks_follow_what_is_typed_around_them() {
        let t = table("typing");
        let id = t.open(&["1.2. Продавец Зуев Игорь Павлович продаёт дом", "Город Минск"]);
        let hidden = |v: &Value| -> Vec<String> {
            let all = v["paragraphs"][0]["pieces"].as_array().unwrap().iter().filter(|x| x["kind"].is_string());
            all.map(|x| x["text"].as_str().unwrap().to_string()).collect()
        };
        for (text, wanted) in [
            ("1.2. Настоящим продавец Зуев Игорь Павлович продаёт дом", "Зуев Игорь Павлович"),
            ("1.2. Настоящим продавец Зуев Игорь Павлович продаёт дом Журавскому", "Зуев Игорь Павлович"),
            ("1.2. Настоящим продавец Зуев Игорь Петрович продаёт дом Журавскому", "Зуев Игорь Петрович"),
            ("Зуев Игорь Петрович продаёт дом Журавскому", "Зуев Игорь Петрович"),
        ] {
            let v = t.ok("edit", json!({"id": id, "paragraph": 0, "text": text}));
            assert_eq!(hidden(&v), [wanted], "{text}");
            assert_eq!(v["paragraphs"][0]["fresh"], true, "and it is searched before saving");
        }
        let v = t.ok("edit", json!({"id": id, "paragraph": 0, "text": "Зуев Игорь продаёт дом Журавскому"}));
        assert_eq!(hidden(&v), ["Зуев Игорь"]);
        // The stand-in for the model does not know the shorter name, so a person has to read the page.
        assert_eq!(t.desk.call("save", &json!({ "id": id })).unwrap()["step"], "reading");
        t.wait();
        t.ok("checked", json!({ "id": id }));
        assert_eq!(t.ok("review", json!({ "id": id }))["doubts"], 1, "the name that was typed is asked about");
        t.ok("hide_all", json!({ "id": id }));
        let sent = lines(&t.ok("save", json!({ "id": id }))["path"]).concat();
        assert!(
            !sent.contains("Зуев")
                && !sent.contains("Игорь")
                && !sent.contains("Журавск")
                && sent.contains("продаёт дом")
        );
    }

    /// A correction made while an earlier one is being read is never lost: nothing is saved before it is read too, and a
    /// page that the model could not vouch for stays to be read by a person whatever comes in between.
    #[test]
    fn a_correction_during_the_reading_is_read_as_well() {
        struct Gated(Arc<AtomicBool>);
        impl Finder for Gated {
            fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
                while !self.0.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Ok(vec![])
            }
        }
        impl Mind for Gated {}
        impl Phrases for Gated {
            fn translate(&mut self, _: &str, _: Lang, _: Lang) -> Option<String> {
                None
            }
        }
        let gate = Arc::new(AtomicBool::new(true));
        let mut t = table("race");
        let own = Arc::clone(&gate);
        t.desk = desk(&t.dir, &[t.dir.join("Ширма")], Box::new(move |_, _| Ok(Box::new(Gated(Arc::clone(&own))))));
        let id = t.open(&["Дом стоит у реки", "Сад большой"]);
        let args = json!({ "id": id });
        let edit = |i: usize, text: &str| t.ok("edit", json!({"id": id, "paragraph": i, "text": text}));
        let save = || t.desk.call("save", &args);
        edit(0, "Дом продают Зуев, Ромашкин и Стрельцов у реки");
        gate.store(false, Ordering::Relaxed);
        assert_eq!(save().unwrap()["step"], "reading");
        std::thread::sleep(Duration::from_millis(60));
        edit(1, "Сад большой, тел. +375 29 555-17-43");
        gate.store(true, Ordering::Relaxed);
        t.wait();
        // The reading saw another text, so it counts for nothing and begins again.
        assert_eq!(save().unwrap()["step"], "reading");
        t.wait();
        // The model passes over three words that look like names: a person has to read the page.
        assert_eq!(t.ok("review", args.clone())["unchecked"], true);
        for _ in 0..3 {
            assert_eq!(save().unwrap_err(), texts::UNCHECKED_LEFT);
        }
        // Another correction does not take the question away, and a confirmed page with new words is read again.
        edit(1, "Сад очень большой, тел. +375 29 555-17-43");
        assert_eq!(save().unwrap_err(), texts::UNCHECKED_LEFT);
        t.ok("checked", args.clone());
        assert_eq!(save().unwrap_err(), texts::DOUBTS_LEFT);
        t.ok("hide_all", args.clone());
        assert_eq!(save().unwrap()["step"], "reading");
        t.wait();
        // The new words are asked about once, and then nothing holds the file back.
        assert_eq!(save().unwrap_err(), texts::UNCHECKED_LEFT);
        t.ok("checked", args.clone());
        let sent = lines(&save().unwrap()["path"]).concat();
        assert!(!sent.contains("Зуев") && !sent.contains("555-17-43"), "{sent}");
    }

    /// A paper in two languages: each choice is a version of its own with its own changes.
    #[test]
    fn each_language_keeps_its_changes() {
        let t = table("languages");
        let id = &paper(&t, &["Русский текст", "Вторая страница"]);
        let args = json!({ "id": id });
        assert_eq!(t.ok("compare", args.clone())["languages"], json!(null));
        assert!(t.desk.call("compare_language", &json!({"id": id, "take": "be"})).is_err(), "there is only one");
        let both = |taken| Some(Languages { found: vec![Lang::Ru, Lang::Be], taken });
        let mut case = t.desk.case(id).unwrap();
        let unread = case.unread.as_mut().unwrap();
        (unread.form, unread.take) = (Form::Text, Take::Only(Lang::Ru));
        unread.compare.as_mut().unwrap().languages = both(Some(Lang::Ru));
        t.desk.update(id, &case).unwrap();
        t.ok("edit", json!({"id": id, "paragraph": 0, "text": "Русский текст, правка"}));
        for (take, taken, text) in
            [(Take::Only(Lang::Be), Some(Lang::Be), "Беларускі тэкст"), (Take::Both, None, "Абодва, оба")]
        {
            // As `reshape` leaves it.
            let mut case = t.desk.case(id).unwrap();
            let data = Package::plain(&[text, "два"]).write().unwrap();
            let part = case.spare_part();
            assert!(!case.needed().contains(part.as_deref().unwrap()), "no version is written over");
            t.desk.vault.put(id, part.as_deref().unwrap(), &data).unwrap();
            let ps = Package::read(&data).unwrap().paragraphs().unwrap();
            case.swap(Version {
                form: Form::Text,
                take,
                part,
                own: None,
                first: None,
                patches: vec![],
                review: Review { findings: vec![vec![]; 2], ..Review::default() },
                reading: reading(&ps),
                seen: vec![],
                looks: vec![],
                compare: Compare { starts: vec![0, 1], languages: both(taken), ..Compare::default() },
                combs: true,
                trail: Trail::default(),
            });
            t.desk.update(id, &case).unwrap();
            clear_out(&t.desk.vault, id, &case);
        }
        let seen = |take: &str| {
            assert_eq!(t.ok("compare_language", json!({"id": id, "take": take}))["step"], "compare");
            let view = t.ok("compare", args.clone());
            let taken = if take == "both" { json!(null) } else { json!(take) };
            assert_eq!(view["languages"], json!({"found": ["ru", "be"], "taken": taken}));
            view["lines"][0]["text"].as_str().unwrap().to_string()
        };
        assert_eq!(seen("both"), "Абодва, оба");
        assert_eq!(seen("be"), "Беларускі тэкст");
        t.ok("edit", json!({"id": id, "paragraph": 0, "text": "Беларускі, праўка"}));
        assert_eq!(seen("ru"), "Русский текст, правка");
        assert_eq!(seen("be"), "Беларускі, праўка");
        assert!(t.desk.call("compare_language", &json!({"id": id, "take": "en"})).is_err());
        t.ok("compared", args.clone());
        assert_eq!(t.wait()["id"], json!(id));
        assert_eq!(t.desk.vault.parts(id).unwrap().len(), 2, "one document is left");
        let case = serde_json::to_string(&t.desk.case(id).unwrap()).unwrap();
        assert!(!case.contains("Русский") && !case.contains("Абодва"), "nothing of the texts that were not taken");
    }

    /// Both forms of one document keep their own changes.
    #[test]
    fn each_form_keeps_its_changes() {
        let t = table("forms");
        let id = &paper(&t, &["Первая страница", "Вторая страница", "Третья страница"]);
        let args = json!({ "id": id });
        t.ok("edit", json!({"id": id, "paragraph": 0, "text": "Первая страница, правка"}));
        // As `reshape` leaves it: the reading of the paper itself needs the library for PDF.
        let mut case = t.desk.case(id).unwrap();
        let data = Package::plain(&["Копия", "два", "три"]).write().unwrap();
        t.desk.vault.put(id, SECOND, &data).unwrap();
        let ps = Package::read(&data).unwrap().paragraphs().unwrap();
        case.swap(Version {
            form: Form::Copy,
            take: Take::Auto,
            part: Some(SECOND.into()),
            own: None,
            first: None,
            patches: vec![],
            review: Review { findings: vec![vec![]; 3], ..Review::default() },
            reading: reading(&ps),
            seen: vec![],
            looks: vec![],
            compare: Compare { starts: vec![0, 1, 2], ..Compare::default() },
            combs: true,
            trail: Trail::default(),
        });
        t.desk.update(id, &case).unwrap();
        clear_out(&t.desk.vault, id, &case);
        let view = t.ok("compare", args.clone());
        assert_eq!((&view["form"], &view["other"]), (&json!("copy"), &json!(true)));
        assert_eq!(view["lines"][0]["text"], "Копия");
        t.ok("edit", json!({"id": id, "paragraph": 0, "text": "Копия, правка"}));
        for (form, text) in [("text", "Первая страница, правка"), ("copy", "Копия, правка"), ("copy", "Копия, правка")]
        {
            assert_eq!(t.ok("compare_form", json!({"id": id, "form": form}))["step"], "compare");
            let view = t.ok("compare", args.clone());
            assert_eq!((&view["lines"][0]["text"], &view["undo"]), (&json!(text), &json!(true)));
        }
        assert_eq!(lock(&t.desk.shared.settings).form, Some(Form::Copy), "the next document begins so");
        t.ok("compared", args.clone());
        assert_eq!(t.wait()["id"], json!(id));
        assert_eq!(t.desk.vault.parts(id).unwrap().len(), 2, "one document is left");
        assert_eq!(t.ok("review", args.clone())["paragraphs"][0]["pieces"][0]["text"], "Копия, правка");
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
    fn hidden_by_hand_and_then_found_stays_hidden_when_its_kind_is_switched_off() {
        let t = table("rework-kept");
        let id = &t.open(&["Кодовое слово зуев", "Конец"]);
        let args = json!({ "id": id });
        t.ok("hide", json!({"id": id, "paragraph": 0, "from": 14, "to": 18}));
        in_word(&t, id, |p| write_doc(p, &["Зуев Игорь Павлович", "Конец"]));
        t.ok("rework_take", args.clone());
        t.wait();
        assert_eq!(pieces(&t.ok("review", args.clone()), "Person").len(), 1, "now the search finds it itself");
        t.ok("kind", json!({"id": id, "name": "Person", "on": false}));
        t.ok("hide_all", args.clone());
        let saved = lines(&t.ok("save", args.clone())["path"]);
        assert!(!saved.concat().contains("Зуев"), "{saved:?}");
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
        let out = lines(&t.ok("finish", json!({"id": id, "seen": true}))["path"]);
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

    /// An English letter that comes back in Belarusian with its stand-ins written by ear.
    fn returned(name: &str) -> (Table, String) {
        let t = table(name);
        let lines =
            ["Patient Julian Edmund Thistleford was seen.", "Send the letter to Rosalind Crane.", "Nothing else."];
        let id = t.open(&lines);
        t.ok("keep_all", json!({ "id": id }));
        t.ok("checked", json!({ "id": id }));
        t.ok("hide", json!({"id": id, "paragraph": 0, "from": 8, "to": 33}));
        t.ok("hide", json!({"id": id, "paragraph": 1, "from": 19, "to": 33}));
        let masked = lines_of(&t, &id);
        let ear = |line: &str, cut: &str, end: &str| {
            let mock = line.strip_prefix(cut).and_then(|l| l.strip_suffix(end)).expect("the text around stays");
            crate::foreign::cyrillic(mock, Lang::En, Lang::Be)
        };
        let (first, second) = (ear(&masked[0], "Patient ", " was seen."), ear(&masked[1], "Send the letter to ", "."));
        // The surname of the second person has changed beyond recognition.
        let second = second.split(' ').next().unwrap().to_string();
        let sent = format!(
            "Пацыента {first} агледзелі ўчора.\n\nАдпраўце ліст: {second} Щюъ.\n\nБольш нічога няма ў гэтым лісце."
        );
        t.ok("pasted", json!({"text": sent, "id": id}));
        t.wait();
        (t, id)
    }

    fn lines_of(t: &Table, id: &str) -> Vec<String> {
        lines(&t.ok("save", json!({ "id": id }))["path"])
    }

    #[test]
    fn a_returned_translation_is_one_table() {
        let (t, id) = returned("returning");
        let list = t.ok("returning", json!({ "id": id }));
        assert_eq!((&list["to"], &list["can_save"]), (&json!("be"), &json!(false)), "{list}");
        assert_eq!(list["counts"]["missing"], 1, "{list}");
        let rows = list["rows"].as_array().unwrap();
        assert_eq!((&rows[0]["state"], &rows[0]["original"]), (&json!("missing"), &json!("Rosalind Crane")));
        assert_eq!(rows[0]["places"][0]["source_before"], "Send the letter to ");
        assert_eq!(rows[1]["result"], "Джуліян Эдмунд Тыслфард");
        assert_eq!(rows[1]["places"][0]["before"], "Пацыента ");
        assert_eq!(
            (&rows[1]["places"][0]["name"], &rows[1]["places"][0]["n"]),
            (&json!("word/document.xml"), &json!(0))
        );
        // Nothing is saved silently.
        let done = t.ok("finish", json!({ "id": id }));
        assert!(done["path"].is_null() && done["returning"]["counts"] == list["counts"], "{done}");

        let missing = rows[0]["id"].clone();
        let text = t.ok("returning_text", json!({ "id": id }));
        let line = text["paragraphs"][1]["text"].as_str().unwrap().to_string();
        let from = "Адпраўце ліст: ".chars().count();
        let to = line.chars().count() - 1;
        let put = json!({"id": id, "row": missing, "paragraph": 1, "from": from, "to": to});
        let list = t.ok("returning_put", put.clone());
        assert_eq!((&list["counts"]["missing"], &list["can_save"]), (&json!(0), &json!(true)), "{list}");
        // Kept in the case, so another look gives the same; one step back takes it away.
        assert_eq!(t.ok("returning", json!({ "id": id })), list);
        assert_eq!(t.ok("returning_undo", json!({ "id": id }))["counts"]["missing"], 1);
        t.ok("returning_put", put);
        let taken = t.ok("returning_take", json!({"id": id, "row": missing, "paragraph": 1, "from": from}));
        assert_eq!(taken["counts"]["missing"], 1, "{taken}");
        t.ok("returning_undo", json!({ "id": id }));

        let other = rows[1]["id"].clone();
        let list = t.ok("returning_change", json!({"id": id, "row": other, "result": "Джуліян Эдмунд Цісалвуд"}));
        let row = list["rows"].as_array().unwrap().iter().find(|r| r["id"] == other).unwrap().clone();
        assert_eq!(row["result"], "Джуліян Эдмунд Цісалвуд");
        // Several forms are agreed to in one step, and taken back in one.
        let before = t.ok("returning", json!({ "id": id }))["counts"].clone();
        let both = json!({"id": id, "row": missing, "with": [other]});
        t.ok("returning_accept", both.clone());
        assert_eq!(t.ok("returning_undo", json!({ "id": id }))["counts"], before);
        let list = t.ok("returning_accept", both);
        assert_eq!(list["counts"], json!({"missing": 0, "check": 0, "ready": 2, "look": 0}), "{list}");
        let out = lines(&t.ok("finish", json!({ "id": id }))["path"]);
        assert_eq!(out[0], "Пацыента Джуліян Эдмунд Цісалвуд агледзелі ўчора.");
        assert_eq!(out[1], "Адпраўце ліст: Разалінд Крэйн.");
    }

    #[test]
    fn unchecked_rows_are_told_once_and_do_not_forbid_saving() {
        let (t, id) = returned("unchecked");
        let row = t.ok("returning", json!({ "id": id }))["rows"][0]["id"].clone();
        t.ok("returning_put", json!({"id": id, "row": row, "paragraph": 1, "from": 16, "to": 16}));
        let done = t.ok("finish", json!({ "id": id }));
        assert!(done["path"].is_null() && done["returning"]["can_save"] == true, "{done}");
        assert_ne!(done["returning"]["counts"]["check"], 0);
        assert!(t.ok("finish", json!({"id": id, "seen": true}))["path"].is_string());
        // An unknown row changes nothing.
        assert!(t.desk.call("returning_accept", &json!({"id": id, "row": "0"})).is_err());
    }

    #[test]
    fn the_table_shows_what_is_written_in_every_place() {
        let t = table("shown");
        let text = [
            "Send it to Mr Julian Thistleford now.",
            "Born on 14 March 1961 here.",
            "The number is KDM-418-2057 there.",
        ];
        let id = t.open(&text);
        t.ok("keep_all", json!({ "id": id }));
        t.ok("checked", json!({ "id": id }));
        for (paragraph, from, to) in [(0, 11, 32), (1, 8, 21), (2, 14, 26)] {
            t.ok("hide", json!({"id": id, "paragraph": paragraph, "from": from, "to": to}));
        }
        let masked = lines_of(&t, &id);
        let cut = |n: usize, a: &str, b: &str| {
            masked[n].strip_prefix(a).and_then(|l| l.strip_suffix(b)).expect("the text around stays").to_string()
        };
        let (name, date) = (cut(0, "Send it to Mr ", " now."), cut(1, "Born on ", " here."));
        let born = crate::lang::plain_date(crate::lang::dates(&date)[0].date, Lang::Be);
        let sent = format!(
            "Дашліце гэта: спадар {} зараз.\n\nНарадзіўся {born} тут.\n\nНумар {} запісаны там.",
            crate::foreign::cyrillic(&name, Lang::En, Lang::Be),
            cut(2, "The number is ", " there."),
        );
        t.ok("pasted", json!({"text": sent, "id": id}));
        t.wait();
        let list = t.ok("returning", json!({ "id": id }));
        let of = |list: &Value, original: &str| -> Value {
            let rows = list["rows"].as_array().unwrap();
            rows.iter().find(|r| r["original"] == original).unwrap_or_else(|| panic!("{original}: {list}")).clone()
        };
        let person = of(&list, "Mr Julian Thistleford");
        assert_eq!(
            (&person["result"], &person["places"][0]["shown"]),
            (&json!("Спадар Джуліян Тыслфард"), &json!("Джуліян Тыслфард"))
        );
        let born = of(&list, "14 March 1961");
        assert_eq!(
            (&born["result"], &born["places"][0]["shown"]),
            (&json!("14 сакавіка 1961"), &json!("14 сакавіка 1961"))
        );
        assert_eq!(born["state"], "ready", "{born}");
        // The person may correct a number as well, and the file gets what the table shows.
        let number = of(&list, "KDM-418-2057")["id"].clone();
        let list = t.ok("returning_change", json!({"id": id, "row": number, "result": "KDM-418-2058"}));
        assert_eq!(of(&list, "KDM-418-2057")["places"][0]["shown"], "KDM-418-2058");
        let out = lines(&t.ok("finish", json!({"id": id, "seen": true}))["path"]);
        assert_eq!(out[0], "Дашліце гэта: спадар Джуліян Тыслфард зараз.");
        assert_eq!(out[1], "Нарадзіўся 14 сакавіка 1961 тут.");
        assert_eq!(out[2], "Нумар KDM-418-2058 запісаны там.");
    }

    /// A whole page with fixed stand-ins and a translation of it that was written by hand, not made by the program.
    #[test]
    fn a_translated_page_shows_what_the_file_gets() {
        macro_rules! page {
            ($name:literal) => {
                include_str!(concat!("../../../tests/fixtures/synthetic/returned/", $name)).lines().collect::<Vec<_>>()
            };
        }
        let (original, translation) = (page!("original.txt"), page!("translation.txt"));
        let pairs: Vec<Vec<&str>> = page!("pairs.txt").iter().map(|l| l.split('|').collect()).collect();
        let t = table("page");
        let mut case = Case::new("page.docx".into(), Lang::En);
        case.review.findings = vec![vec![]; original.len()];
        for (paragraph, line) in original.iter().enumerate() {
            for p in &pairs {
                let kind: Kind = serde_json::from_value(json!(p[0])).unwrap();
                case.replacements.extend(line.match_indices(p[1]).map(|(at, _)| Replacement {
                    paragraph,
                    range: at..at + p[1].len(),
                    kind,
                    original: p[1].into(),
                    mock: p[2].into(),
                }));
            }
        }
        case.replacements.sort_by_key(|r| (r.paragraph, r.range.start));
        assert_eq!(case.replacements.len(), pairs.len());
        case.masked = Some(t.dir.join("sent.docx"));
        let id = t.desk.vault.add(&case, &Package::plain(&original).write().unwrap()).unwrap();
        t.ok("pasted", json!({"text": translation.join("\n\n"), "id": id}));
        assert_eq!(t.wait()["state"], "ready");

        let list = t.ok("returning", json!({ "id": id }));
        assert_eq!((&list["from"], &list["to"]), (&json!("en"), &json!("be")));
        // The translator put the number of the house after the street. Such an address is asked about, never guessed.
        let list = match list["rows"].as_array().unwrap().iter().find(|r| r["state"] == "missing") {
            Some(r) => {
                assert_eq!(r["original"], "27 Millbrook Road", "{list}");
                t.ok("returning_put", json!({"id": id, "row": r["id"], "paragraph": 3, "from": 7, "to": 22}))
            }
            None => list,
        };
        assert_eq!((&list["counts"]["missing"], &list["counts"]["look"]), (&json!(0), &json!(0)), "{list}");
        let text = t.ok("returning_text", json!({ "id": id }));
        let shown: Vec<String> = text["paragraphs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let line: Vec<u16> = p["text"].as_str().unwrap().encode_utf16().collect();
                let (mut out, mut from) = (String::new(), 0);
                for m in p["marks"].as_array().unwrap() {
                    let (start, end) = (m["from"].as_u64().unwrap() as usize, m["to"].as_u64().unwrap() as usize);
                    out += &String::from_utf16(&line[from..start]).unwrap();
                    out += m["shown"].as_str().unwrap();
                    from = end;
                }
                out + &String::from_utf16(&line[from..]).unwrap()
            })
            .collect();
        let out = lines(&t.ok("finish", json!({"id": id, "seen": true}))["path"]);
        assert_eq!(out, shown);
        // The words between the values are those of the translator, a title is not said twice, no stand-in stays.
        assert_eq!(out[0], translation[0]);
        assert_eq!(out[2], "Дата нараджэння: 9 кастрычніка 1957 года");
        assert!(out[1].starts_with("Пацыент: спадар ") && out[1].ends_with(" Хартлі"), "{}", out[1]);
        assert!(out[3].contains("27") && out[3].ends_with(", LA9 9ZZ"), "{}", out[3]);
        assert_eq!(out[4], "Нумар запісу: QTN-580-3316");
        assert_eq!(out[5], "Спадар Э. Р. Хартлі паступіў у аддзяленне 3 лютага 2026 года.");
        assert!(out[6].ends_with(", тэлефон 01539 555 0142."), "{}", out[6]);
        assert!(out[7].starts_with("Спадар Хартлі вяртаецца дадому") && out[7].ends_with(" Хартлі."), "{}", out[7]);
        let all = out.join("\n").to_lowercase();
        assert!(!all.contains("спадар спадар") && !all.contains("доктарам доктар"), "{all}");
        for mock in
            ["гордан", "майлз", "фенвік", "хелен", "марлаў", "ірэн", "эшфілд", "данфард", "wkp", "cf5", "1954", "01632"]
        {
            assert!(!all.contains(mock), "{mock}: {all}");
        }
    }
}
